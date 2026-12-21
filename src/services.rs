//! Service definitions (web server + PHP, MariaDB, PostgreSQL, Redis, Mailpit,
//! Go apps, background processes) and how to start/stop them.
//!
//! A service shows up on the Dashboard as soon as one version of it is installed in
//! Packages. Its "Auto" checkbox decides whether Start All starts it. MariaDB and
//! PostgreSQL can run side by side (each has its own port).

use crate::config::WebServer;
use crate::core::Core;
use crate::paths::exe;
use crate::supervisor::ServiceSpec;
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Command;

pub const GROUPS: &[&str] = &["web", "mariadb", "postgres", "redis", "mailpit", "apps", "procs"];

/// Web servers that are installed (in display order).
pub fn installed_web_servers(core: &Core) -> Vec<WebServer> {
    WebServer::ALL.into_iter().filter(|w| !core.installed(w.kind()).is_empty()).collect()
}

fn app_sites(core: &Core) -> Vec<crate::vhost::Site> {
    crate::vhost::site_list(core).into_iter().filter(|s| s.app.is_some()).collect()
}

pub fn group_label(core: &Core, g: &str) -> String {
    let c = core.cfg();
    match g {
        "web" => c.web_server.label().to_string(),
        "mariadb" => "MariaDB".into(),
        "postgres" => "PostgreSQL".into(),
        "redis" => "Redis".into(),
        "mailpit" => "Mailpit".into(),
        "apps" => format!("Go apps ({})", app_sites(core).len()),
        "procs" => format!("Processes ({})", c.processes.len()),
        _ => g.into(),
    }
}

/// Package kind (folder under bin/) behind a group.
pub fn group_kind(core: &Core, g: &str) -> Option<&'static str> {
    match g {
        "web" => Some(core.cfg().web_server.kind()),
        "mariadb" => Some("mariadb"),
        "postgres" => Some("postgresql"),
        "redis" => Some("redis"),
        "mailpit" => Some("mailpit"),
        "apps" => Some("go"),
        _ => None,
    }
}

/// Shown on the Dashboard: something to run is installed / defined.
pub fn group_available(core: &Core, g: &str) -> bool {
    match g {
        "web" => !installed_web_servers(core).is_empty(),
        "apps" => core.cfg().auto_vhosts && !app_sites(core).is_empty(),
        "procs" => !core.cfg().processes.is_empty(),
        _ => group_kind(core, g).map(|k| !core.installed(k).is_empty()).unwrap_or(false),
    }
}

/// "Auto" checkbox: included in Start All.
pub fn group_autostart(core: &Core, g: &str) -> bool {
    let c = core.cfg();
    match g {
        "web" => c.web,
        "mariadb" => c.mariadb,
        "postgres" => c.postgres,
        "redis" => c.redis,
        "mailpit" => c.mailpit,
        "apps" => true,
        "procs" => c.processes.iter().any(|p| p.autostart),
        _ => false,
    }
}

pub fn set_group_autostart(core: &Core, g: &str, on: bool) -> Result<()> {
    core.update_cfg(|c| match g {
        "web" => c.web = on,
        "mariadb" => c.mariadb = on,
        "postgres" => c.postgres = on,
        "redis" => c.redis = on,
        "mailpit" => c.mailpit = on,
        "procs" => c.processes.iter_mut().for_each(|p| p.autostart = on),
        _ => {}
    })
}

/// Kept for callers that only need "available and auto".
pub fn group_enabled(core: &Core, g: &str) -> bool {
    group_available(core, g) && group_autostart(core, g)
}

pub fn group_ports(core: &Core, g: &str) -> String {
    let c = core.cfg();
    match g {
        "web" => {
            if c.ssl { format!("{}, {}", c.http_port, c.https_port) } else { c.http_port.to_string() }
        }
        "mariadb" => c.mariadb_port.to_string(),
        "postgres" => c.postgres_port.to_string(),
        "redis" => c.redis_port.to_string(),
        "mailpit" => format!("{} / {}", c.mailpit_smtp_port, c.mailpit_ui_port),
        "procs" => c.processes.iter().map(|p| p.name.clone()).collect::<Vec<_>>().join(", "),
        "apps" => {
            let ports: Vec<String> = app_sites(core).iter().filter_map(|s| s.app.as_ref()).map(|a| a.port.to_string()).collect();
            let mut s = ports.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
            if ports.len() > 4 {
                s.push_str(", ...");
            }
            s
        }
        _ => String::new(),
    }
}

