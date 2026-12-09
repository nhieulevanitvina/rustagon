//! Service definitions (Web, PHP, Database, PostgreSQL, Redis, Mailpit) and
//! how to start/stop them.

use crate::config::{Database, WebServer};
use crate::core::Core;
use crate::paths::{exe, fwd};
use crate::supervisor::ServiceSpec;
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Command;

pub const GROUPS: &[&str] = &["web", "apps", "procs", "database", "postgres", "redis", "mailpit"];

fn app_sites(core: &Core) -> Vec<crate::vhost::Site> {
    crate::vhost::site_list(core).into_iter().filter(|s| s.app.is_some()).collect()
}

pub fn group_label(core: &Core, g: &str) -> String {
    let c = core.cfg();
    match g {
        "web" => c.web_server.label().to_string(),
        "database" => c.database.label().to_string(),
        "postgres" => "PostgreSQL".into(),
        "redis" => "Redis".into(),
        "mailpit" => "Mailpit".into(),
        "apps" => format!("Apps (Go) x{}", app_sites(core).len()),
        "procs" => format!("Processes x{}", c.processes.iter().filter(|p| p.autostart).count()),
        _ => g.into(),
    }
}

pub fn group_kind(core: &Core, g: &str) -> Option<&'static str> {
    let c = core.cfg();
    match g {
        "web" => Some(c.web_server.kind()),
        "database" => c.database.kind(),
        "postgres" => Some("postgresql"),
        "redis" => Some("redis"),
        "mailpit" => Some("mailpit"),
        "apps" => Some("go"),
        "procs" => None,
        _ => None,
    }
}

pub fn group_enabled(core: &Core, g: &str) -> bool {
    let c = core.cfg();
    match g {
        "web" => true,
        "database" => c.database != Database::None,
        "postgres" => c.postgres,
        "redis" => c.redis,
        "mailpit" => c.mailpit,
        "apps" => c.auto_vhosts && !app_sites(core).is_empty(),
        "procs" => c.processes.iter().any(|p| p.autostart),
        _ => false,
    }
}

