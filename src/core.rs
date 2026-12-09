use crate::catalog::{self, Catalog, Entry};
use crate::config::Config;
use crate::paths::{Paths, exe, find_file};
use crate::supervisor::Supervisor;
use anyhow::{Result, anyhow};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

const MARKER: &str = ".rustagon-package";

/// Remember which catalog entry a version folder came from (for the Packages tab).
fn write_marker(dir: &std::path::Path, id: &str, source: &str) {
    let _ = std::fs::write(dir.join(MARKER), format!("id = {id:?}\nsource = {source:?}\n"));
}

fn read_marker(dir: &std::path::Path) -> Option<String> {
    let t: toml::Table = std::fs::read_to_string(dir.join(MARKER)).ok()?.parse().ok()?;
    t.get("id")?.as_str().map(str::to_string)
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let p = e.path();
        let t = to.join(e.file_name());
        if p.is_dir() {
            copy_dir(&p, &t)?;
        } else {
            std::fs::copy(&p, &t)?;
        }
    }
    Ok(())
}

/// Background task (download, quick app...) with progress for the GUI.
#[derive(Debug, Clone)]
pub struct TaskInfo {
    pub id: u64,
    pub title: String,
    pub status: String,
    /// 0..1, or < 0 when unknown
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

    /// Re-read rustagon.toml after it was edited by hand.
    pub fn reload_cfg(&self) -> Result<()> {
        let c = Config::load(&self.paths.config_file())?;
        *self.cfg.write().unwrap() = c;
        self.write_shims()?;
        crate::info!("Reloaded rustagon.toml");
        Ok(())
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

    // ------------- Installed versions -------------

    /// Installed version folders of a kind (newest first).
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

    /// Active version folder (from settings, else newest installed).
    pub fn current_dir(&self, kind: &str) -> Option<PathBuf> {
        let installed = self.installed(kind);
        let sel = self.cfg().selected.get(kind).cloned();
        let name = sel.filter(|s| installed.contains(s)).or_else(|| installed.first().cloned())?;
        Some(self.paths.bin_kind(kind).join(name))
    }

    pub fn require_dir(&self, kind: &str) -> Result<PathBuf> {
        self.current_dir(kind)
            .ok_or_else(|| anyhow!("{kind} is not installed. Open the Packages tab (or run `rgn install {kind}`) to download it."))
    }

    /// Find an executable in the active version: require_exe("php", "php-cgi")
    pub fn require_exe(&self, kind: &str, name: &str) -> Result<PathBuf> {
        let dir = self.require_dir(kind)?;
        find_file(&dir, &exe(name), 3).ok_or_else(|| anyhow!("{} not found in {}", exe(name), dir.display()))
    }

    pub fn find_exe(&self, kind: &str, name: &str) -> Option<PathBuf> {
        self.current_dir(kind).and_then(|d| find_file(&d, &exe(name), 3))
    }

    pub fn use_version(&self, kind: &str, dir_name: &str) -> Result<()> {
        if !self.installed(kind).iter().any(|d| d == dir_name) {
            anyhow::bail!("{kind}: {dir_name} is not installed");
        }
        self.update_cfg(|c| {
            c.selected.insert(kind.to_string(), dir_name.to_string());
        })?;
        self.write_shims()?;
        crate::info!("Switched {kind} to {dir_name}");
        Ok(())
    }

    /// Service group that runs a package kind (to refuse deleting files that are in use).
    fn group_using(&self, kind: &str) -> Option<&'static str> {
        let c = self.cfg();
        match kind {
            "php" if c.web_server.needs_php_cgi() => Some("web"),
            "nginx" | "apache" | "frankenphp" if c.web_server.kind() == kind => Some("web"),
            "mariadb" => Some("mariadb"),
            "mysql" => Some("mysql"),
            "postgresql" => Some("postgres"),
            "redis" => Some("redis"),
            "mailpit" => Some("mailpit"),
            "go" => Some("apps"),
            _ => None,
        }
    }

