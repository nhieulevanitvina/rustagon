use std::path::{Path, PathBuf};

/// Mọi đường dẫn của Rustagon đều tính từ `root` (portable như Laragon).
#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    /// Thứ tự: biến môi trường RUSTAGON_HOME → thư mục chứa file exe.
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
    /// Trang chủ http://localhost (danh sách project, phpinfo, adminer)
    pub fn apps(&self) -> PathBuf { self.etc().join("apps") }
    pub fn www(&self) -> PathBuf { self.root.join("www") }
    pub fn data(&self) -> PathBuf { self.root.join("data") }
    pub fn data_of(&self, name: &str) -> PathBuf { self.data().join(name) }
    pub fn logs(&self) -> PathBuf { self.root.join("logs") }
    pub fn tmp(&self) -> PathBuf { self.root.join("tmp") }
    pub fn config_file(&self) -> PathBuf { self.root.join("rustagon.toml") }
    pub fn catalog_file(&self) -> PathBuf { self.root.join("catalog.toml") }
}

/// Đường dẫn dạng dấu `/` — nginx/apache/caddy trên Windows đều chấp nhận và
/// tránh lỗi escape `\`.
pub fn fwd(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    // Bỏ tiền tố \\?\ nếu có (do canonicalize trên Windows)
    s.strip_prefix("//?/").map(str::to_string).unwrap_or(s)
}

/// Tên file thực thi theo nền tảng.
pub fn exe(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

/// Tìm file theo tên trong cây thư mục (tối đa `depth` cấp).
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
    // Ưu tiên thư mục bin/
    subdirs.sort_by_key(|p| p.file_name().map(|n| n != "bin").unwrap_or(true));
    subdirs.into_iter().find_map(|d| find_file(&d, name, depth - 1))
}
