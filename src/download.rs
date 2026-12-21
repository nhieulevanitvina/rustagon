use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

pub type Progress<'a> = &'a (dyn Fn(u64, Option<u64>) + Sync);

/// Download to `dest` with progress, verifying sha256 when given.
pub fn download(url: &str, dest: &Path, sha256: Option<&str>, progress: Progress) -> Result<()> {
    crate::info!("Downloading {url}");
    let mut resp = crate::catalog::http()?
        .get(url)
        .send()
        .with_context(|| format!("Download failed: {url}"))?;
    if !resp.status().is_success() {
        bail!("{url} returned HTTP {}", resp.status());
    }
    let total = resp.content_length();
    let part = dest.with_extension("part");
    let mut out = File::create(&part)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let n = resp.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        hasher.update(&buf[..n]);
        done += n as u64;
        progress(done, total);
    }
    out.flush()?;
    drop(out);
    if let Some(expect) = sha256 {
        let got = hex::encode(hasher.finalize());
        if !got.eq_ignore_ascii_case(expect) {
            let _ = std::fs::remove_file(&part);
            bail!("SHA-256 mismatch (expected {expect}, got {got}) - the download is corrupted");
        }
    }
    std::fs::rename(&part, dest)?;
    Ok(())
}

/// Is this file name an archive Rustagon can unpack (.zip, .tar.gz, .tgz)?
pub fn is_archive(name: &str) -> bool {
    let n = name.to_lowercase();
    n.ends_with(".zip") || n.ends_with(".tar.gz") || n.ends_with(".tgz")
}

/// File name without its archive extension: "cpython-3.13.1.tar.gz" -> "cpython-3.13.1"
pub fn strip_archive_ext(name: &str) -> &str {
    let l = name.to_lowercase();
    for ext in [".tar.gz", ".tgz", ".zip"] {
        if l.ends_with(ext) {
            return &name[..name.len() - ext.len()];
        }
    }
    name
}

/// Extract a .zip or .tar.gz into `target` (single top folder stripped, like extract_zip).
pub fn extract_archive(path: &Path, target: &Path) -> Result<()> {
    let n = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if n.ends_with(".tar.gz") || n.ends_with(".tgz") { extract_targz(path, target) } else { extract_zip(path, target) }
}

pub fn extract_targz(path: &Path, target: &Path) -> Result<()> {
    let open = || -> Result<tar::Archive<flate2::read::GzDecoder<File>>> {
        Ok(tar::Archive::new(flate2::read::GzDecoder::new(File::open(path)?)))
    };
    // pass 1: names (for the common top folder)
    let mut names = vec![];
    for e in open()?.entries().context("Invalid .tar.gz file")? {
        let e = e?;
        names.push(e.path()?.to_path_buf());
    }
    let strip = common_root(&names);
    std::fs::create_dir_all(target)?;
    for e in open()?.entries()? {
        let mut e = e?;
        let p = e.path()?.to_path_buf();
        // no absolute paths or ".." (zip-slip)
        if p.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
            continue;
        }
        let rel = match &strip {
            Some(root) => match p.strip_prefix(root) {
                Ok(r) => r.to_path_buf(),
                Err(_) => continue,
            },
            None => p,
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out = target.join(&rel);
        let t = e.header().entry_type();
        if t.is_dir() {
            std::fs::create_dir_all(&out)?;
        } else if t.is_file() {
            if let Some(par) = out.parent() {
                std::fs::create_dir_all(par)?;
            }
            let mut o = File::create(&out).with_context(|| format!("Cannot write {}", out.display()))?;
            std::io::copy(&mut e, &mut o)?;
        } // links and specials are skipped (none in the Windows builds)
    }
    Ok(())
}