/// MariaDB port (kept as a function: MySQL support was removed).
pub fn mysql_like_port(core: &Core, _kind: &str) -> u16 {
    core.cfg().mariadb_port
}

/// A spec that runs a command line through the system shell (so `go run .`, `air`,
/// `npm run dev`, `php artisan queue:work --queue="a,b"` work as typed).
fn shell_spec(id: &str, group: &str, cmd: &str) -> ServiceSpec {
    if cfg!(windows) {
        let comspec = std::env::var("ComSpec").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into());
        let mut sp = spec(id, group, comspec.into());
        sp.raw_args = Some(format!("/D /S /C \"{cmd}\""));
        sp
    } else {
        let mut sp = spec(id, group, "/bin/sh".into());
        sp.args = vec!["-c".into(), cmd.to_string()];
        sp
    }
}

/// PostgreSQL drops Administrator rights when it runs (initdb/pg_ctl/postgres refuse to run
/// elevated). Folders created by an elevated Rustagon belong to Administrators, so give the
/// Users group full access or initdb cannot write its data / pg_ctl its log.
fn grant_users(dir: &Path) {
    #[cfg(windows)]
    {
        let mut c = Command::new("icacls");
        c.arg(dir).args(["/grant", "*S-1-5-32-545:(OI)(CI)F", "/T", "/Q"]);
        crate::platform::hide_window(&mut c);
        let _ = c.output();
    }
    #[cfg(not(windows))]
    let _ = dir;
}

/// One data folder per PostgreSQL major version (data files are not compatible across majors):
/// data/postgresql-19, data/postgresql-18 ...
pub fn pg_data_dir(core: &Core) -> std::path::PathBuf {
    let major = core
        .current_dir("postgresql")
        .and_then(|d| d.file_name().map(|n| n.to_string_lossy().to_string()))
        .and_then(|n| crate::catalog::version_key(&n).first().copied())
        .map(|m| format!("postgresql-{m}"))
        .unwrap_or_else(|| "postgresql".into());
    core.paths.data_of(&major)
}

/// Config files / folders you can edit for a service group (for the GUI "Config" menu).
pub fn config_files(core: &Core, group: &str) -> Vec<(String, std::path::PathBuf)> {
    let c = core.cfg();
    let p = &core.paths;
    let mut v: Vec<(String, std::path::PathBuf)> = vec![];
    let logs = p.logs();
    match group {
        "web" => {
            let etc = p.etc_of(c.web_server.kind());
            match c.web_server {
                WebServer::Nginx => {
                    v.push(("http.conf (your settings)".into(), etc.join("http.conf")));
                    v.push(("sites/ (your own vhosts)".into(), etc.join("sites")));
                    v.push(("nginx.conf (generated, read-only)".into(), etc.join("rustagon/nginx.conf")));
                    v.push(("nginx-error.log".into(), logs.join("nginx-error.log")));
                }
                WebServer::FrankenPHP => {
                    v.push(("global.caddy (your global options)".into(), etc.join("global.caddy")));
                    v.push(("sites/ (your own sites)".into(), etc.join("sites")));
                    v.push(("Caddyfile (generated, read-only)".into(), etc.join("rustagon/Caddyfile")));
                }
            }
            let php_kind = if c.uses_php_cgi() { "php" } else { "frankenphp" };
            if let Some(d) = core.home_of(php_kind) {
                v.push(("php.ini".into(), d.join("php.ini")));
            }
            v.push(("web.log".into(), logs.join("web.log")));
        }
        "mariadb" => {
            v.push(("my.ini (your settings)".into(), p.etc_of(group).join("my.ini")));
            v.push(("data folder".into(), p.data_of(group)));
            v.push((format!("{group}-error.log"), logs.join(format!("{group}-error.log"))));
            v.push((format!("{group}.log"), logs.join(format!("{group}.log"))));
        }
        "postgres" => {
            let d = pg_data_dir(core);
            v.push(("postgresql.conf".into(), d.join("postgresql.conf")));
            v.push(("pg_hba.conf".into(), d.join("pg_hba.conf")));
            v.push(("data folder".into(), d));
            v.push(("postgres.log".into(), logs.join("postgres.log")));
        }
        "redis" => {
            v.push(("redis.conf (your settings)".into(), p.etc_of("redis").join("redis.conf")));
            v.push(("redis.log".into(), logs.join("redis.log")));
        }
        "mailpit" => v.push(("mailpit.log".into(), logs.join("mailpit.log"))),
        "procs" => {
            for pr in &c.processes {
                v.push((format!("{} log", pr.name), logs.join(format!("proc-{}.log", crate::vhost::slug(&pr.name)))));
            }
        }
        "apps" => {
            for s in app_sites(core) {
                v.push((format!("{} log", s.domain), logs.join(format!("app-{}.log", crate::vhost::slug(&s.name)))));
                v.push((format!("{} .rustagon.toml", s.domain), s.dir.join(".rustagon.toml")));
            }
        }
        _ => {}
    }
    v.push(("rustagon.toml (ports, extra_args, env, processes)".into(), p.config_file()));
    v
}

