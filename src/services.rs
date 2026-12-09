//! Định nghĩa các dịch vụ (Web, PHP, Database, PostgreSQL, Redis, Mailpit) và
//! cách khởi động/dừng chúng.

use crate::config::{Database, WebServer};
use crate::core::Core;
use crate::paths::{exe, fwd};
use crate::supervisor::ServiceSpec;
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Command;

pub const GROUPS: &[&str] = &["web", "database", "postgres", "redis", "mailpit"];

pub fn group_label(core: &Core, g: &str) -> String {
    let c = core.cfg();
    match g {
        "web" => c.web_server.label().to_string(),
        "database" => c.database.label().to_string(),
        "postgres" => "PostgreSQL".into(),
        "redis" => "Redis".into(),
        "mailpit" => "Mailpit".into(),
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
        _ => String::new(),
    }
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

/// Chuẩn bị (sinh config, khởi tạo dữ liệu) và trả về danh sách tiến trình của nhóm.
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
                    // 0 = không tự thoát sau N request; supervisor vẫn tự chạy lại nếu crash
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
                    let conf = p.etc_of("nginx").join("nginx.conf");
                    // nginx trên Windows cần thư mục logs/ và temp/ dưới prefix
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
                    let conf = p.etc_of("apache").join("httpd.conf");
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
                    let conf = p.etc_of("frankenphp").join("Caddyfile");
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
                    .with_context(|| format!("Không thấy mysqld trong {}", base.display()))?;
                let data = p.data_of(kind);
                let ini = p.etc_of(kind).join("my.ini");
                std::fs::create_dir_all(p.etc_of(kind))?;
                std::fs::write(&ini, my_ini(&base, &data, c.mysql_port, &p.logs(), &p.tmp()))?;
                if !data.join("mysql").is_dir() {
                    init_mysql(core, kind, &base, &server, &data, &ini)?;
                }
                let mut sp = spec("database", "database", server);
                sp.args = vec![format!("--defaults-file={}", s(&ini)), "--console".into()];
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
            let data = p.data_of("postgresql");
            if !data.join("PG_VERSION").exists() {
                std::fs::create_dir_all(&data)?;
                crate::info!("Khởi tạo PostgreSQL (user postgres, không mật khẩu)…");
                run_ok(Command::new(bin.join(exe("initdb"))).args(["-D", &s(&data), "-U", "postgres", "-A", "trust", "-E", "UTF8", "--locale=C"]))?;
            }
            let mut sp = spec("postgres", "postgres", pg);
            sp.args = vec!["-D".into(), s(&data), "-p".into(), c.postgres_port.to_string(), "-c".into(), "listen_addresses=127.0.0.1".into()];
            sp.port = Some(c.postgres_port);
            sp.stop_cmd = Some((bin.join(exe("pg_ctl")), vec!["stop".into(), "-D".into(), s(&data), "-m".into(), "fast".into()]));
            Ok(vec![sp])
        }
        "redis" => {
            let r = core.require_exe("redis", "redis-server")?;
            let data = p.data_of("redis");
            std::fs::create_dir_all(&data)?;
            let conf = p.etc_of("redis").join("redis.conf");
            std::fs::create_dir_all(p.etc_of("redis"))?;
            std::fs::write(&conf, format!("bind 127.0.0.1\nport {}\ndir \"{}\"\nsave 900 1\nmaxmemory 256mb\n", c.redis_port, fwd(&data)))?;
            let mut sp = spec("redis", "redis", r.clone());
            sp.args = vec![s(&conf)];
            sp.cwd = r.parent().map(Path::to_path_buf);
            sp.port = Some(c.redis_port);
            Ok(vec![sp])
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
        _ => bail!("Nhóm dịch vụ không hợp lệ: {group}"),
    }
}

