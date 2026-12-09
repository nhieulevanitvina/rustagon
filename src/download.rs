use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

pub type Progress<'a> = &'a (dyn Fn(u64, Option<u64>) + Sync);

/// Tải file về `dest`, báo tiến độ, kiểm tra sha256 nếu có.
pub fn download(url: &str, dest: &Path, sha256: Option<&str>, progress: Progress) -> Result<()> {
    crate::info!("Tải {url}");
    let mut resp = crate::catalog::http()?
        .get(url)
        .send()
        .with_context(|| format!("Không tải được {url}"))?;
    if !resp.status().is_success() {
        bail!("{url} trả về HTTP {}", resp.status());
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
            bail!("Sai SHA-256 (mong đợi {expect}, nhận {got}) — file tải về bị hỏng");
        }
    }
    std::fs::rename(&part, dest)?;
    Ok(())
}

/// Giải nén zip vào `target`. Nếu mọi file nằm chung 1 thư mục gốc (vd. `nginx-1.28.0/`),
/// thư mục đó được bỏ đi để `target` chứa trực tiếp nội dung.
pub fn extract_zip(zip_path: &Path, target: &Path) -> Result<()> {
    let file = File::open(zip_path)?;
    let mut zip = zip::ZipArchive::new(file).context("File zip không hợp lệ")?;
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
            let mut o = File::create(&out).with_context(|| format!("Không ghi được {}", out.display()))?;
            std::io::copy(&mut f, &mut o)?;
        }
    }
    Ok(())
}

/// Thư mục gốc chung (nếu tất cả entry đều nằm trong 1 thư mục và có ít nhất 1 file con).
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
