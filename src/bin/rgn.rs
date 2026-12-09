//! rgn — giao diện dòng lệnh của Rustagon.

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use rustagon::{Core, paths::Paths, quickapp, services};

#[derive(Parser)]
#[command(name = "rgn", version, about = "Rustagon CLI — môi trường dev PHP cục bộ")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Chạy dịch vụ ở foreground (Ctrl+C để dừng). Không ghi nhóm = tất cả.
    Up { groups: Vec<String> },
    /// Trạng thái + phiên bản đang dùng
    Status,
    /// Sinh lại cấu hình vhost/SSL/hosts
    Sync,
    /// Danh sách gói trong catalog và bản đã cài
    List,
    /// Tải & cài gói: rgn install php-8.4 nginx-stable mariadb-11.4 composer
    Install { ids: Vec<String> },
    /// Chọn phiên bản: rgn use php php-8.3.20
    Use { kind: String, version: String },
    /// Tạo project: rgn new laravel blog | filament | wordpress | symfony | blank
    New { template: String, name: String },
    /// Bật/tắt extension PHP: rgn ext on redis
    Ext { action: String, name: String },
    /// Cài Root CA của Rustagon vào Windows (HTTPS không cảnh báo)
    TrustCa,
    /// Thêm bin\shims vào PATH của user
    PathAdd,
    /// (nội bộ) ghi file hosts — được gọi với quyền Administrator
    #[command(hide = true)]
    HostsApply { file: String },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Cmd::HostsApply { file } = &cli.cmd {
        let text = std::fs::read_to_string(file)?;
        std::fs::write(rustagon::platform::hosts_file(), text)?;
        return Ok(());
    }
    let core = Core::open(Paths::detect(), true)?;
    match cli.cmd {
        Cmd::Up { groups } => {
            let groups: Vec<String> = if groups.is_empty() {
                services::GROUPS.iter().map(|s| s.to_string()).collect()
            } else {
                groups
            };
            for g in &groups {
                if let Err(e) = services::start_group(&core, g) {
                    eprintln!("✖ {g}: {e:#}");
                }
            }
            let (tx, rx) = std::sync::mpsc::channel();
            ctrlc::set_handler(move || {
                let _ = tx.send(());
            })?;
            println!("Đang chạy. Nhấn Ctrl+C để dừng tất cả…");
            loop {
                if rx.recv_timeout(std::time::Duration::from_secs(1)).is_ok() {
                    break;
                }
                core.sup.tick();
            }
            services::stop_all(&core);
        }
        Cmd::Status => {
            let c = core.cfg();
            println!("Thư mục gốc : {}", core.paths.root.display());
            println!("Web server  : {}", c.web_server.label());
            println!("Database    : {}", c.database.label());
            for kind in ["php", c.web_server.kind(), c.database.kind().unwrap_or("-"), "composer", "nodejs"] {
                let cur = core.current_dir(kind).and_then(|d| d.file_name().map(|n| n.to_string_lossy().to_string()));
                println!("  {kind:<11}: {}", cur.unwrap_or_else(|| "(chưa cài)".into()));
            }
            let sites = rustagon::vhost::detect_sites(&core.www(), &c.tld);
            println!("Sites ({}):", sites.len());
            for s in sites {
                println!("  {}  →  {}", s.domain, s.root.display());
            }
        }
        Cmd::Sync => {
            let s = rustagon::vhost::sync(&core, true)?;
            println!("✔ {} site", s.len());
        }
        Cmd::List => {
            let cat = core.catalog.read().unwrap().clone();
            for p in &cat.packages {
                let inst = core.installed(&p.kind);
                println!("{:<16} {:<48} {}", p.id, p.label, if inst.is_empty() { String::new() } else { format!("[{}]", inst.join(", ")) });
            }
        }
        Cmd::Install { ids } => {
            if ids.is_empty() {
                bail!("Ví dụ: rgn install php-8.4 nginx-stable mariadb-11.4 composer cacert adminer mailpit");
            }
            for id in ids {
                let last = std::sync::Mutex::new(0u64);
                core.install(&id, &|done, total| {
                    let mut l = last.lock().unwrap();
                    if done - *l > 2_000_000 || Some(done) == total {
                        *l = done;
                        match total {
                            Some(t) => eprint!("\r  {:.1}/{:.1} MB", done as f64 / 1e6, t as f64 / 1e6),
                            None => eprint!("\r  {:.1} MB", done as f64 / 1e6),
                        }
                    }
                })?;
                eprintln!();
            }
        }
        Cmd::Use { kind, version } => core.use_version(&kind, &version)?,
        Cmd::New { template, name } => {
            let tpl = quickapp::Template::parse(&template).ok_or_else(|| anyhow::anyhow!("Template: laravel | filament | wordpress | symfony | blank"))?;
            let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let d2 = done.clone();
            let c2 = core.clone();
            core.spawn_task(format!("Tạo {name}"), move |t| {
                let r = quickapp::create(&c2, t, tpl, &name);
                d2.store(true, std::sync::atomic::Ordering::SeqCst);
                r
            });
            while !done.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            services::stop_all(&core);
            if let Some(e) = core.tasks.lock().unwrap().iter().find_map(|t| t.error.clone()) {
                bail!(e);
            }
        }
        Cmd::Ext { action, name } => {
            let dir = core.require_dir("php")?;
            rustagon::phpini::set_extension(&dir, &name, matches!(action.as_str(), "on" | "enable" | "1"))?;
            println!("✔ {name}: {action} (khởi động lại web server để áp dụng)");
        }
        Cmd::TrustCa => {
            rustagon::ssl::ensure_ca(&core.paths.ssl())?;
            rustagon::platform::trust_ca(&rustagon::ssl::files(&core.paths.ssl()).ca_cert)?;
            println!("✔ Đã cài Root CA");
        }
        Cmd::PathAdd => {
            core.write_shims()?;
            rustagon::platform::add_to_user_path(&core.paths.shims())?;
            println!("✔ Đã thêm {} vào PATH (mở terminal mới)", core.paths.shims().display());
        }
        Cmd::HostsApply { .. } => unreachable!(),
    }
    Ok(())
}