/// Extract a zip into `target`. If every entry shares one top folder (e.g. `nginx-1.28.0/`),
/// that folder is stripped so `target` holds the contents directly.
pub fn extract_zip(zip_path: &Path, target: &Path) -> Result<()> {
    let file = File::open(zip_path)?;
    let mut zip = zip::ZipArchive::new(file).context("Invalid zip file")?;
    let names: Vec<PathBuf> = (0..zip.len())
        .filter_map(|i| zip.by_index(i).ok().and_then(|f| f.enclosed_name()))
        .collect();
    let strip = common_root(&names);
    std::fs::create_dir_all(target)?;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let Some(rel) = f.enclosed_name() else { continue };
        let rel = match &strip {
            Some(root) => match rel.strip_prefix(root) {
                Ok(r) => r.to_path_buf(),
                Err(_) => continue,
            },
            None => rel,
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out = target.join(&rel);
        if f.is_dir() {
            std::fs::create_dir_all(&out)?;
        } else {
            if let Some(p) = out.parent() {
                std::fs::create_dir_all(p)?;
            }
            let mut o = File::create(&out).with_context(|| format!("Cannot write {}", out.display()))?;
            std::io::copy(&mut f, &mut o)?;
        }
    }
    Ok(())
}

/// Common top folder (if all entries live in one folder that has nested files).
pub fn common_root(names: &[PathBuf]) -> Option<PathBuf> {
    let mut root: Option<PathBuf> = None;
    let mut has_nested = false;
    for n in names {
        let mut comps = n.components().filter(|c| matches!(c, Component::Normal(_)));
        let first = PathBuf::from(comps.next()?.as_os_str());
        if comps.next().is_some() {
            has_nested = true;
        }
        match &root {
            None => root = Some(first),
            Some(r) if *r == first => {}
            _ => return None,
        }
    }
    if has_nested { root } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_root_detection() {
        let a: Vec<PathBuf> = ["nginx-1.2/", "nginx-1.2/nginx.exe", "nginx-1.2/conf/mime.types"]
            .iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(common_root(&a), Some(PathBuf::from("nginx-1.2")));
        let b: Vec<PathBuf> = ["php.exe", "ext/php_curl.dll"].iter().map(PathBuf::from).collect();
        assert_eq!(common_root(&b), None);
        let c: Vec<PathBuf> = ["a/x", "b/y"].iter().map(PathBuf::from).collect();
        assert_eq!(common_root(&c), None);
    }

    #[test]
    fn targz_strips_root() {
        let dir = std::env::temp_dir().join(format!("rgn-tgz-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tp = dir.join("cpython-3.13.1+1-x86_64-pc-windows-msvc-install_only.tar.gz");
        {
            let gz = flate2::write::GzEncoder::new(File::create(&tp).unwrap(), flate2::Compression::fast());
            let mut b = tar::Builder::new(gz);
            for (name, data) in [("python/python.exe", b"x".as_slice()), ("python/Lib/os.py", b"y".as_slice())] {
                let mut h = tar::Header::new_gnu();
                h.set_size(data.len() as u64);
                h.set_mode(0o644);
                h.set_cksum();
                b.append_data(&mut h, name, data).unwrap();
            }
            b.into_inner().unwrap().finish().unwrap();
        }
        let out = dir.join("out");
        extract_archive(&tp, &out).unwrap();
        assert!(out.join("python.exe").is_file());
        assert!(out.join("Lib/os.py").is_file());
        assert_eq!(strip_archive_ext("a-1.2.tar.gz"), "a-1.2");
        assert!(is_archive("X.ZIP") && !is_archive("setup.exe"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn extract_strips_root() {
        let dir = std::env::temp_dir().join(format!("rgn-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zp = dir.join("t.zip");
        {
            let f = File::create(&zp).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let o = zip::write::SimpleFileOptions::default();
            w.start_file("Apache24/bin/httpd.exe", o).unwrap();
            w.write_all(b"x").unwrap();
            w.start_file("Apache24/conf/httpd.conf", o).unwrap();
            w.write_all(b"y").unwrap();
            w.finish().unwrap();
        }
        let out = dir.join("out");
        extract_zip(&zp, &out).unwrap();
        assert!(out.join("bin/httpd.exe").is_file());
        assert!(out.join("conf/httpd.conf").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