    fn ensure_not_running(&self, kind: &str, dir_name: &str) -> Result<()> {
        let is_current = self
            .current_dir(kind)
            .and_then(|d| d.file_name().map(|n| n == dir_name))
            .unwrap_or(false);
        if let Some(g) = self.group_using(kind) {
            if is_current && self.sup.group_running(g) {
                anyhow::bail!("{dir_name} is in use - stop {} first", crate::services::group_label(self, g));
            }
        }
        Ok(())
    }

    /// Uninstall one installed version (data folders in data\ are kept).
    pub fn remove_version(&self, kind: &str, dir_name: &str) -> Result<()> {
        self.ensure_not_running(kind, dir_name)?;
        let p = self.paths.bin_kind(kind).join(dir_name);
        std::fs::remove_dir_all(&p).map_err(|e| anyhow!("Cannot delete {} ({e}) - is a program still using it?", p.display()))?;
        if self.cfg().selected.get(kind).map(|s| s == dir_name).unwrap_or(false) {
            self.update_cfg(|c| {
                c.selected.remove(kind);
            })?;
        }
        // remove the now-empty bin\<kind> folder so the service disappears from the Dashboard
        let kind_dir = self.paths.bin_kind(kind);
        if std::fs::read_dir(&kind_dir).map(|mut r| r.next().is_none()).unwrap_or(false) {
            let _ = std::fs::remove_dir(&kind_dir);
        }
        self.write_shims()?;
        crate::info!("Uninstalled {}", p.display());
        Ok(())
    }

    /// Installed version folders that came from a catalog entry.
    pub fn installed_for_entry(&self, entry: &Entry) -> Vec<String> {
        self.installed(&entry.kind)
            .into_iter()
            .filter(|d| {
                let dir = self.paths.bin_kind(&entry.kind).join(d);
                match read_marker(&dir) {
                    Some(id) if id == entry.id => true,
                    // from another catalog entry
                    Some(id) if id != *d => false,
                    // Quick add (marker id = folder name) or no marker: match by version series
                    _ => {
                        // installed before markers existed: php-8.4 <-> php-8.4.15, postgresql-17 <-> postgresql-17.6
                        let series = entry.id.strip_prefix(&format!("{}-", entry.kind)).unwrap_or("");
                        let version = d.strip_prefix(&format!("{}-", entry.kind)).unwrap_or(d);
                        if !series.is_empty() && series.chars().next().unwrap().is_ascii_digit() {
                            version == series || version.starts_with(&format!("{series}."))
                        } else {
                            entry.id == entry.kind
                        }
                    }
                }
            })
            .collect()
    }

    // ------------- Package install -------------