fn spec(id: &str, group: &str, exe: std::path::PathBuf) -> ServiceSpec {
    ServiceSpec {
        id: id.into(),
        group: group.into(),
        exe,
        args: vec![],
        raw_args: None,
        cwd: None,
        env: vec![],
        port: None,
        restart: false,
        stop_cmd: None,
        external: false,
    }
}

fn s(x: impl AsRef<std::ffi::OsStr>) -> String {
    x.as_ref().to_string_lossy().to_string()
}

/// Prepare (write config, init data) and return the processes of a group.
pub fn prepare(core: &Core, group: &str) -> Result<Vec<ServiceSpec>> {
    let c = core.cfg();
    let p = &core.paths;
    match group {
        "web" => {
            // The selected server is not installed but another one is -> use that one
            let installed = installed_web_servers(core);
            if !installed.contains(&c.web_server) {
                if let Some(w) = installed.first().copied() {
                    crate::info!("{} is not installed - using {}", c.web_server.label(), w.label());
                    core.update_cfg(|x| x.web_server = w)?;
                }
            }
            let c = core.cfg();
            crate::vhost::sync(core, true)?;
            let mut v = vec![];
            if c.uses_php_cgi() {
                let php_cgi = core.require_exe("php", "php-cgi")?;
                let php_dir = php_cgi.parent().unwrap().to_path_buf();
                for i in 0..c.php_cgi_workers.max(1) {
                    let port = c.php_cgi_port + i as u16;
                    let mut sp = spec(&format!("php-cgi-{i}"), "web", php_cgi.clone());
                    sp.args = vec!["-b".into(), format!("127.0.0.1:{port}"), "-c".into(), s(php_dir.join("php.ini"))];
                    sp.cwd = Some(php_dir.clone());
                    // 0 = never exit after N requests; the supervisor still restarts on crash
                    sp.env = vec![("PHP_FCGI_MAX_REQUESTS".into(), "0".into()), ("PHP_FCGI_CHILDREN".into(), "0".into())];
                    sp.port = Some(port);
                    sp.restart = true;
                    v.push(sp);
                }
            }
            match c.web_server {
                WebServer::Nginx => {
                    let nginx = core.require_exe("nginx", "nginx")?;
                    let srv = nginx.parent().unwrap().to_path_buf();
                    let conf = p.etc_of("nginx").join("rustagon").join("nginx.conf");
                    // nginx on Windows needs logs/ and temp/ under its prefix
                    std::fs::create_dir_all(srv.join("logs"))?;
                    std::fs::create_dir_all(srv.join("temp"))?;
                    test_config(&nginx, &["-t", "-p", &s(&srv), "-c", &s(&conf)])?;
                    let mut sp = spec("web", "web", nginx.clone());
                    sp.args = vec!["-p".into(), s(&srv), "-c".into(), s(&conf)];
                    sp.cwd = Some(srv.clone());
                    sp.port = Some(c.http_port);
                    sp.stop_cmd = Some((nginx, vec!["-p".into(), s(&srv), "-c".into(), s(&conf), "-s".into(), "quit".into()]));
                    v.push(sp);
                }
                WebServer::FrankenPHP => {
                    let fp = core.require_exe("frankenphp", "frankenphp")?;
                    let dir = fp.parent().unwrap().to_path_buf();
                    let conf = p.etc_of("frankenphp").join("rustagon").join("Caddyfile");
                    let mut sp = spec("web", "web", fp.clone());
                    sp.args = vec!["run".into(), "--config".into(), s(&conf), "--adapter".into(), "caddyfile".into()];
                    sp.cwd = Some(dir.clone());
                    sp.env = vec![("PHPRC".into(), s(&dir)), ("XDG_DATA_HOME".into(), s(p.tmp().join("caddy")))];
                    sp.port = Some(c.http_port);
                    sp.stop_cmd = Some((fp, vec!["stop".into(), "--address".into(), "127.0.0.1:2019".into()]));
                    v.push(sp);
                }
            }
            Ok(v)
        }
        "mariadb" => {
            let kind = group;
            let port = mysql_like_port(core, kind);
            let dir = core.require_dir(kind)?;
            let names: &[&str] = if kind == "mariadb" { &["mariadbd", "mysqld"] } else { &["mysqld"] };
            let server = names
                .iter()
                .find_map(|n| crate::paths::find_file(&dir, &exe(n), 3))
                .with_context(|| format!("{} not found in {}", exe(names[0]), dir.display()))?;
            // basedir = folder that contains bin\ and share\ (works even if the zip had an extra top folder)
            let base = server.parent().and_then(Path::parent).unwrap_or(&dir).to_path_buf();
            let data = p.data_of(kind);
            let ini = p.etc_of(kind).join("my.ini");
            // replace the untouched 0.3 default (its skip-name-resolve blocked root@127.0.0.1)
            if std::fs::read_to_string(&ini).map(|t| t == MY_INI_03).unwrap_or(false) {
                std::fs::write(&ini, MY_INI)?;
            }
            crate::vhost::user_file(&ini, MY_INI)?;
            // Machine paths/port are passed on the command line (they override my.ini),
            // so my.ini only holds your tuning and survives moves/port changes.
            let path_args = vec![
                format!("--basedir={}", s(&base)),
                format!("--datadir={}", s(&data)),
                format!("--port={port}"),
                format!("--tmpdir={}", s(p.tmp())),
                format!("--log-error={}", s(p.logs().join(format!("{kind}-error.log")))),
            ];
            #[cfg(not(windows))]
            let path_args = {
                let mut a = path_args;
                a.push(format!("--socket={}", s(p.tmp().join(format!("{kind}.sock")))));
                a
            };
            if !data.join("mysql").is_dir() {
                init_mariadb(core, &base, &data)?;
            }
            let mut sp = spec(kind, kind, server);
            sp.args = vec![format!("--defaults-file={}", s(&ini))];
            sp.args.extend(path_args);
            sp.port = Some(port);
            let admins: &[&str] = if kind == "mariadb" { &["mariadb-admin", "mysqladmin"] } else { &["mysqladmin"] };
            if let Some(a) = admins.iter().find_map(|n| crate::paths::find_file(&base, &exe(n), 2)) {
                let mut args = vec!["-uroot".into(), format!("--port={port}"), "--protocol=tcp".into()];
                if !c.mysql_root_password.is_empty() {
                    args.push(format!("-p{}", c.mysql_root_password));
                }
                args.push("shutdown".into());
                sp.stop_cmd = Some((a, args));
            }
            Ok(vec![sp])
        }
        "postgres" => {
            let pg = core.require_exe("postgresql", "postgres")?;
            let bin = pg.parent().unwrap().to_path_buf();
            let data = pg_data_dir(core);
            if !data.join("PG_VERSION").exists() {
                std::fs::create_dir_all(&data)?;
                grant_users(&data);
                grant_users(&p.logs());
                crate::info!("Initializing PostgreSQL (user postgres, no password)...");
                run_ok(Command::new(bin.join(exe("initdb"))).args(["-D", &s(&data), "-U", "postgres", "-A", "trust", "-E", "UTF8", "--locale=C"]))?;
                // Written once - postgresql.conf is yours afterwards
                let conf = data.join("postgresql.conf");
                let mut text = std::fs::read_to_string(&conf).unwrap_or_default();
                text.push_str("\n# Added by Rustagon at init (edit freely)\nlisten_addresses = '127.0.0.1'\nunix_socket_directories = ''\nlogging_collector = off\n");
                std::fs::write(&conf, text)?;
            }
            // Started through pg_ctl: on Windows it drops Administrator rights itself
            // (postgres.exe refuses to run elevated, e.g. when Rustagon runs as admin)
            let pg_ctl = bin.join(exe("pg_ctl"));
            let _ = pg; // postgres.exe must exist (checked above)
            let stop = vec!["stop".into(), "-D".into(), s(&data), "-m".into(), "fast".into(), "-w".into()];
            // a server left running from this data folder (e.g. after a crash): stop it cleanly first
            let quiet = |args: &[String]| {
                let mut c = Command::new(&pg_ctl);
                c.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
                crate::platform::hide_window(&mut c);
                c.status().map(|st| st.success()).unwrap_or(false)
            };
            if quiet(&["status".into(), "-D".into(), s(&data)]) {
                crate::info!("PostgreSQL from {} was still running - restarting it", data.display());
                quiet(&stop);
            }
            let mut sp = spec("postgres", "postgres", pg_ctl.clone());
            // postgresql.conf / pg_hba.conf in the data folder are yours to edit
            sp.args = vec![
                "start".into(),
                "-D".into(),
                s(&data),
                "-w".into(),
                "-t".into(),
                "60".into(),
                "-l".into(),
                s(p.logs().join("postgres.log")),
                "-o".into(),
                format!("-p {}", c.postgres_port),
            ];
            sp.external = true;
            sp.port = Some(c.postgres_port);
            sp.stop_cmd = Some((pg_ctl, stop));
            Ok(vec![sp])
        }
        "redis" => {
            let r = core.require_exe("redis", "redis-server")?;
            let data = p.data_of("redis");
            std::fs::create_dir_all(&data)?;
            let conf = p.etc_of("redis").join("redis.conf");
            crate::vhost::user_file(&conf, REDIS_CONF)?;
            let mut sp = spec("redis", "redis", r.clone());
            // Windows Redis builds are msys2/cygwin programs: they misread "C:\..." paths, so run
            // from the Rustagon folder and pass only relative paths with forward slashes
            sp.args = vec![
                "etc/redis/redis.conf".into(),
                "--port".into(),
                c.redis_port.to_string(),
                "--dir".into(),
                "data/redis".into(),
            ];
            sp.cwd = Some(p.root.clone());
            sp.port = Some(c.redis_port);
            Ok(vec![sp])
        }
        "apps" => {
            let mut v = vec![];
            let path = core.path_env();
            for site in app_sites(core) {
                let app = site.app.as_ref().unwrap();
                if app.cmd.trim_start().starts_with("go ") && core.find_exe("go", "go").is_none() {
                    bail!("{} is a Go app but Go is not installed (Packages tab > Go)", site.domain);
                }
                // {port} in cmd = the assigned port (also in the PORT environment variable)
                let cmd = app.cmd.replace("{port}", &app.port.to_string());
                let mut sp = shell_spec(&format!("app-{}", crate::vhost::slug(&site.name)), "apps", &cmd);
                sp.cwd = Some(site.dir.clone());
                sp.env = vec![
                    ("PORT".into(), app.port.to_string()),
                    ("HOST".into(), "127.0.0.1".into()),
                    ("APP_URL".into(), format!("{}://{}", if c.ssl { "https" } else { "http" }, site.domain)),
                    ("PATH".into(), path.to_string_lossy().to_string()),
                ];
                sp.port = Some(app.port);
                sp.restart = false;
                v.push(sp);
            }
            Ok(v)
        }
        "procs" => {
            let path = core.path_env();
            let mut v = vec![];
            for pr in c.processes.iter().filter(|x| x.autostart) {
                let mut sp = shell_spec(&format!("proc-{}", crate::vhost::slug(&pr.name)), "procs", &pr.cmd);
                sp.cwd = Some(match &pr.cwd {
                    Some(d) if Path::new(d).is_absolute() => d.into(),
                    Some(d) => p.root.join(d),
                    None => core.www(),
                });
                sp.env = vec![("PATH".into(), path.to_string_lossy().to_string())];
                v.push(sp);
            }
            Ok(v)
        }
        "mailpit" => {
            let m = core.require_exe("mailpit", "mailpit")?;
            let data = p.data_of("mailpit");
            std::fs::create_dir_all(&data)?;
            let mut sp = spec("mailpit", "mailpit", m);
            sp.args = vec![
                "--smtp".into(),
                format!("127.0.0.1:{}", c.mailpit_smtp_port),
                "--listen".into(),
                format!("127.0.0.1:{}", c.mailpit_ui_port),
                "--database".into(),
                s(data.join("mailpit.db")),
            ];
            sp.port = Some(c.mailpit_ui_port);
            Ok(vec![sp])
        }
        _ => bail!("Unknown service group: {group}"),
    }
}

