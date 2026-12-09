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
    Up { groups: Vec<String> },
    /// Status and active versions
    Status,
    /// Regenerate vhost/SSL/hosts config
    Sync,
    /// List catalog packages and installed versions
    List,
    /// Download & install: rgn install php-8.4 nginx-stable mariadb-11.4 composer
    Install { ids: Vec<String> },
    /// Quick add any version from a URL, local zip or folder:
    /// rgn add postgresql 19.0 https://get.enterprisedb.com/postgresql/postgresql-19.0-3-windows-x64-binaries.zip --save
    Add {
        kind: String,
        version: String,
        source: String,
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
    /// Create a project: rgn new laravel blog | filament | wordpress | symfony | go | blank
    New { template: String, name: String },
    /// Enable/disable a PHP extension: rgn ext on redis
    Ext { action: String, name: String },
    /// Trust the Rustagon Root CA in Windows (no HTTPS warnings)
    TrustCa,
    /// Add bin\shims to the user PATH
    PathAdd,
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
        Cmd::Up { groups } => {
            let groups: Vec<String> = if groups.is_empty() {
                services::GROUPS.iter().map(|s| s.to_string()).collect()
            } else {
                groups
            };
            for g in &groups {
                if let Err(e) = services::start_group(&core, g) {
                    eprintln!("ERROR {g}: {e:#}");
                }
            }
            let (tx, rx) = std::sync::mpsc::channel();
            ctrlc::set_handler(move || {
                let _ = tx.send(());
            })?;
            println!("Running. Press Ctrl+C to stop everything...");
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
            println!("Root folder : {}", core.paths.root.display());
            println!("Web server  : {}", c.web_server.label());
            println!("Database    : {}", c.database.label());
            for kind in ["php", c.web_server.kind(), c.database.kind().unwrap_or("-"), "composer", "nodejs", "go"] {
                let cur = core.current_dir(kind).and_then(|d| d.file_name().map(|n| n.to_string_lossy().to_string()));
                println!("  {kind:<11}: {}", cur.unwrap_or_else(|| "(not installed)".into()));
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
            let cat = core.catalog.read().unwrap().clone();
            for p in &cat.packages {
                let inst = core.installed(&p.kind);
                println!("{:<16} {:<48} {}", p.id, p.label, if inst.is_empty() { String::new() } else { format!("[{}]", inst.join(", ")) });
            }
        }
        Cmd::Install { ids } => {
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
        Cmd::Add { kind, version, source, save } => {
            core.quick_add(&kind, &version, &source, save, &|_, _| {})?;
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
        Cmd::New { template, name } => {
            let tpl = quickapp::Template::parse(&template).ok_or_else(|| anyhow::anyhow!("Template: laravel | filament | wordpress | symfony | go | blank"))?;
            let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let d2 = done.clone();
            let c2 = core.clone();
            core.spawn_task(format!("Create {name}"), move |t| {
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
            println!("OK {name}: {action} (restart the web server to apply)");
        }
        Cmd::TrustCa => {
            rustagon::ssl::ensure_ca(&core.paths.ssl())?;
            rustagon::platform::trust_ca(&rustagon::ssl::files(&core.paths.ssl()).ca_cert)?;
            println!("OK: Root CA trusted");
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