    pub fn install(&self, id: &str, progress: crate::download::Progress) -> Result<PathBuf> {
        let entry: Entry = self
            .catalog
            .read()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow!("Package '{id}' is not in catalog.toml"))?;
        let r = catalog::resolve(&entry)?;
        let dir_name = format!("{}-{}", entry.kind, r.version);
        let target = self.paths.bin_kind(&entry.kind).join(&dir_name);
        if target.exists() {
            self.ensure_not_running(&entry.kind, &dir_name)?;
            crate::info!("{dir_name} already exists - reinstalling");
            std::fs::remove_dir_all(&target)?;
        }
        let fname = r.url.rsplit('/').next().unwrap_or("download.bin").split('?').next().unwrap_or("download.bin").to_string();
        let tmp = self.paths.tmp().join(&fname);
        crate::download::download(&r.url, &tmp, r.sha256.as_deref(), progress)?;
        std::fs::create_dir_all(&target)?;
        let placed = match &entry.single_file {
            Some(f) => std::fs::copy(&tmp, target.join(f)).map(|_| ()).map_err(anyhow::Error::from),
            None => crate::download::extract_zip(&tmp, &target),
        };
        let _ = std::fs::remove_file(&tmp);
        if let Err(e) = placed {
            let _ = std::fs::remove_dir_all(&target); // no half-installed folders
            return Err(e);
        }
        write_marker(&target, &entry.id, &r.url);
        // PHP needs a CA bundle for HTTPS (composer, curl) - fetch it along with PHP
        if matches!(entry.kind.as_str(), "php" | "frankenphp") && self.installed("cacert").is_empty() && entry.id != "cacert" {
            if let Err(e) = self.install("cacert", &|_, _| {}) {
                crate::warn!("Could not install the CA bundle: {e:#}");
            }
        }
        self.post_install(&entry.kind, &target)?;
        if !self.cfg().selected.contains_key(&entry.kind) {
            self.update_cfg(|c| {
                c.selected.insert(entry.kind.clone(), dir_name.clone());
            })?;
        }
        self.write_shims()?;
        crate::info!("Installed {} -> {}", entry.label, target.display());
        Ok(target)
    }

    /// Quick add (like Laragon's): install from a URL or a local zip / file / folder into
    /// bin/<kind>/<kind>-<version>. With `save`, a URL is remembered in catalog.toml.
    pub fn quick_add(
        &self,
        kind: &str,
        version: &str,
        src: &str,
        save: bool,
        progress: crate::download::Progress,
    ) -> Result<PathBuf> {
        let clean = |s: &str| -> String {
            s.trim().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).collect()
        };
        let (kind, version) = (clean(kind).to_lowercase(), clean(version));
        if kind.is_empty() || version.is_empty() {
            anyhow::bail!("Kind and version are required (e.g. kind = postgresql, version = 19.0)");
        }
        let src = src.trim().trim_matches('"');
        let dir_name = format!("{kind}-{version}");
        let target = self.paths.bin_kind(&kind).join(&dir_name);
        if target.exists() {
            anyhow::bail!("{} already exists - delete it first", target.display());
        }
        let is_url = src.starts_with("http://") || src.starts_with("https://");
        let fname = if is_url {
            src.rsplit('/').next().unwrap_or("download").split('?').next().unwrap_or("download").to_string()
        } else {
            std::path::Path::new(src).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
        };
        let local = if is_url {
            let tmp = self.paths.tmp().join(if fname.is_empty() { "download.zip" } else { &fname });
            crate::download::download(src, &tmp, None, progress)?;
            tmp
        } else {
            PathBuf::from(src)
        };
        if !local.exists() {
            anyhow::bail!("Not found: {}", local.display());
        }
        let is_zip = fname.to_lowercase().ends_with(".zip");
        if local.is_dir() {
            copy_dir(&local, &target)?;
        } else if is_zip {
            crate::download::extract_zip(&local, &target)?;
        } else {
            std::fs::create_dir_all(&target)?;
            std::fs::copy(&local, target.join(&fname))?;
        }
        if is_url {
            let _ = std::fs::remove_file(&local);
        }
        write_marker(&target, &dir_name, src);
        self.post_install(&kind, &target)?;
        if !self.cfg().selected.contains_key(&kind) {
            self.update_cfg(|c| {
                c.selected.insert(kind.clone(), dir_name.clone());
            })?;
        }
        if save && is_url {
            Catalog::save_user_entry(
                &self.paths.catalog_file(),
                Entry {
                    id: dir_name.clone(),
                    kind: kind.clone(),
                    label: format!("{kind} {version} (quick add)"),
                    source: catalog::Source::Url { url: src.to_string(), version: version.clone() },
                    single_file: if is_zip { None } else { Some(fname.clone()) },
                    note: None,
                },
            )?;
            *self.catalog.write().unwrap() = Catalog::load(&self.paths.catalog_file())?;
        }
        self.write_shims()?;
        crate::info!("Quick add: installed {dir_name} -> {}", target.display());
        Ok(target)
    }

    fn post_install(&self, kind: &str, dir: &std::path::Path) -> Result<()> {
        match kind {
            "php" | "frankenphp" => {
                let home = find_file(dir, &exe(kind), 3)
                    .and_then(|p| p.parent().map(|x| x.to_path_buf()))
                    .unwrap_or_else(|| dir.to_path_buf());
                crate::phpini::ensure_ini(&home, &self.ini_context())?;
            }
            "composer" => {
                // composer.bat next to composer.phar
                std::fs::write(dir.join("composer.bat"), "@php \"%~dp0composer.phar\" %*\r\n")?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Folder that holds a program's files, found from its executable (robust against zips
    /// with an extra top folder): php -> dir of php.exe, apache -> parent of bin\httpd.exe.
    pub fn home_of(&self, kind: &str) -> Option<PathBuf> {
        let (name, up) = match kind {
            "php" => ("php", 0),
            "frankenphp" => ("frankenphp", 0),
            "nginx" => ("nginx", 0),
            "apache" => ("httpd", 1),
            _ => return self.current_dir(kind),
        };
        let exe = self.find_exe(kind, name)?;
        let mut d = exe.parent()?.to_path_buf();
        for _ in 0..up {
            d = d.parent()?.to_path_buf();
        }
        Some(d)
    }

    pub fn ini_context(&self) -> crate::phpini::IniContext {
        let c = self.cfg();
        crate::phpini::IniContext {
            cacert: self.current_dir("cacert").map(|d| d.join("cacert.pem")),
            smtp_port: if c.mailpit { Some(c.mailpit_smtp_port) } else { None },
            tmp_dir: self.paths.tmp(),
        }
    }

    /// Folders prepended to PATH for the Terminal.
    pub fn tool_paths(&self) -> Vec<PathBuf> {
        let mut v = vec![self.paths.shims()];
        for kind in ["php", "composer", "nodejs"] {
            if let Some(d) = self.current_dir(kind) {
                v.push(d);
            }
        }
        if let Some(go) = self.find_exe("go", "go").and_then(|p| p.parent().map(|x| x.to_path_buf())) {
            v.push(go);
        }
        // Anything you Quick-add under a custom kind (bin/<kind>/<version>) is put on the
        // Terminal PATH too (its folder and its bin/ sub folder).
        const KNOWN: &[&str] = &[
            "php", "nginx", "apache", "frankenphp", "mariadb", "mysql", "postgresql", "redis", "mailpit", "nodejs",
            "composer", "go", "git", "heidisql", "adminer", "cacert", "shims",
        ];
        if let Ok(rd) = std::fs::read_dir(self.paths.bin()) {
            let mut kinds: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
            kinds.sort();
            for k in kinds.iter().filter(|k| !KNOWN.contains(&k.as_str())) {
                if let Some(d) = self.current_dir(k) {
                    if d.join("bin").is_dir() {
                        v.push(d.join("bin"));
                    }
                    v.push(d);
                }
            }
        }
        if self.cfg().isolate {
            // global tools installed through Rustagon stay inside its folder
            let d = self.paths.data();
            v.push(d.join("go").join("bin")); // go install
            v.push(d.join("npm")); // npm install -g
            v.push(d.join("composer").join("vendor").join("bin")); // composer global require
        } else if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            v.push(PathBuf::from(home).join("go").join("bin"));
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

    /// Environment for services, apps, processes, Quick App commands and the Terminal:
    /// isolation variables (when `isolate = true`) + your `[env]` table from rustagon.toml.
    pub fn tool_env(&self) -> Vec<(String, String)> {
        let c = self.cfg();
        let mut v: Vec<(String, String)> = vec![];
        if c.isolate {
            let d = self.paths.data();
            let t = self.paths.tmp();
            let s = |p: PathBuf| p.to_string_lossy().to_string();
            v.extend([
                ("GOPATH".to_string(), s(d.join("go"))),
                ("GOMODCACHE".to_string(), s(d.join("go").join("pkg").join("mod"))),
                ("GOCACHE".to_string(), s(t.join("go-build"))),
                ("GOENV".to_string(), s(self.paths.etc_of("go").join("env"))),
                ("COMPOSER_HOME".to_string(), s(d.join("composer"))),
                ("COMPOSER_CACHE_DIR".to_string(), s(t.join("composer-cache"))),
                ("npm_config_cache".to_string(), s(t.join("npm-cache"))),
                ("npm_config_prefix".to_string(), s(d.join("npm"))),
                ("YARN_CACHE_FOLDER".to_string(), s(t.join("yarn-cache"))),
            ]);
        }
        for (k, val) in &c.env {
            v.retain(|(k2, _)| !k2.eq_ignore_ascii_case(k));
            v.push((k.clone(), val.clone()));
        }
        v
    }

    /// PATH value for child processes: Rustagon tools first, then the system PATH.
    pub fn path_env(&self) -> std::ffi::OsString {
        let mut v = self.tool_paths();
        if let Some(old) = std::env::var_os("PATH") {
            v.extend(std::env::split_paths(&old));
        }
        std::env::join_paths(v).unwrap_or_default()
    }

    /// bin/shims/*.cmd point to the active versions. Add bin/shims to PATH once.
    pub fn write_shims(&self) -> Result<()> {
        let dir = self.paths.shims();
        std::fs::create_dir_all(&dir)?;
        for e in std::fs::read_dir(&dir)?.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
        // _env.cmd: Rustagon PATH + isolation/[env] variables; every shim loads it inside setlocal,
        // so nothing leaks into your own cmd session.
        let mut env_cmd = String::from("@rem Generated by Rustagon\r\n");
        let tools: Vec<String> = self.tool_paths().iter().map(|p| p.display().to_string()).collect();
        env_cmd.push_str(&format!("@set \"PATH={};%PATH%\"\r\n", tools.join(";")));
        for (k, v) in self.tool_env() {
            env_cmd.push_str(&format!("@set \"{k}={v}\"\r\n"));
        }
        std::fs::write(dir.join("_env.cmd"), env_cmd)?;
        let shim = |name: &str, target: Option<PathBuf>, call: bool| -> Result<()> {
            if let Some(t) = target {
                let run = if call { format!("call \"{}\" %*", t.display()) } else { format!("\"{}\" %*", t.display()) };
                let body = format!("@echo off\r\nsetlocal\r\ncall \"%~dp0_env.cmd\"\r\n{run}\r\nexit /b %ERRORLEVEL%\r\n");
                std::fs::write(dir.join(format!("{name}.cmd")), body)?;
            }
            Ok(())
        };
        shim("php", self.find_exe("php", "php"), false)?;
        if let (Some(php), Some(c)) = (self.find_exe("php", "php"), self.current_dir("composer")) {
            std::fs::write(
                dir.join("composer.cmd"),
                format!(
                    "@echo off\r\nsetlocal\r\ncall \"%~dp0_env.cmd\"\r\n\"{}\" \"{}\" %*\r\nexit /b %ERRORLEVEL%\r\n",
                    php.display(),
                    c.join("composer.phar").display()
                ),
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
        // mysql client: MariaDB's if installed (it talks to MySQL too), else MySQL's
        for t in ["mysql", "mysqldump", "mysqladmin", "mariadb", "mariadb-dump"] {
            shim(t, self.find_exe("mariadb", t).or_else(|| self.find_exe("mysql", t)), false)?;
        }
        for t in ["psql", "pg_dump", "pg_restore", "createdb", "dropdb"] {
            shim(t, self.find_exe("postgresql", t), false)?;
        }
        shim("redis-cli", self.find_exe("redis", "redis-cli"), false)?;
        shim("git", self.find_exe("git", "git"), false)?;
        shim("go", self.find_exe("go", "go"), false)?;
        shim("gofmt", self.find_exe("go", "gofmt"), false)?;
        Ok(())
    }

    // ------------- Background tasks -------------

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
