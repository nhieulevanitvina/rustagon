use crate::catalog::{self, Catalog, Entry};
use crate::config::Config;
use crate::paths::{Paths, exe, find_file};
use crate::supervisor::Supervisor;
use anyhow::{Result, anyhow};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

/// Tác vụ nền (tải gói, tạo app...) để GUI hiển thị tiến độ.
#[derive(Debug, Clone)]
pub struct TaskInfo {
    pub id: u64,
    pub title: String,
    pub status: String,
    /// 0..1, hoặc < 0 nếu không xác định
    pub progress: f32,
    pub done: bool,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct TaskHandle {
    id: u64,
    list: Arc<Mutex<Vec<TaskInfo>>>,
}

impl TaskHandle {
    fn update(&self, f: impl FnOnce(&mut TaskInfo)) {
        if let Some(t) = self.list.lock().unwrap().iter_mut().find(|t| t.id == self.id) {
            f(t);
        }
    }
    pub fn status(&self, s: impl Into<String>) {
        let s = s.into();
        self.update(|t| t.status = s);
    }
    pub fn progress(&self, p: f32) {
        self.update(|t| t.progress = p);
    }
}

#[derive(Clone)]
pub struct Core {
    pub paths: Arc<Paths>,
    pub cfg: Arc<RwLock<Config>>,
    pub catalog: Arc<RwLock<Catalog>>,
    pub sup: Supervisor,
    pub tasks: Arc<Mutex<Vec<TaskInfo>>>,
    next_task: Arc<Mutex<u64>>,
}

impl Core {
    pub fn open(paths: Paths, echo_log: bool) -> Result<Self> {
        paths.ensure()?;
        crate::log::init(paths.logs().join("rustagon.log"), echo_log);
        let cfg = Config::load(&paths.config_file())?;
        let catalog = Catalog::load(&paths.catalog_file())?;
        let sup = Supervisor::new(paths.logs());
        Ok(Self {
            paths: Arc::new(paths),
            cfg: Arc::new(RwLock::new(cfg)),
            catalog: Arc::new(RwLock::new(catalog)),
            sup,
            tasks: Arc::default(),
            next_task: Arc::default(),
        })
    }

    pub fn cfg(&self) -> Config {
        self.cfg.read().unwrap().clone()
    }

    pub fn update_cfg(&self, f: impl FnOnce(&mut Config)) -> Result<()> {
        let mut c = self.cfg.write().unwrap();
        f(&mut c);
        c.save(&self.paths.config_file())
    }

    pub fn www(&self) -> PathBuf {
        match self.cfg().document_root {
            Some(d) if !d.trim().is_empty() => PathBuf::from(d),
            _ => self.paths.www(),
        }
    }

    // ───────────── Phiên bản đã cài ─────────────