/// Default my.ini (yours - created once, never overwritten). basedir/datadir/port/tmpdir/log-error
/// are passed on the command line by Rustagon.
const MY_INI: &str = "# Your MariaDB/MySQL settings. Rustagon creates this file once and never overwrites it.
# basedir, datadir, port, tmpdir and log-error are set by Rustagon on the command line.
[client]
default-character-set=utf8mb4

[mysqld]
bind-address=127.0.0.1
character-set-server=utf8mb4
collation-server=utf8mb4_unicode_ci
innodb_buffer_pool_size=256M
max_allowed_packet=256M
max_connections=200
explicit_defaults_for_timestamp=1
";

const MY_INI_03: &str = "# Your MariaDB/MySQL settings. Rustagon creates this file once and never overwrites it.
# basedir, datadir, port, tmpdir and log-error are set by Rustagon on the command line.
[client]
default-character-set=utf8mb4

[mysqld]
bind-address=127.0.0.1
character-set-server=utf8mb4
collation-server=utf8mb4_unicode_ci
innodb_buffer_pool_size=256M
max_allowed_packet=256M
max_connections=200
skip-name-resolve
explicit_defaults_for_timestamp=1
";

const REDIS_CONF: &str = "# Your Redis settings. Rustagon creates this file once and never overwrites it.
# port and dir are set by Rustagon on the command line.
bind 127.0.0.1
save 900 1
maxmemory 256mb
";