fn my_ini(base: &Path, data: &Path, port: u16, logs: &Path, tmp: &Path) -> String {
    format!(
        "# Sinh tự động bởi Rustagon\n[client]\nport={port}\ndefault-character-set=utf8mb4\n\n[mysqld]\nbasedir=\"{b}\"\ndatadir=\"{d}\"\nport={port}\nbind-address=127.0.0.1\ntmpdir=\"{t}\"\nlog-error=\"{l}/mysql-error.log\"\ncharacter-set-server=utf8mb4\ncollation-server=utf8mb4_unicode_ci\ninnodb_buffer_pool_size=256M\ninnodb_log_file_size=64M\nmax_allowed_packet=256M\nmax_connections=200\nskip-name-resolve\nexplicit_defaults_for_timestamp=1\n",
        b = fwd(base),
        d = fwd(data),
        t = fwd(tmp),
        l = fwd(logs)
    )
}

fn init_mysql(core: &Core, kind: &str, base: &Path, server: &Path, data: &Path, ini: &Path) -> Result<()> {
    let c = core.cfg();
    crate::info!("Khởi tạo dữ liệu {kind} tại {} …", data.display());
    if kind == "mariadb" {
        let installer = ["mariadb-install-db", "mysql_install_db"]
            .iter()
            .find_map(|n| crate::paths::find_file(base, &exe(n), 2))
            .context("Không thấy mariadb-install-db.exe")?;
        let mut cmd = Command::new(installer);
        cmd.arg(format!("--datadir={}", s(data))).arg(format!("--port={}", c.mysql_port));
        if !c.mysql_root_password.is_empty() {
            cmd.arg(format!("--password={}", c.mysql_root_password));
        }
        run_ok(&mut cmd)?;
    } else {
        std::fs::create_dir_all(data)?;
        // MySQL yêu cầu datadir rỗng
        run_ok(Command::new(server).args([&format!("--defaults-file={}", s(ini)), "--initialize-insecure", "--console"]))?;
        if !c.mysql_root_password.is_empty() {
            crate::warn!("MySQL khởi tạo root không mật khẩu; hãy đổi bằng ALTER USER nếu cần.");
        }
    }
    Ok(())
}

fn run_ok(cmd: &mut Command) -> Result<()> {
    crate::platform::hide_window(cmd);
    let out = cmd.output().with_context(|| format!("Không chạy được {:?}", cmd.get_program()))?;
    if !out.status.success() {
        bail!(
            "{:?} lỗi:\n{}{}",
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
    run_ok(&mut c).context("Cấu hình web server không hợp lệ")
}

// ───────────── API cấp cao ─────────────

pub fn start_group(core: &Core, group: &str) -> Result<()> {
    if !group_enabled(core, group) {
        return Ok(());
    }
    let specs = prepare(core, group)?;
    for sp in specs {
        if let Err(e) = core.sup.start(sp) {
            core.sup.stop_group(group);
            return Err(e);
        }
    }
    crate::info!("✔ {} đã chạy", group_label(core, group));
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

/// Sinh lại cấu hình và khởi động lại web server nếu đang chạy (nút "Reload").
pub fn reload(core: &Core) -> Result<()> {
    if core.sup.group_running("web") {
        restart_group(core, "web")
    } else {
        crate::vhost::sync(core, true).map(|_| ())
    }
}

/// Chạy lệnh SQL bằng client mysql (dùng cho Quick App tạo database).
pub fn mysql_exec(core: &Core, sql: &str) -> Result<()> {
    let c = core.cfg();
    let kind = c.database.kind().context("Chưa chọn MySQL/MariaDB")?;
    let client = ["mariadb", "mysql"]
        .iter()
        .find_map(|n| core.find_exe(kind, n))
        .context("Không thấy mysql client")?;
    let mut cmd = Command::new(client);
    cmd.args(["-uroot", "--protocol=tcp", &format!("--port={}", c.mysql_port), "-e", sql]);
    if !c.mysql_root_password.is_empty() {
        cmd.arg(format!("-p{}", c.mysql_root_password));
    }
    run_ok(&mut cmd)
}
