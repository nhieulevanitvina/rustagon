//! rgn - Rustagon command line interface.

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use rustagon::{Core, paths::Paths, quickapp, services};

#[derive(Parser)]
#[command(name = "rgn", version, about = "Rustagon CLI - local PHP development environment")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run services in the foreground (Ctrl+C to stop). No group = all.
    Up {
        groups: Vec<String>,
        /// Stop everything (gracefully) after this many seconds - for scripts/CI
        #[arg(long = "for")]
        for_secs: Option<u64>,
    },
    /// Status and active versions
    Status,
    /// Regenerate vhost/SSL/hosts config
    Sync,
    /// List catalog packages and installed versions
    List,
    /// Download & install: rgn install php-8.4 nginx-stable mariadb-11.4 composer
    Install { ids: Vec<String> },
    /// Add any version from a folder, zip or URL (like Laragon):
    /// rgn add php D:\Downloads\php-8.3.37-Win32-vs16-x64
    Add {
        kind: String,
        source: String,
        /// Folder name under bin\<kind>\ (default: the folder / zip name)
        #[arg(long)]
        name: Option<String>,
        /// Remember the URL in catalog.toml
        #[arg(long)]
        save: bool,
    },
    /// Stop auto-generating a site's vhost and copy it to etc/<server>/sites/ for you to edit
    Eject { site: String },
    /// Show config files / logs of a service: web, database, postgres, redis, mailpit, apps, procs
    Config { group: String },
    /// Select a version: rgn use php php-8.3.20
    Use { kind: String, version: String },
    /// Create a project: rgn new laravel blog | filament | wordpress | symfony | go | python | blank
    New {
        template: String,
        name: String,
        /// auto | mariadb | postgres | none
        #[arg(long, default_value = "auto")]
        db: String,
    },
    /// Create a database: rgn db mariadb shop | rgn db postgres shop
    Db { engine: String, name: String },
    /// Uninstall a version: rgn remove php php-8.3.29
    Remove { kind: String, version: String },
    /// Service autostart (Start All): rgn auto mariadb on
    Auto { group: String, state: String },
    /// Choose the web server: rgn web nginx | frankenphp
    Web { server: String },
    /// Enable/disable a PHP extension: rgn ext on redis
    Ext { action: String, name: String },
    /// Trust the Rustagon Root CA in Windows (no HTTPS warnings)
    TrustCa,
    /// Add bin\shims to the user PATH
    PathAdd,
    /// Open a database GUI: rgn open heidisql | dbeaver | pgadmin
    Open { tool: String },
    /// Let your Windows user edit the hosts file (one UAC prompt, then never again)
    HostsGrant,
    /// (internal) write the hosts file - invoked elevated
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
        Cmd::Up { groups, for_secs } => {
            // no groups = like Start All: every installed service with Auto ticked
            let groups: Vec<String> = if groups.is_empty() {
                services::GROUPS.iter().filter(|g| services::group_enabled(&core, g)).map(|s| s.to_string()).collect()
            } else {
                groups
            };
            if groups.is_empty() {
                bail!("Nothing to start - install services first (rgn list / rgn install ...)");
            }
            for g in &groups {
                if let Err(e) = services::start_group(&core, g) {
                    eprintln!("ERROR {g}: {e:#}");
                    rustagon::error!("{g}: {e:#}"); // also in logs/rustagon.log
                }
            }
            let (tx, rx) = std::sync::mpsc::channel();
            ctrlc::set_handler(move || {
                let _ = tx.send(());
            })?;
            println!("Running. Press Ctrl+C to stop everything...");
            let t0 = std::time::Instant::now();
            loop {
                if rx.recv_timeout(std::time::Duration::from_secs(1)).is_ok() {
                    break;
                }
                if for_secs.map(|s| t0.elapsed().as_secs() >= s).unwrap_or(false) {
                    println!("--for {} s elapsed, stopping", for_secs.unwrap());
                    break;
                }
                core.sup.tick();
            }
            services::stop_all(&core);
        }
        Cmd::Status => {
            let c = core.cfg();
            println!("Root folder : {}", core.paths.root.display());
            println!("Web server  : {}", c.web_server.label());
            println!("Services (installed; [x] = Auto / Start All):");
            for g in services::GROUPS {
                if !services::group_available(&core, g) {
                    continue;
                }
                let ver = services::group_kind(&core, g)
                    .and_then(|k| core.current_dir(k))
                    .and_then(|d| d.file_name().map(|n| n.to_string_lossy().to_string()))
                    .unwrap_or_default();
                println!(
                    "  [{}] {:<16} {:<22} port {}",
                    if services::group_autostart(&core, g) { "x" } else { " " },
                    services::group_label(&core, g),
                    ver,
                    services::group_ports(&core, g)
                );
            }
            for kind in ["php", "composer", "nodejs", "go"] {
                if let Some(d) = core.current_dir(kind) {
                    println!("  {kind:<20} {}", d.file_name().unwrap().to_string_lossy());
                }
            }
            let sites = rustagon::vhost::site_list(&core);
            println!("Sites ({}):", sites.len());
            for s in sites {
                match &s.app {
                    Some(a) => println!("  {}  ->  {} app on 127.0.0.1:{} ({})", s.domain, a.kind, a.port, a.cmd),
                    None => println!("  {}  ->  {}", s.domain, s.root.display()),
                }
            }
        }
        Cmd::Sync => {
            let s = rustagon::vhost::sync(&core, true)?;
            println!("OK: {} site(s)", s.len());
        }
        Cmd::List => {
            core.refresh_online_catalog_blocking();
            let cat = core.catalog.read().unwrap().clone();
            for p in &cat.packages {
                let inst = core.installed(&p.kind);
                println!("{:<16} {:<48} {}", p.id, p.label, if inst.is_empty() { String::new() } else { format!("[{}]", inst.join(", ")) });
            }
        }
        Cmd::Install { ids } => {
            core.refresh_online_catalog_blocking();
            if ids.is_empty() {
                bail!("Example: rgn install php-8.4 nginx-stable mariadb-11.4 composer cacert adminer mailpit");
            }
            use std::io::IsTerminal;
            // In a terminal: one updating line. Otherwise (e.g. the installer log): a line every ~10%.
            let tty = std::io::stderr().is_terminal();
            let mut failed = vec![];
            for id in ids {
                println!("==> Installing {id}");
                let last = std::sync::Mutex::new(0u64);
                let r = core.install(&id, &|done, total| {
                    let mut l = last.lock().unwrap();
                    let step = match (tty, total) {
                        (true, _) => 1_000_000,
                        (false, Some(t)) => (t / 10).max(1_000_000),
                        (false, None) => 10_000_000,
                    };
                    if done - *l >= step || Some(done) == total {
                        *l = done;
                        let msg = match total {
                            Some(t) => format!("  {:.1} / {:.1} MB", done as f64 / 1e6, t as f64 / 1e6),
                            None => format!("  {:.1} MB", done as f64 / 1e6),
                        };
                        if tty { eprint!("\r{msg}   ") } else { println!("{msg}") }
                    }
                });
                if tty {
                    eprintln!();
                }
                if let Err(e) = r {
                    println!("ERROR {id}: {e:#}");
                    failed.push(id);
                }
            }
            if !failed.is_empty() {
                bail!("Failed: {} - retry from the Packages tab or `rgn install`", failed.join(", "));
            }
        }
        Cmd::Use { kind, version } => core.use_version(&kind, &version)?,
        Cmd::Add { kind, source, name, save } => {
            let d = core.quick_add(&kind, &source, name.as_deref(), save, &|_, _| {})?;
            println!("OK: {}", d.display());
        }
        Cmd::Eject { site } => {
            let p = rustagon::vhost::eject_site(&core, &site)?;
            println!("OK: edit {} then run `rgn sync` / Reload", p.display());
        }
        Cmd::Config { group } => {
            for (label, path) in services::config_files(&core, &group) {
                println!("{:<50} {}{}", label, path.display(), if path.exists() { "" } else { "  (not created yet)" });
            }
        }
        Cmd::Remove { kind, version } => core.remove_version(&kind, &version)?,
        Cmd::Db { engine, name } => {
            let e = quickapp::DbEngine::parse(&engine).and_then(|e| e.group()).ok_or_else(|| anyhow::anyhow!("engine: mariadb | postgres"))?;
            services::wait_ready(&core, e, 5).map_err(|_| anyhow::anyhow!("{e} is not running - start it first (rgn up {e})"))?;
            if e == "postgres" {
                services::pg_exec(&core, &format!("CREATE DATABASE \"{name}\";"))?;
            } else {
                services::mysql_exec(&core, e, &format!("CREATE DATABASE IF NOT EXISTS `{name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;"))?;
            }
            println!("OK: database {name} created in {e}");
        }
        Cmd::Auto { group, state } => {
            services::set_group_autostart(&core, &group, matches!(state.as_str(), "on" | "1" | "true" | "yes"))?
        }
        Cmd::Web { server } => {
            let w = match server.to_lowercase().as_str() {
                "nginx" => rustagon::config::WebServer::Nginx,
                "frankenphp" | "caddy" => rustagon::config::WebServer::FrankenPHP,
                _ => bail!("nginx | frankenphp"),
            };
            core.update_cfg(|c| c.web_server = w)?;
        }
        Cmd::New { template, name, db } => {
            let engine = quickapp::DbEngine::parse(&db).ok_or_else(|| anyhow::anyhow!("--db auto | mariadb | postgres | none"))?;
            let tpl = quickapp::Template::parse(&template).ok_or_else(|| anyhow::anyhow!("Template: laravel | filament | wordpress | symfony | go | python | blank"))?;
            let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let d2 = done.clone();
            let c2 = core.clone();
            core.spawn_task(format!("Create {name}"), move |t| {
                let r = quickapp::create(&c2, t, tpl, &name, engine);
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
            let dir = core.home_of("php").ok_or_else(|| anyhow::anyhow!("PHP is not installed"))?;
            rustagon::phpini::set_extension(&dir, &name, matches!(action.as_str(), "on" | "enable" | "1"))?;
            println!("OK {name}: {action} (restart the web server to apply)");
        }
        Cmd::TrustCa => {
            rustagon::ssl::ensure_ca(&core.paths.ssl())?;
            rustagon::platform::trust_ca(&rustagon::ssl::files(&core.paths.ssl()).ca_cert)?;
            println!("OK: Root CA trusted");
        }
        Cmd::Open { tool } => {
            core.open_tool(&tool.to_lowercase())?;
            println!("OK: started {tool}");
        }
        Cmd::HostsGrant => {
            rustagon::platform::grant_hosts_write()?;
            println!("OK: the hosts file is writable for this user - no more UAC prompts");
        }
        Cmd::PathAdd => {
            core.write_shims()?;
            rustagon::platform::add_to_user_path(&core.paths.shims())?;
            println!("OK: added {} to PATH (open a new terminal)", core.paths.shims().display());
        }
        Cmd::HostsApply { .. } => unreachable!(),
    }
    Ok(())
}