fn init_mariadb(core: &Core, base: &Path, data: &Path) -> Result<()> {
    let c = core.cfg();
    crate::info!("Initializing MariaDB data in {} ...", data.display());
    let installer = ["mariadb-install-db", "mysql_install_db"]
        .iter()
        .find_map(|n| crate::paths::find_file(base, &exe(n), 2))
        .context("mariadb-install-db.exe not found")?;
    let mut cmd = Command::new(installer);
    cmd.arg(format!("--datadir={}", s(data))).arg(format!("--port={}", c.mariadb_port));
    if !c.mysql_root_password.is_empty() {
        cmd.arg(format!("--password={}", c.mysql_root_password));
    }
    #[cfg(not(windows))]
    cmd.arg("--auth-root-authentication-method=normal");
    run_ok(&mut cmd)
}

fn run_ok(cmd: &mut Command) -> Result<()> {
    crate::platform::hide_window(cmd);
    let out = cmd.output().with_context(|| format!("Cannot run {:?}", cmd.get_program()))?;
    if !out.status.success() {
        bail!(
            "{:?} failed:\n{}{}",
            cmd.get_program(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(())
}

fn test_config(exe: &Path, args: &[&str]) -> Result<()> {
    let mut c = Command::new(exe);
    c.args(args);
    if let Some(d) = exe.parent() {
        c.current_dir(d);
    }
    run_ok(&mut c).context("Invalid web server configuration")
}

// ------------- High-level API -------------

/// Wait until a database accepts TCP connections (first start / crash recovery can take a while).
pub fn wait_ready(core: &Core, group: &str, secs: u64) -> Result<()> {
    let c = core.cfg();
    let port = match group {
        "mariadb" => mysql_like_port(core, group),
        "postgres" => c.postgres_port,
        "redis" => c.redis_port,
        _ => return Ok(()),
    };
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let t = std::time::Instant::now();
    while t.elapsed().as_secs() < secs {
        if std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(300)).is_ok() {
            std::thread::sleep(std::time::Duration::from_millis(300));
            return Ok(());
        }
        if core.sup.knows(group) && !core.sup.group_running(group) {
            bail!("{} stopped while starting - see its log", group_label(core, group));
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    bail!("{} did not open port {port} within {secs}s", group_label(core, group))
}

/// Run SQL with PostgreSQL's psql (user postgres).
pub fn pg_exec(core: &Core, sql: &str) -> Result<()> {
    let psql = core.find_exe("postgresql", "psql").context("psql not found")?;
    let c = core.cfg();
    run_ok(Command::new(psql).args([
        "-h",
        "127.0.0.1",
        "-p",
        &c.postgres_port.to_string(),
        "-U",
        "postgres",
        "-c",
        sql,
    ]))
}

/// Start one group (manual Start works whether or not "Auto" is ticked).
pub fn start_group(core: &Core, group: &str) -> Result<()> {
    if !group_available(core, group) {
        match group_kind(core, group) {
            Some(k) if group != "apps" => bail!("{k} is not installed - install it in the Packages tab"),
            _ => return Ok(()),
        }
    }
    let specs = prepare(core, group)?;
    let c = core.cfg();
    let base_env = core.tool_env();
    for mut sp in specs {
        let key = if sp.id.starts_with("php-cgi") { "php-cgi" } else { group };
        if let Some(extra) = c.extra_args.get(key) {
            sp.args.extend(extra.iter().cloned());
        }
        // isolation + [env] first, service-specific values (PATH, PORT...) win
        let mut env = base_env.clone();
        env.retain(|(k, _)| !sp.env.iter().any(|(k2, _)| k2.eq_ignore_ascii_case(k)));
        env.extend(sp.env.drain(..));
        sp.env = env;
        if let Err(e) = core.sup.start(sp) {
            core.sup.stop_group(group);
            return Err(e);
        }
    }
    // A bad config usually makes the server exit right away: report it here (with the log)
    // instead of showing a green light that turns grey a second later.
    if !matches!(group, "apps" | "procs") {
        for _ in 0..8 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            if let Some(msg) = core.sup.crash_of(group) {
                // the GUI's supervisor tick noticed it first
                core.sup.stop_group(group);
                core.sup.clear_crash(group);
                bail!("{} exited right after starting:\n{msg}", group_label(core, group));
            }
            let dead = core.sup.dead_in_group(group);
            if !dead.is_empty() {
                let id = &dead[0];
                // MariaDB/MySQL write their errors to <kind>-error.log, not to stdout
                let log_id = if group == "mariadb" { format!("{group}-error") } else { id.clone() };
                let tail = core.sup.log_tail(&log_id, 12);
                core.sup.stop_group(group);
                core.sup.clear_crash(group);
                bail!("{} exited right after starting. Last log lines (logs/{log_id}.log):\n{tail}", group_label(core, group));
            }
        }
    }
    crate::info!("{} is running", group_label(core, group));
    Ok(())
}

pub fn stop_group(core: &Core, group: &str) {
    core.sup.stop_group(group);
}

pub fn restart_group(core: &Core, group: &str) -> Result<()> {
    stop_group(core, group);
    start_group(core, group)
}

pub fn start_all(core: &Core) -> Result<()> {
    let mut errors = vec![];
    // web first, then databases etc.; Go apps/processes last (they may need the DB)
    for g in GROUPS {
        if group_enabled(core, g) && !core.sup.group_running(g) {
            if let Err(e) = start_group(core, g) {
                crate::error!("{}: {e:#}", group_label(core, g));
                errors.push(format!("{}: {e}", group_label(core, g)));
            }
        }
    }
    if errors.is_empty() { Ok(()) } else { bail!(errors.join("\n")) }
}

pub fn stop_all(core: &Core) {
    core.sup.stop_all();
}

/// Regenerate config and restart the web server if running ("Reload" button).
pub fn reload(core: &Core) -> Result<()> {
    let web = core.sup.group_running("web");
    if web {
        restart_group(core, "web")?;
    } else {
        crate::vhost::sync(core, true)?;
    }
    // Pick up new/removed Go apps
    if web || core.sup.group_running("apps") {
        stop_group(core, "apps");
        start_group(core, "apps")?;
    }
    Ok(())
}

/// Run SQL with the mysql client (used by Quick App to create databases).
pub fn mysql_exec(core: &Core, kind: &str, sql: &str) -> Result<()> {
    let c = core.cfg();
    let client = ["mariadb", "mysql"]
        .iter()
        .find_map(|n| core.find_exe(kind, n))
        .context("mysql client not found")?;
    let mut cmd = Command::new(client);
    cmd.args(["-uroot", "--protocol=tcp", &format!("--port={}", mysql_like_port(core, kind)), "-e", sql]);
    if !c.mysql_root_password.is_empty() {
        cmd.arg(format!("-p{}", c.mysql_root_password));
    }
    run_ok(&mut cmd)
}
