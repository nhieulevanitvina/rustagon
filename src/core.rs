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
    read_marker_key(dir, "id")
}

fn read_marker_key(dir: &std::path::Path, key: &str) -> Option<String> {
    let t: toml::Table = std::fs::read_to_string(dir.join(MARKER)).ok()?.parse().ok()?;
    t.get(key)?.as_str().map(str::to_string)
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
            "php" if c.uses_php_cgi() => Some("web"),
            "nginx" | "frankenphp" if c.web_server.kind() == kind => Some("web"),
            "mariadb" => Some("mariadb"),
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
        // an id ("php-8.4", "redis-8.2.1") or just a kind ("redis" = newest listed)
        let entry: Entry = {
            let cat = self.catalog.read().unwrap();
            cat.get(id).or_else(|| cat.first_of_kind(id)).cloned()
        }
        .ok_or_else(|| anyhow!("Unknown package '{id}' - see `rgn list`"))?;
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
            None => crate::download::extract_archive(&tmp, &target),
        };
        let _ = std::fs::remove_file(&tmp);
        if let Err(e) = placed {
            let _ = std::fs::remove_dir_all(&target); // no half-installed folders
            return Err(e);
        }
        write_marker(&target, &entry.id, &r.url);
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
    /// Like Laragon: pick a kind and a folder / zip / URL - that's it. The version folder keeps
    /// the source's own name (folder name, or zip file name without .zip), e.g.
    /// bin\php\php-8.3.37-Win32-vs16-x64. `name` overrides it.
    pub fn quick_add(
        &self,
        kind: &str,
        src: &str,
        name: Option<&str>,
        save: bool,
        progress: crate::download::Progress,
    ) -> Result<PathBuf> {
        let clean = |s: &str| -> String {
            s.trim().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).collect()
        };
        let kind = clean(kind).to_lowercase();
        if kind.is_empty() {
            anyhow::bail!("Choose what it is (php, nginx, mariadb, postgresql, ...)");
        }
        let src = src.trim().trim_matches('"').trim_end_matches(['\\', '/']);
        if src.is_empty() {
            anyhow::bail!("Choose a folder, a .zip file or paste a download URL");
        }
        let base = src.rsplit(['/', '\\']).next().unwrap_or(src).split('?').next().unwrap_or(src);
        let base = crate::download::strip_archive_ext(base);
        let mut dir_name = clean(name.filter(|n| !n.trim().is_empty()).unwrap_or(base));
        if dir_name.is_empty() {
            dir_name = format!("{kind}-custom");
        }
        // keep names recognisable as <kind>-...: "8.3.37" -> "php-8.3.37"
        if !dir_name.to_lowercase().starts_with(&kind) {
            dir_name = format!("{kind}-{dir_name}");
        }
        let version = dir_name.strip_prefix(&format!("{kind}-")).unwrap_or(&dir_name).to_string();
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
        let is_zip = crate::download::is_archive(&fname);
        if local.is_dir() {
            copy_dir(&local, &target)?;
        } else if is_zip {
            crate::download::extract_archive(&local, &target)?;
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
                    label: format!("{kind} {version} (added)"),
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
            "heidisql" | "postgresql" => self.sync_heidisql_libs(),
            "composer" => {
                // composer.bat next to composer.phar
                std::fs::write(dir.join("composer.bat"), "@php \"%~dp0composer.phar\" %*\r\n")?;
            }
            "pgadmin" => self.unpack_pgadmin(dir)?,
            _ => {}
        }
        if kind == "pgadmin" || dir.join(catalog::PGADMIN_SETUP).exists() {
            self.write_pgadmin_config(dir)?;
        }
        Ok(())
    }

    /// pgAdmin ships only as an Inno Setup installer that innoextract cannot read (newer Inno
    /// Setup). Run it silently in per-user mode (/CURRENTUSER: no admin, no UAC) straight into
    /// the version folder, then remove what it registered in Windows (uninstall entry, Start
    /// menu / desktop shortcuts) and its uninstaller: the folder is then a portable pgAdmin.
    fn unpack_pgadmin(&self, dir: &std::path::Path) -> Result<()> {
        let setup = dir.join(catalog::PGADMIN_SETUP);
        if !setup.exists() {
            return Ok(()); // Quick add of an already installed pgAdmin folder
        }
        #[cfg(not(windows))]
        {
            anyhow::bail!("pgAdmin can only be set up on Windows");
        }
        #[allow(unreachable_code)]
        {
            let log = self.paths.logs().join("pgadmin-setup.log");
            let _ = std::fs::remove_file(&log);
            crate::info!("Unpacking pgAdmin (silent per-user setup into {})...", dir.display());
            let mut child = std::process::Command::new(&setup)
                .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-", "/CURRENTUSER", "/NOICONS", "/NOCANCEL"])
                .arg(format!("/DIR={}", dir.display()))
                .arg(format!("/LOG={}", log.display()))
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(|e| anyhow!("Cannot run the pgAdmin installer: {e}"))?;
            let started = std::time::Instant::now();
            let status = loop {
                if let Some(st) = child.try_wait()? {
                    break Some(st);
                }
                if started.elapsed() > std::time::Duration::from_secs(600) {
                    let _ = child.kill();
                    break None;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            };
            self.cleanup_pgadmin_registration(dir);
            let ok = status.is_some_and(|s| s.success()) && find_file(dir, &exe("pgAdmin4"), 4).is_some();
            if !ok {
                let tail: Vec<String> = std::fs::read_to_string(&log)
                    .unwrap_or_default()
                    .lines()
                    .rev()
                    .take(15)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                anyhow::bail!(
                    "pgAdmin setup failed ({}). Last lines of logs\\pgadmin-setup.log:\n{}",
                    status.map(|s| format!("exit {:?}", s.code())).unwrap_or_else(|| "timed out".into()),
                    tail.join("\n")
                );
            }
            let _ = std::fs::remove_file(&setup);
            Ok(())
        }
    }

    /// Undo what the pgAdmin setup registered in Windows for this folder (best effort).
    fn cleanup_pgadmin_registration(&self, dir: &std::path::Path) {
        // uninstaller files
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                if n.starts_with("unins") && (n.ends_with(".exe") || n.ends_with(".dat") || n.ends_with(".msg")) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        #[cfg(windows)]
        {
            let d = dir.display().to_string().replace('\'', "''");
            let script = format!(
                r#"$d = '{d}'.TrimEnd('\')
Get-ChildItem 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' -ErrorAction SilentlyContinue | ForEach-Object {{
  $loc = (Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue).InstallLocation
  if ($loc -and $loc.TrimEnd('\') -ieq $d) {{ Remove-Item $_.PSPath -Recurse -Force }}
}}
$sh = New-Object -ComObject WScript.Shell
$roots = @([Environment]::GetFolderPath('Programs'), [Environment]::GetFolderPath('Desktop'))
Get-ChildItem $roots -Recurse -Filter *.lnk -ErrorAction SilentlyContinue | ForEach-Object {{
  $t = $sh.CreateShortcut($_.FullName).TargetPath
  if ($t -and $t.StartsWith($d, [StringComparison]::OrdinalIgnoreCase)) {{
    $par = $_.Directory.FullName
    Remove-Item $_.FullName -Force
    if (($roots -notcontains $par) -and -not (Get-ChildItem $par -Force)) {{ Remove-Item $par -Force }}
  }}
}}"#
            );
            let mut cmd = std::process::Command::new("powershell");
            cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            crate::platform::hide_window(&mut cmd);
            if let Err(e) = cmd.status() {
                crate::warn!("pgAdmin: could not remove its Windows registration: {e}");
            }
        }
    }

    /// config_local.py next to pgAdmin's web app: keep its data in Rustagon\data\pgadmin.
    /// The path is relative to the file, so moving the Rustagon folder keeps working.
    fn write_pgadmin_config(&self, dir: &std::path::Path) -> Result<()> {
        let Some(web) = find_file(dir, "pgAdmin4.py", 4).and_then(|p| p.parent().map(|x| x.to_path_buf())) else {
            return Ok(());
        };
        let ups = web.strip_prefix(&self.paths.root).map(|r| r.components().count()).unwrap_or(0);
        let data_expr = if ups > 0 {
            let dots = vec!["'..'"; ups].join(", ");
            format!("os.path.abspath(os.path.join(os.path.dirname(__file__), {dots}, 'data', 'pgadmin'))")
        } else {
            format!("r'{}'", self.paths.data_of("pgadmin").display())
        };
        let body = format!(
            "# Generated by Rustagon: keep pgAdmin's data inside the Rustagon folder\n\
             import os\n\
             DATA_DIR = {data_expr}\n\
             LOG_FILE = os.path.join(DATA_DIR, 'pgadmin4.log')\n\
             SQLITE_PATH = os.path.join(DATA_DIR, 'pgadmin4.db')\n\
             SESSION_DB_PATH = os.path.join(DATA_DIR, 'sessions')\n\
             STORAGE_DIR = os.path.join(DATA_DIR, 'storage')\n\
             AZURE_CREDENTIAL_CACHE_DIR = os.path.join(DATA_DIR, 'azurecredentialcache')\n\
             KERBEROS_CCACHE_DIR = os.path.join(DATA_DIR, 'krbccache')\n\
             os.makedirs(DATA_DIR, exist_ok=True)\n"
        );
        std::fs::create_dir_all(self.paths.data_of("pgadmin"))?;
        std::fs::write(web.join("config_local.py"), body)?;
        Ok(())
    }

    /// Start a GUI tool: heidisql | dbeaver | pgadmin (portable, data kept in Rustagon\data)
    pub fn open_tool(&self, kind: &str) -> Result<()> {
        let mut cmd = match kind {
            "heidisql" => {
                self.sync_heidisql_libs(); // libpq.dll for PostgreSQL connections
                std::process::Command::new(self.require_exe("heidisql", "heidisql")?)
            }
            "dbeaver" => {
                let mut c = std::process::Command::new(self.require_exe("dbeaver", "dbeaver")?);
                let ws = self.paths.data_of("dbeaver");
                std::fs::create_dir_all(&ws)?;
                c.arg("-data").arg(ws);
                c
            }
            "pgadmin" => {
                let dir = self.require_dir("pgadmin")?;
                self.write_pgadmin_config(&dir)?;
                let exe_path = self.require_exe("pgadmin", "pgAdmin4")?;
                let mut c = std::process::Command::new(&exe_path);
                if let Some(p) = exe_path.parent() {
                    c.current_dir(p);
                }
                c
            }
            other => anyhow::bail!("Unknown tool {other} (heidisql | dbeaver | pgadmin)"),
        };
        cmd.spawn().map_err(|e| anyhow!("Cannot start {kind}: {e}"))?;
        Ok(())
    }

    /// Database GUIs that are installed, in menu order.
    pub fn installed_db_tools(&self) -> Vec<&'static str> {
        ["heidisql", "dbeaver", "pgadmin"].into_iter().filter(|k| !self.installed(k).is_empty()).collect()
    }

    /// Folder that holds a program's files, found from its executable (robust against zips
    /// with an extra top folder): php -> dir of php.exe.
    pub fn home_of(&self, kind: &str) -> Option<PathBuf> {
        let (name, up) = match kind {
            "php" => ("php", 0),
            "frankenphp" => ("frankenphp", 0),
            "nginx" => ("nginx", 0),
            _ => return self.current_dir(kind),
        };
        let exe = self.find_exe(kind, name)?;
        let mut d = exe.parent()?.to_path_buf();
        for _ in 0..up {
            d = d.parent()?.to_path_buf();
        }
        Some(d)
    }

    /// PHP version compiled into the active FrankenPHP ("PHP 8.6.0"), from `frankenphp version`;
    /// cached in the version folder's marker file so it runs only once per install.
    pub fn frankenphp_php(&self) -> Option<String> {
        let dir = self.current_dir("frankenphp")?;
        if let Some(v) = read_marker_key(&dir, "php") {
            return Some(v);
        }
        let exe_path = self.find_exe("frankenphp", "frankenphp")?;
        let mut cmd = std::process::Command::new(exe_path);
        cmd.arg("version");
        crate::platform::hide_window(&mut cmd);
        let out = cmd.output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let v = regex::Regex::new(r"PHP\s+(\d+\.\d+\.\d+)").ok()?.captures(&text)?.get(1)?.as_str().to_string();
        let v = format!("PHP {v}");
        let marker = dir.join(MARKER);
        let mut body = std::fs::read_to_string(&marker).unwrap_or_default();
        body.push_str(&format!("php = {v:?}\n"));
        let _ = std::fs::write(marker, body);
        Some(v)
    }

    /// HeidiSQL needs libpq*.dll in its own folder to talk to PostgreSQL ("No library selected").
    /// Copy PostgreSQL's client DLLs next to heidisql.exe (only files it does not have yet).
    pub fn sync_heidisql_libs(&self) {
        let (Some(heidi), Some(psql)) = (self.find_exe("heidisql", "heidisql"), self.find_exe("postgresql", "psql")) else {
            return;
        };
        let (hdir, pbin) = (heidi.parent().unwrap().to_path_buf(), psql.parent().unwrap().to_path_buf());
        if hdir.join("libpq.dll").exists() {
            return;
        }
        let mut n = 0;
        if let Ok(rd) = std::fs::read_dir(&pbin) {
            for e in rd.flatten() {
                let f = e.file_name().to_string_lossy().to_string();
                if f.to_lowercase().ends_with(".dll") && !hdir.join(&f).exists() && std::fs::copy(e.path(), hdir.join(&f)).is_ok() {
                    n += 1;
                }
            }
        }
        if n > 0 {
            crate::info!("Copied {n} PostgreSQL client DLLs to HeidiSQL - choose libpq.dll in its Library drop-down");
        }
    }

    /// Fill the quick lists from the official sources: 4 newest PHP branches, 2-4 recent
    /// FrankenPHP / Redis / Go / Node releases. Offline: the built-in entries stay.
    pub fn refresh_online_catalog_blocking(&self) {
        use catalog::*;
        let jobs: Vec<(&str, Result<Vec<Entry>>)> = vec![
            ("frankenphp", github_recent("php/frankenphp", r"(?i)^frankenphp-windows-x86_64\.zip$|Win32-vs\d+-x64\.zip$", 3, "frankenphp", "FrankenPHP")),
            ("redis", github_recent("redis-windows/redis-windows", r"(?i)^Redis-[\d.]+-Windows-x64-(msys2|cygwin)\.zip$", 2, "redis", "Redis")),
            ("go", go_recent(2)),
            ("nodejs", node_recent(2)),
            ("python", python_recent(2)),
        ];
        match online_php_minors() {
            Ok(m) => self.catalog.write().unwrap().add_php_minors(&m),
            Err(e) => crate::warn!("PHP release list: {e:#}"),
        }
        for (kind, r) in jobs {
            match r {
                Ok(list) if !list.is_empty() => self.catalog.write().unwrap().replace_builtin_kind(kind, list),
                Ok(_) => {}
                Err(e) => crate::warn!("{kind} release list: {e:#}"),
            }
        }
    }

    pub fn refresh_online_catalog(&self) {
        let c = self.clone();
        std::thread::spawn(move || c.refresh_online_catalog_blocking());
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
        if let Some(py) = self.find_exe("python", "python").and_then(|p| p.parent().map(|x| x.to_path_buf())) {
            v.push(py.join("Scripts")); // pip-installed commands
            v.push(py);
        }
        if let Some(uv) = self.find_exe("uv", "uv").and_then(|p| p.parent().map(|x| x.to_path_buf())) {
            v.push(uv);
        }
        // Anything you Quick-add under a custom kind (bin/<kind>/<version>) is put on the
        // Terminal PATH too (its folder and its bin/ sub folder).
        const KNOWN: &[&str] = &[
            "php", "nginx", "frankenphp", "mariadb", "postgresql", "redis", "mailpit", "nodejs",
            "composer", "go", "git", "heidisql", "adminer", "cacert", "shims", "python", "uv", "dbeaver",
            "pgadmin",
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
            v.push(d.join("uv").join("bin")); // uv tool install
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
                // Python: caches, `pip install --user` and `uv tool install` stay in Rustagon;
                // uv uses Rustagon's Python and never downloads its own
                ("PIP_CACHE_DIR".to_string(), s(t.join("pip-cache"))),
                ("PYTHONUSERBASE".to_string(), s(d.join("python"))),
                ("UV_CACHE_DIR".to_string(), s(t.join("uv-cache"))),
                ("UV_TOOL_DIR".to_string(), s(d.join("uv").join("tools"))),
                ("UV_TOOL_BIN_DIR".to_string(), s(d.join("uv").join("bin"))),
                ("UV_PYTHON_PREFERENCE".to_string(), "only-system".to_string()),
                ("UV_PYTHON_DOWNLOADS".to_string(), "never".to_string()),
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
        shim("python", self.find_exe("python", "python"), false)?;
        shim("pythonw", self.find_exe("python", "pythonw"), false)?;
        if let Some(py) = self.find_exe("python", "python") {
            std::fs::write(
                dir.join("pip.cmd"),
                format!("@echo off\r\nsetlocal\r\ncall \"%~dp0_env.cmd\"\r\n\"{}\" -m pip %*\r\nexit /b %ERRORLEVEL%\r\n", py.display()),
            )?;
        }
        shim("uv", self.find_exe("uv", "uv"), false)?;
        shim("uvx", self.find_exe("uv", "uvx"), false)?;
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