pub fn group_ports(core: &Core, g: &str) -> String {
    let c = core.cfg();
    match g {
        "web" => {
            if c.ssl { format!("{}, {}", c.http_port, c.https_port) } else { c.http_port.to_string() }
        }
        "database" => c.mysql_port.to_string(),
        "postgres" => c.postgres_port.to_string(),
        "redis" => c.redis_port.to_string(),
        "mailpit" => format!("{} / {}", c.mailpit_smtp_port, c.mailpit_ui_port),
        "procs" => c.processes.iter().filter(|p| p.autostart).map(|p| p.name.clone()).collect::<Vec<_>>().join(", "),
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

/// Run a command line through the system shell (so `go run .`, `air`, `npm run dev` work).
fn shell_cmd(cmd: &str) -> (std::path::PathBuf, Vec<String>) {
    if cfg!(windows) {
        let comspec = std::env::var("ComSpec").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into());
        (comspec.into(), vec!["/D".into(), "/C".into(), cmd.to_string()])
    } else {
        ("/bin/sh".into(), vec!["-c".into(), cmd.to_string()])
    }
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
                WebServer::Apache => {
                    v.push(("httpd.conf (your settings)".into(), etc.join("httpd.conf")));
                    v.push(("sites/ (your own vhosts)".into(), etc.join("sites")));
                    v.push(("httpd.conf (generated, read-only)".into(), etc.join("rustagon/httpd.conf")));
                    v.push(("apache-error.log".into(), logs.join("apache-error.log")));
                }
                WebServer::FrankenPHP => {
                    v.push(("global.caddy (your global options)".into(), etc.join("global.caddy")));
                    v.push(("sites/ (your own sites)".into(), etc.join("sites")));
                    v.push(("Caddyfile (generated, read-only)".into(), etc.join("rustagon/Caddyfile")));
                }
            }
            let php_kind = if c.web_server == WebServer::FrankenPHP { "frankenphp" } else { "php" };
            if let Some(d) = core.current_dir(php_kind) {
                v.push(("php.ini".into(), d.join("php.ini")));
            }
            v.push(("web.log".into(), logs.join("web.log")));
        }
        "database" => {
            if let Some(kind) = c.database.kind() {
                v.push(("my.ini (your settings)".into(), p.etc_of(kind).join("my.ini")));
                v.push(("data folder".into(), p.data_of(kind)));
                v.push((format!("{kind}-error.log"), logs.join(format!("{kind}-error.log"))));
            }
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
        cwd: None,
        env: vec![],
        port: None,
        restart: false,
        stop_cmd: None,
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
            crate::vhost::sync(core, true)?;
            let mut v = vec![];
            if c.web_server.needs_php_cgi() {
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
                WebServer::Apache => {
                    let httpd = core.require_exe("apache", "httpd")?;
                    let conf = p.etc_of("apache").join("rustagon").join("httpd.conf");
                    test_config(&httpd, &["-t", "-f", &s(&conf)])?;
                    let mut sp = spec("web", "web", httpd.clone());
                    sp.args = vec!["-f".into(), s(&conf), "-D".into(), "FOREGROUND".into()];
                    sp.cwd = httpd.parent().map(Path::to_path_buf);
                    sp.port = Some(c.http_port);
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
        "database" => match c.database {
            Database::None => Ok(vec![]),
            Database::MariaDB | Database::MySQL => {
                let kind = c.database.kind().unwrap();
                let base = core.require_dir(kind)?;
                let server = ["mariadbd", "mysqld"]
                    .iter()
                    .find_map(|n| crate::paths::find_file(&base, &exe(n), 2))
                    .with_context(|| format!("mysqld not found in {}", base.display()))?;
                let data = p.data_of(kind);
                let ini = p.etc_of(kind).join("my.ini");
                crate::vhost::user_file(&ini, MY_INI)?;
                // Machine paths/port are passed on the command line (they override my.ini),
                // so my.ini only holds your tuning and survives moves/port changes.
                let path_args = vec![
                    format!("--basedir={}", s(&base)),
                    format!("--datadir={}", s(&data)),
                    format!("--port={}", c.mysql_port),
                    format!("--tmpdir={}", s(p.tmp())),
                    format!("--log-error={}", s(p.logs().join(format!("{kind}-error.log")))),
                ];
                if !data.join("mysql").is_dir() {
                    init_mysql(core, kind, &base, &server, &data, &ini, &path_args)?;
                }
                let mut sp = spec("database", "database", server);
                sp.args = vec![format!("--defaults-file={}", s(&ini))];
                sp.args.extend(path_args);
                sp.args.push("--console".into());
                sp.port = Some(c.mysql_port);
                let admin = ["mariadb-admin", "mysqladmin"].iter().find_map(|n| crate::paths::find_file(&base, &exe(n), 2));
                if let Some(a) = admin {
                    let mut args = vec!["-uroot".into(), format!("--port={}", c.mysql_port), "--protocol=tcp".into()];
                    if !c.mysql_root_password.is_empty() {
                        args.push(format!("-p{}", c.mysql_root_password));
                    }
                    args.push("shutdown".into());
                    sp.stop_cmd = Some((a, args));
                }
                Ok(vec![sp])
            }
        },
        "postgres" => {
            let pg = core.require_exe("postgresql", "postgres")?;
            let bin = pg.parent().unwrap().to_path_buf();
            let data = pg_data_dir(core);
            if !data.join("PG_VERSION").exists() {
                std::fs::create_dir_all(&data)?;
                crate::info!("Initializing PostgreSQL (user postgres, no password)...");
                run_ok(Command::new(bin.join(exe("initdb"))).args(["-D", &s(&data), "-U", "postgres", "-A", "trust", "-E", "UTF8", "--locale=C"]))?;
                // Written once - postgresql.conf is yours afterwards
                let conf = data.join("postgresql.conf");
                let mut text = std::fs::read_to_string(&conf).unwrap_or_default();
                text.push_str("\n# Added by Rustagon at init (edit freely)\nlisten_addresses = '127.0.0.1'\nunix_socket_directories = ''\nlogging_collector = off\n");
                std::fs::write(&conf, text)?;
            }
            let mut sp = spec("postgres", "postgres", pg);
            // postgresql.conf / pg_hba.conf in the data folder are yours to edit
            sp.args = vec!["-D".into(), s(&data), "-p".into(), c.postgres_port.to_string()];
            sp.port = Some(c.postgres_port);
            sp.stop_cmd = Some((bin.join(exe("pg_ctl")), vec!["stop".into(), "-D".into(), s(&data), "-m".into(), "fast".into()]));
            Ok(vec![sp])
        }
        "redis" => {
            let r = core.require_exe("redis", "redis-server")?;
            let data = p.data_of("redis");
            std::fs::create_dir_all(&data)?;
            let conf = p.etc_of("redis").join("redis.conf");
            crate::vhost::user_file(&conf, REDIS_CONF)?;
            let mut sp = spec("redis", "redis", r.clone());
            sp.args = vec![s(&conf), "--port".into(), c.redis_port.to_string(), "--dir".into(), fwd(&data)];
            sp.cwd = r.parent().map(Path::to_path_buf);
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
                let (shell, args) = shell_cmd(&app.cmd);
                let mut sp = spec(&format!("app-{}", crate::vhost::slug(&site.name)), "apps", shell);
                sp.args = args;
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
                let (shell, args) = shell_cmd(&pr.cmd);
                let mut sp = spec(&format!("proc-{}", crate::vhost::slug(&pr.name)), "procs", shell);
                sp.args = args;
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
skip-name-resolve
explicit_defaults_for_timestamp=1
";

const REDIS_CONF: &str = "# Your Redis settings. Rustagon creates this file once and never overwrites it.
# port and dir are set by Rustagon on the command line.
bind 127.0.0.1
save 900 1
maxmemory 256mb
";

fn init_mysql(core: &Core, kind: &str, base: &Path, server: &Path, data: &Path, ini: &Path, path_args: &[String]) -> Result<()> {
    let c = core.cfg();
    crate::info!("Initializing {kind} data in {} ...", data.display());
    if kind == "mariadb" {
        let installer = ["mariadb-install-db", "mysql_install_db"]
            .iter()
            .find_map(|n| crate::paths::find_file(base, &exe(n), 2))
            .context("mariadb-install-db.exe not found")?;
        let mut cmd = Command::new(installer);
        cmd.arg(format!("--datadir={}", s(data))).arg(format!("--port={}", c.mysql_port));
        if !c.mysql_root_password.is_empty() {
            cmd.arg(format!("--password={}", c.mysql_root_password));
        }
        run_ok(&mut cmd)?;
    } else {
        std::fs::create_dir_all(data)?;
        // MySQL requires an empty datadir
        run_ok(
            Command::new(server)
                .arg(format!("--defaults-file={}", s(ini)))
                .args(path_args)
                .args(["--initialize-insecure", "--console"]),
        )?;
        if !c.mysql_root_password.is_empty() {
            crate::warn!("MySQL was initialized with an empty root password; change it with ALTER USER if needed.");
        }
    }
    Ok(())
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

pub fn start_group(core: &Core, group: &str) -> Result<()> {
    if !group_enabled(core, group) {
        return Ok(());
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
pub fn mysql_exec(core: &Core, sql: &str) -> Result<()> {
    let c = core.cfg();
    let kind = c.database.kind().context("MySQL/MariaDB is not selected")?;
    let client = ["mariadb", "mysql"]
        .iter()
        .find_map(|n| core.find_exe(kind, n))
        .context("mysql client not found")?;
    let mut cmd = Command::new(client);
    cmd.args(["-uroot", "--protocol=tcp", &format!("--port={}", c.mysql_port), "-e", sql]);
    if !c.mysql_root_password.is_empty() {
        cmd.arg(format!("-p{}", c.mysql_root_password));
    }
    run_ok(&mut cmd)
}
