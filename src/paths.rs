use std::path::{Path, PathBuf};

/// Every Rustagon path is relative to `root` (portable, like Laragon).
#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    /// Order: RUSTAGON_HOME env var, then the folder containing the exe.
    pub fn detect() -> Self {
        if let Ok(h) = std::env::var("RUSTAGON_HOME") {
            if !h.trim().is_empty() {
                return Self::new(PathBuf::from(h));
            }
        }
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        Self::new(exe_dir)
    }

    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn ensure(&self) -> std::io::Result<()> {
        for d in [
            self.bin(),
            self.shims(),
            self.etc(),
            self.www(),
            self.data(),
            self.logs(),
            self.tmp(),
            self.ssl(),
            self.apps(),
        ] {
            std::fs::create_dir_all(d)?;
        }
        Ok(())
    }

    pub fn bin(&self) -> PathBuf { self.root.join("bin") }
    pub fn bin_kind(&self, kind: &str) -> PathBuf { self.bin().join(kind) }
    pub fn shims(&self) -> PathBuf { self.bin().join("shims") }
    pub fn etc(&self) -> PathBuf { self.root.join("etc") }
    pub fn etc_of(&self, name: &str) -> PathBuf { self.etc().join(name) }
    pub fn ssl(&self) -> PathBuf { self.etc().join("ssl") }
    /// http://localhost home page (project list, phpinfo, adminer)
    pub fn apps(&self) -> PathBuf { self.etc().join("apps") }
    pub fn www(&self) -> PathBuf { self.root.join("www") }
    pub fn data(&self) -> PathBuf { self.root.join("data") }
    pub fn data_of(&self, name: &str) -> PathBuf { self.data().join(name) }
    pub fn logs(&self) -> PathBuf { self.root.join("logs") }
    pub fn tmp(&self) -> PathBuf { self.root.join("tmp") }
    pub fn config_file(&self) -> PathBuf { self.root.join("rustagon.toml") }
    pub fn catalog_file(&self) -> PathBuf { self.root.join("catalog.toml") }
}

/// Path with forward slashes - accepted by nginx/apache/caddy on Windows and
/// avoids `\` escaping issues.
pub fn fwd(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    // Strip the \\?\ prefix (added by canonicalize on Windows)
    s.strip_prefix("//?/").map(str::to_string).unwrap_or(s)
}

/// Executable file name for the current platform.
pub fn exe(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

/// Find a file by name in a directory tree (up to `depth` levels).
pub fn find_file(dir: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_file() {
        return Some(direct);
    }
    if depth == 0 {
        return None;
    }
    let mut subdirs: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subdirs.sort();
    // Prefer bin/ folders
    subdirs.sort_by_key(|p| p.file_name().map(|n| n != "bin").unwrap_or(true));
    subdirs.into_iter().find_map(|d| find_file(&d, name, depth - 1))
}