    /// Danh sách thư mục đã cài của một loại (mới nhất trước).
    pub fn installed(&self, kind: &str) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.paths.bin_kind(kind))
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.path().is_dir())
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .collect()
            })
            .unwrap_or_default();
        v.sort_by(|a, b| catalog::version_key(b).cmp(&catalog::version_key(a)));
        v
    }

    /// Thư mục phiên bản đang dùng (theo cấu hình, hoặc bản mới nhất đã cài).
    pub fn current_dir(&self, kind: &str) -> Option<PathBuf> {
        let installed = self.installed(kind);
        let sel = self.cfg().selected.get(kind).cloned();
        let name = sel.filter(|s| installed.contains(s)).or_else(|| installed.first().cloned())?;
        Some(self.paths.bin_kind(kind).join(name))
    }

    pub fn require_dir(&self, kind: &str) -> Result<PathBuf> {
        self.current_dir(kind)
            .ok_or_else(|| anyhow!("Chưa cài {kind}. Vào tab \"Gói\" (hoặc `rgn install {kind}`) để tải."))
    }

    /// Tìm file thực thi trong phiên bản đang dùng: require_exe("php", "php-cgi")
    pub fn require_exe(&self, kind: &str, name: &str) -> Result<PathBuf> {
        let dir = self.require_dir(kind)?;
        find_file(&dir, &exe(name), 3).ok_or_else(|| anyhow!("Không thấy {} trong {}", exe(name), dir.display()))
    }

    pub fn find_exe(&self, kind: &str, name: &str) -> Option<PathBuf> {
        self.current_dir(kind).and_then(|d| find_file(&d, &exe(name), 3))
    }

    pub fn use_version(&self, kind: &str, dir_name: &str) -> Result<()> {
        if !self.installed(kind).iter().any(|d| d == dir_name) {
            anyhow::bail!("{kind}: chưa cài {dir_name}");
        }
        self.update_cfg(|c| {
            c.selected.insert(kind.to_string(), dir_name.to_string());
        })?;
        self.write_shims()?;
        crate::info!("Đã chuyển {kind} → {dir_name}");
        Ok(())
    }

    pub fn remove_version(&self, kind: &str, dir_name: &str) -> Result<()> {
        let p = self.paths.bin_kind(kind).join(dir_name);
        std::fs::remove_dir_all(&p)?;
        crate::info!("Đã xoá {}", p.display());
        Ok(())
    }

    // ───────────── Cài gói ─────────────

    pub fn install(&self, id: &str, progress: crate::download::Progress) -> Result<PathBuf> {
        let entry: Entry = self
            .catalog
            .read()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow!("Không có gói '{id}' trong catalog.toml"))?;
        let r = catalog::resolve(&entry)?;
        let dir_name = format!("{}-{}", entry.kind, r.version);
        let target = self.paths.bin_kind(&entry.kind).join(&dir_name);
        if target.exists() {
            crate::info!("{dir_name} đã có — cài lại");
            std::fs::remove_dir_all(&target)?;
        }
        let fname = r.url.rsplit('/').next().unwrap_or("download.bin").to_string();
        let tmp = self.paths.tmp().join(&fname);
        crate::download::download(&r.url, &tmp, r.sha256.as_deref(), progress)?;
        std::fs::create_dir_all(&target)?;
        match &entry.single_file {
            Some(f) => {
                std::fs::copy(&tmp, target.join(f))?;
            }
            None => crate::download::extract_zip(&tmp, &target)?,
        }
        let _ = std::fs::remove_file(&tmp);
        self.post_install(&entry.kind, &target)?;
        if !self.cfg().selected.contains_key(&entry.kind) {
            self.update_cfg(|c| {
                c.selected.insert(entry.kind.clone(), dir_name.clone());
            })?;
        }
        self.write_shims()?;
        crate::info!("✔ Đã cài {} → {}", entry.label, target.display());
        Ok(target)
    }

    fn post_install(&self, kind: &str, dir: &std::path::Path) -> Result<()> {
        match kind {
            "php" | "frankenphp" => {
                crate::phpini::ensure_ini(dir, &self.ini_context())?;
            }
            "composer" => {
                // composer.bat cạnh composer.phar
                std::fs::write(dir.join("composer.bat"), "@php \"%~dp0composer.phar\" %*\r\n")?;
            }
            _ => {}
        }
        Ok(())
    }

    pub fn ini_context(&self) -> crate::phpini::IniContext {
        let c = self.cfg();
        crate::phpini::IniContext {
            cacert: self.current_dir("cacert").map(|d| d.join("cacert.pem")),
            smtp_port: if c.mailpit { Some(c.mailpit_smtp_port) } else { None },
            tmp_dir: self.paths.tmp(),
        }
    }

    /// Các thư mục đưa vào PATH cho Terminal.
    pub fn tool_paths(&self) -> Vec<PathBuf> {
        let mut v = vec![self.paths.shims()];
        for kind in ["php", "composer", "nodejs"] {
            if let Some(d) = self.current_dir(kind) {
                v.push(d);
            }
        }
        if let Some(git) = self.find_exe("git", "git") {
            if let Some(p) = git.parent() {
                v.push(p.to_path_buf());
            }
        }
        for (kind, tool) in [("mariadb", "mysql"), ("mysql", "mysql"), ("postgresql", "psql"), ("redis", "redis-cli")] {
            if let Some(p) = self.find_exe(kind, tool).and_then(|p| p.parent().map(|x| x.to_path_buf())) {
                v.push(p);
            }
        }
        v
    }

    /// bin/shims/*.cmd → trỏ tới phiên bản đang dùng. Thêm bin/shims vào PATH 1 lần là đủ.
    pub fn write_shims(&self) -> Result<()> {
        let dir = self.paths.shims();
        std::fs::create_dir_all(&dir)?;
        for e in std::fs::read_dir(&dir)?.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
        let shim = |name: &str, target: Option<PathBuf>, call: bool| -> Result<()> {
            if let Some(t) = target {
                let body = if call {
                    format!("@call \"{}\" %*\r\n", t.display())
                } else {
                    format!("@\"{}\" %*\r\n", t.display())
                };
                std::fs::write(dir.join(format!("{name}.cmd")), body)?;
            }
            Ok(())
        };
        shim("php", self.find_exe("php", "php"), false)?;
        if let (Some(php), Some(c)) = (self.find_exe("php", "php"), self.current_dir("composer")) {
            std::fs::write(
                dir.join("composer.cmd"),
                format!("@\"{}\" \"{}\" %*\r\n", php.display(), c.join("composer.phar").display()),
            )?;
        }
        shim("frankenphp", self.find_exe("frankenphp", "frankenphp"), false)?;
        shim("node", self.find_exe("nodejs", "node"), false)?;
        if let Some(n) = self.current_dir("nodejs") {
            for t in ["npm", "npx", "corepack"] {
                let p = n.join(format!("{t}.cmd"));
                if p.exists() {
                    shim(t, Some(p), true)?;
                }
            }
        }
        let db = self.cfg().database.kind().unwrap_or("mariadb");
        for t in ["mysql", "mysqldump", "mariadb", "mariadb-dump"] {
            shim(t, self.find_exe(db, t), false)?;
        }
        shim("psql", self.find_exe("postgresql", "psql"), false)?;
        shim("redis-cli", self.find_exe("redis", "redis-cli"), false)?;
        shim("git", self.find_exe("git", "git"), false)?;
        Ok(())
    }

    // ───────────── Tác vụ nền ─────────────

    pub fn spawn_task<F>(&self, title: impl Into<String>, f: F)
    where
        F: FnOnce(&TaskHandle) -> Result<()> + Send + 'static,
    {
        let id = {
            let mut n = self.next_task.lock().unwrap();
            *n += 1;
            *n
        };
        let title = title.into();
        self.tasks.lock().unwrap().push(TaskInfo {
            id,
            title: title.clone(),
            status: String::new(),
            progress: -1.0,
            done: false,
            error: None,
        });
        let h = TaskHandle { id, list: self.tasks.clone() };
        std::thread::spawn(move || {
            let res = f(&h);
            if let Err(e) = &res {
                crate::error!("{title}: {e:#}");
            }
            h.update(|t| {
                t.done = true;
                t.progress = 1.0;
                t.error = res.err().map(|e| format!("{e:#}"));
            });
        });
    }

    pub fn clear_finished_tasks(&self) {
        self.tasks.lock().unwrap().retain(|t| !t.done);
    }
}
