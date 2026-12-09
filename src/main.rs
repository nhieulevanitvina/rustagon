// Hide the console window for the GUI on Windows (release builds)
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use eframe::egui::{self, Color32, RichText};
use rustagon::catalog;
use rustagon::config::{Config, Database, WebServer};
use rustagon::quickapp::Template;
use rustagon::{Core, paths::Paths, phpini, platform, services, vhost};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

const SITE_FILE_TEMPLATE: &str = r#"# Per-site settings for Rustagon (all keys optional)
# cmd     = "go run ."             # run an app server; it gets PORT in its environment
# port    = 8200                   # fixed port for cmd (otherwise automatic)
# root    = "public"               # document root for PHP/static sites
# auto    = false                  # don't generate a vhost: write your own in etc/<server>/sites/
# domains = ["shop.local"]         # extra domains: hosts file + SSL (+ aliases when auto)
"#;

const ORANGE: Color32 = Color32::from_rgb(194, 65, 12);

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Dashboard,
    Sites,
    Packages,
    Php,
    Settings,
    Logs,
}

enum TrayCmd {
    Show,
    StartAll,
    StopAll,
    Web,
    Terminal,
    Root,
    Quit,
}

struct App {
    core: Core,
    tab: Tab,
    tray_rx: Receiver<TrayCmd>,
    tray_tx: Sender<TrayCmd>,
    _tray: Option<tray_icon::TrayIcon>,
    quick_tpl: Template,
    quick_name: String,
    draft: Config,
    autostart: bool,
    ext_cache: Option<(PathBuf, Vec<(String, bool)>)>,
    sites: Vec<vhost::Site>,
    status: BTreeMap<String, bool>,
    last_refresh: Instant,
    last_tick: Instant,
    error: Option<String>,
    quitting: bool,
    web_needs_restart: bool,
    qa_kind: String,
    qa_version: String,
    qa_src: String,
    qa_save: bool,
    extra_domains_text: String,
}

// ----------------------------- icon -----------------------------

/// Procedural icon: orange rounded square with a white "R".
fn icon_rgba(size: u32) -> Vec<u8> {
    const R: [&str; 7] = ["1110", "1001", "1001", "1110", "1010", "1001", "1001"];
    let mut v = vec![0u8; (size * size * 4) as usize];
    let rad = size as f32 * 0.2;
    let scale = size as f32 / 10.0;
    for y in 0..size {
        for x in 0..size {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let cx = fx.clamp(rad, size as f32 - rad);
            let cy = fy.clamp(rad, size as f32 - rad);
            let inside = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt() <= rad;
            if !inside {
                continue;
            }
            let gx = ((fx - 3.0 * scale) / scale).floor();
            let gy = ((fy - 1.5 * scale) / scale).floor();
            let white = gx >= 0.0
                && gy >= 0.0
                && (gx as usize) < 4
                && (gy as usize) < 7
                && R[gy as usize].as_bytes()[gx as usize] == b'1';
            let i = ((y * size + x) * 4) as usize;
            let c = if white { [255, 255, 255, 255] } else { [194, 65, 12, 255] };
            v[i..i + 4].copy_from_slice(&c);
        }
    }
    v
}

fn build_tray(tx: Sender<TrayCmd>, ctx: egui::Context) -> Option<tray_icon::TrayIcon> {
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, TrayIconBuilder, TrayIconEvent};
    let menu = Menu::new();
    let items = [
        ("show", "Open Rustagon"),
        ("start", "Start All"),
        ("stop", "Stop All"),
        ("web", "Open http://localhost"),
        ("term", "Terminal"),
        ("root", "www folder"),
        ("quit", "Exit"),
    ];
    let mut ids = vec![];
    for (i, (key, text)) in items.iter().enumerate() {
        if i == 3 || i == 6 {
            let _ = menu.append(&PredefinedMenuItem::separator());
        }
        let it = MenuItem::new(*text, true, None);
        ids.push((it.id().clone(), *key));
        let _ = menu.append(&it);
    }
    let icon = tray_icon::Icon::from_rgba(icon_rgba(32), 32, 32).ok()?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Rustagon")
        .with_icon(icon)
        .build()
        .ok()?;
    let (tx1, ctx1) = (tx.clone(), ctx.clone());
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
        let cmd = ids.iter().find(|(id, _)| *id == e.id).map(|(_, k)| *k);
        let c = match cmd {
            Some("show") => TrayCmd::Show,
            Some("start") => TrayCmd::StartAll,
            Some("stop") => TrayCmd::StopAll,
            Some("web") => TrayCmd::Web,
            Some("term") => TrayCmd::Terminal,
            Some("root") => TrayCmd::Root,
            Some("quit") => TrayCmd::Quit,
            _ => return,
        };
        let _ = tx1.send(c);
        ctx1.request_repaint();
    })));
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if let TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } = e {
            let _ = tx.send(TrayCmd::Show);
            ctx.request_repaint();
        }
    }));
    Some(tray)
}

fn setup_fonts(ctx: &egui::Context) {
    // Use Segoe UI (Windows system font) when available
    let candidates = [r"C:\Windows\Fonts\segoeui.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert("ui".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                f.insert(0, "ui".into());
            }
            ctx.set_fonts(fonts);
            break;
        }
    }
}

// ----------------------------- App -----------------------------

impl App {
    fn new(cc: &eframe::CreationContext<'_>, core: Core) -> Self {
        setup_fonts(&cc.egui_ctx);
        cc.egui_ctx.set_visuals(egui::Visuals::light());
        let (tx, rx) = channel();
        let tray = if cfg!(windows) { build_tray(tx.clone(), cc.egui_ctx.clone()) } else { None };
        let draft = core.cfg();
        let mut app = Self {
            tab: Tab::Dashboard,
            tray_rx: rx,
            tray_tx: tx,
            _tray: tray,
            quick_tpl: Template::Laravel,
            quick_name: String::new(),
            draft,
            autostart: platform::autostart_enabled(),
            ext_cache: None,
            sites: vec![],
            status: BTreeMap::new(),
            last_refresh: Instant::now() - Duration::from_secs(10),
            last_tick: Instant::now(),
            error: None,
            quitting: false,
            web_needs_restart: false,
            qa_kind: String::new(),
            qa_version: String::new(),
            qa_src: String::new(),
            qa_save: true,
            extra_domains_text: String::new(),
            core,
        };
        let _ = app.core.write_shims();
        if app.core.cfg().start_all_on_launch {
            app.start_all();
        }
        app.refresh();
        app
    }

    fn refresh(&mut self) {
        self.sites = vhost::site_list(&self.core);
        for g in services::GROUPS {
            self.status.insert(g.to_string(), self.core.sup.group_running(g));
        }
        self.last_refresh = Instant::now();
    }

    fn start_all(&self) {
        let c = self.core.clone();
        self.core.spawn_task("Start All", move |_| services::start_all(&c));
    }
    fn stop_all(&self) {
        let c = self.core.clone();
        self.core.spawn_task("Stop All", move |_| {
            services::stop_all(&c);
            Ok(())
        });
    }
    fn group_action(&self, g: &str, action: &'static str) {
        let c = self.core.clone();
        let g = g.to_string();
        let label = services::group_label(&self.core, &g);
        self.core.spawn_task(format!("{action} {label}"), move |_| match action {
            "Start" => services::start_group(&c, &g),
            "Stop" => {
                services::stop_group(&c, &g);
                Ok(())
            }
            _ => services::restart_group(&c, &g),
        });
    }
    fn reload(&mut self) {
        let c = self.core.clone();
        self.web_needs_restart = false;
        self.core.spawn_task("Reload", move |_| {
            c.reload_cfg()?; // pick up hand edits of rustagon.toml
            services::reload(&c)
        });
    }
    fn open_web(&self) {
        let c = self.core.cfg();
        let port = if c.http_port == 80 { String::new() } else { format!(":{}", c.http_port) };
        platform::open(&format!("http://localhost{port}"));
    }
    fn open_terminal(&mut self) {
        if let Err(e) = platform::open_terminal(&self.core.www(), &self.core.tool_paths(), &self.core.tool_env()) {
            self.error = Some(format!("Cannot open terminal: {e}"));
        }
    }
    fn open_database_tool(&self) {
        if let Some(h) = self.core.find_exe("heidisql", "heidisql") {
            let _ = std::process::Command::new(h).spawn();
        } else {
            let c = self.core.cfg();
            let port = if c.http_port == 80 { String::new() } else { format!(":{}", c.http_port) };
            platform::open(&format!("http://localhost{port}/adminer/"));
        }
    }

    fn handle_tray(&mut self, ctx: &egui::Context) {
        while let Ok(cmd) = self.tray_rx.try_recv() {
            match cmd {
                TrayCmd::Show => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                TrayCmd::StartAll => self.start_all(),
                TrayCmd::StopAll => self.stop_all(),
                TrayCmd::Web => self.open_web(),
                TrayCmd::Terminal => self.open_terminal(),
                TrayCmd::Root => platform::open(&self.core.www().display().to_string()),
                TrayCmd::Quit => {
                    self.quitting = true;
                    services::stop_all(&self.core);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    // ------------- tabs -------------

    fn ui_dashboard(&mut self, ui: &mut egui::Ui) {
        let cfg = self.core.cfg();
        egui::Grid::new("svc").num_columns(7).spacing([16.0, 10.0]).striped(true).show(ui, |ui| {
            ui.strong("");
            ui.strong("Service");
            ui.strong("Version");
            ui.strong("Port");
            ui.strong("");
            ui.strong("");
            ui.end_row();
            for g in services::GROUPS {
                if !services::group_enabled(&self.core, g) {
                    continue;
                }
                let running = *self.status.get(*g).unwrap_or(&false);
                ui.label(RichText::new("●").size(18.0).color(if running { Color32::from_rgb(22, 163, 74) } else { Color32::GRAY }));
                let mut label = services::group_label(&self.core, g);
                if *g == "web" && cfg.web_server.needs_php_cgi() {
                    label.push_str(" + PHP");
                }
                ui.label(RichText::new(label).strong());
                // Version picker
                if let Some(kind) = services::group_kind(&self.core, g) {
                    self.version_combo(ui, kind, &format!("ver-{g}"));
                } else {
                    ui.label("");
                }
                ui.label(services::group_ports(&self.core, g));
                if running {
                    if ui.button("■ Stop").clicked() {
                        self.group_action(g, "Stop");
                    }
                } else if ui.button("▶ Start").clicked() {
                    self.group_action(g, "Start");
                }
                if ui.button("⟳").on_hover_text("Restart").clicked() {
                    self.group_action(g, "Restart");
                }
                ui.menu_button("⚙", |ui| {
                    ui.label(RichText::new("Config & logs").strong());
                    for (label, path) in services::config_files(&self.core, g) {
                        let exists = path.exists();
                        if ui.add_enabled(exists, egui::Button::new(&label)).on_hover_text(path.display().to_string()).clicked() {
                            platform::open(&path.display().to_string());
                            ui.close();
                        }
                    }
                })
                .response
                .on_hover_text("Open config files / logs");
                ui.end_row();
            }
        });
        if cfg.web_server.needs_php_cgi() {
            ui.horizontal(|ui| {
                ui.label("PHP:");
                self.version_combo(ui, "php", "ver-php-dash");
            });
        }
        if self.web_needs_restart {
            ui.colored_label(ORANGE, "⚠ Changes pending - click Reload to apply.");
        }
        ui.add_space(14.0);
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            let any = self.status.values().any(|v| *v);
            let big = |t: &str| egui::Button::new(RichText::new(t).size(15.0)).min_size(egui::vec2(96.0, 34.0));
            if any {
                if ui.add(big("■ Stop All")).clicked() {
                    self.stop_all();
                }
            } else if ui.add(big("▶ Start All").fill(ORANGE.gamma_multiply(0.25))).clicked() {
                self.start_all();
            }
            if ui.add(big("🌐 Web")).clicked() {
                self.open_web();
            }
            if ui.add(big("🗄 Database")).clicked() {
                self.open_database_tool();
            }
            if ui.add(big("⌨ Terminal")).clicked() {
                self.open_terminal();
            }
            if ui.add(big("📁 Root")).clicked() {
                platform::open(&self.core.www().display().to_string());
            }
            if ui.add(big("⟳ Reload")).on_hover_text("Rescan www/, regenerate vhosts/SSL/hosts").clicked() {
                self.reload();
            }
            if cfg.mailpit && ui.add(big("✉ Mail")).clicked() {
                platform::open(&format!("http://localhost:{}", cfg.mailpit_ui_port));
            }
        });
        ui.add_space(8.0);
        ui.label(RichText::new(format!("Folder: {}", self.core.paths.root.display())).small().weak());
        let missing: Vec<&str> = ["php", cfg.web_server.kind(), "composer", "cacert"]
            .into_iter()
            .chain(cfg.database.kind())
            .chain(self.sites.iter().any(|s| s.app.as_ref().map(|a| a.kind == "go").unwrap_or(false)).then_some("go"))
            .filter(|k| !(*k == "php" && !cfg.web_server.needs_php_cgi()) && self.core.installed(k).is_empty())
            .collect();
        if !missing.is_empty() {
            ui.add_space(8.0);
            ui.group(|ui| {
                ui.colored_label(ORANGE, format!("Not installed: {}", missing.join(", ")));
                if ui.button("⬇ Download starter pack (latest versions)").clicked() {
                    self.install_starter(&missing);
                }
            });
        }
    }

    fn install_starter(&self, kinds: &[&str]) {
        let cat = self.core.catalog.read().unwrap().clone();
        let mut ids = vec![];
        for k in kinds {
            if let Some(p) = cat.packages.iter().find(|p| p.kind == *k) {
                ids.push(p.id.clone());
            }
        }
        for extra in ["adminer"] {
            if self.core.installed(extra).is_empty() {
                ids.push(extra.into());
            }
        }
        if self.core.cfg().mailpit && self.core.installed("mailpit").is_empty() {
            ids.push("mailpit".into());
        }
        for id in ids {
            self.install(&id);
        }
    }

    fn install(&self, id: &str) {
        let c = self.core.clone();
        let id = id.to_string();
        self.core.spawn_task(format!("Install {id}"), move |t| {
            t.status("Looking up the latest version...");
            let t2 = t.clone();
            c.install(&id, &move |done, total| {
                if let Some(total) = total {
                    t2.progress(done as f32 / total as f32);
                }
                t2.status(format!("{:.1} MB", done as f64 / 1e6));
            })?;
            t.status("Xong");
            Ok(())
        });
    }

    fn version_combo(&mut self, ui: &mut egui::Ui, kind: &str, id: &str) {
        let installed = self.core.installed(kind);
        let current = self
            .core
            .current_dir(kind)
            .and_then(|d| d.file_name().map(|n| n.to_string_lossy().to_string()))
            .unwrap_or_else(|| "(not installed)".into());
        let mut chosen = None;
        egui::ComboBox::from_id_salt(id).selected_text(&current).show_ui(ui, |ui| {
            for v in &installed {
                if ui.selectable_label(*v == current, v).clicked() {
                    chosen = Some(v.clone());
                }
            }
            if installed.is_empty() {
                ui.label("Download it in the Packages tab");
            }
        });
        if let Some(v) = chosen {
            if v != current {
                match self.core.use_version(kind, &v) {
                    Ok(_) => {
                        self.ext_cache = None;
                        self.web_needs_restart = true;
                    }
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
        }
    }

    fn ui_sites(&mut self, ui: &mut egui::Ui) {
        let cfg = self.core.cfg();
        ui.heading("Quick App");
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("tpl").selected_text(self.quick_tpl.label()).show_ui(ui, |ui| {
                for t in Template::ALL {
                    ui.selectable_value(&mut self.quick_tpl, t, t.label());
                }
            });
            ui.add(egui::TextEdit::singleline(&mut self.quick_name).hint_text("project-name").desired_width(180.0));
            ui.label(format!(".{}", cfg.tld));
            let ok = rustagon::quickapp::valid_name(&self.quick_name);
            if ui.add_enabled(ok, egui::Button::new("Create")).clicked() {
                let c = self.core.clone();
                let (tpl, name) = (self.quick_tpl, self.quick_name.clone());
                self.core.spawn_task(format!("Create {} ({})", name, tpl.label()), move |t| {
                    rustagon::quickapp::create(&c, t, tpl, &name)
                });
                self.quick_name.clear();
            }
        });
        ui.label(RichText::new("Creates the folder, database (if needed), virtual host and SSL.").small().weak());
        ui.add_space(10.0);
        ui.separator();
        ui.horizontal(|ui| {
            ui.heading(format!("Sites ({})", self.sites.len()));
            if ui.button("⟳ Rescan & Reload").clicked() {
                self.reload();
            }
        });
        let scheme = if cfg.ssl { "https" } else { "http" };
        let mut eject: Option<String> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("sites").num_columns(3).striped(true).spacing([12.0, 6.0]).show(ui, |ui| {
                for s in &self.sites {
                    if s.auto {
                        ui.hyperlink_to(&s.domain, format!("{scheme}://{}", s.domain));
                    } else {
                        let d = s.aliases.first().cloned().unwrap_or_else(|| s.name.clone());
                        ui.horizontal(|ui| {
                            ui.hyperlink_to(&d, format!("{scheme}://{d}"));
                            ui.label(RichText::new("manual").small().color(ORANGE))
                                .on_hover_text("Own vhost in etc/<server>/sites/ (auto = false in .rustagon.toml)");
                        });
                    }
                    match &s.app {
                        Some(a) => {
                            ui.label(RichText::new(format!("{} app -> 127.0.0.1:{}   ({})", a.kind, a.port, a.cmd)).small())
                        }
                        None => ui.label(RichText::new(s.root.display().to_string()).small()),
                    };
                    ui.horizontal(|ui| {
                        if ui.small_button("📁").on_hover_text("Open folder").clicked() {
                            platform::open(&s.dir.display().to_string());
                        }
                        if ui.small_button("⌨").on_hover_text("Terminal here").clicked() {
                            let _ = platform::open_terminal(&s.dir, &self.core.tool_paths(), &self.core.tool_env());
                        }
                        if s.app.is_some() && ui.small_button("📄").on_hover_text("App log").clicked() {
                            let log = self.core.paths.logs().join(format!("app-{}.log", vhost::slug(&s.name)));
                            platform::open(&log.display().to_string());
                        }
                        if s.auto
                            && ui
                                .small_button("✂")
                                .on_hover_text("Use my own vhost: copy the generated vhost to etc/<server>/sites/ and stop auto-generating it")
                                .clicked()
                        {
                            eject = Some(s.name.clone());
                        }
                        let sf = s.dir.join(".rustagon.toml");
                        if ui.small_button("⚙").on_hover_text("Open/create .rustagon.toml (cmd, port, root, auto, domains)").clicked() {
                            if !sf.exists() {
                                let _ = std::fs::write(&sf, SITE_FILE_TEMPLATE);
                            }
                            platform::open(&sf.display().to_string());
                        }
                    });
                    ui.end_row();
                }
            });
        });
        if let Some(name) = eject {
            match vhost::eject_site(&self.core, &name) {
                Ok(path) => {
                    platform::open(&path.display().to_string());
                    self.web_needs_restart = true;
                }
                Err(e) => self.error = Some(e.to_string()),
            }
        }
    }

    fn ui_quick_add(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(RichText::new("➕ Quick add (any version: URL, local zip or folder)").strong())
            .default_open(false)
            .show(ui, |ui| {
                ui.label(
                    RichText::new(
                        "Installs into bin\\<kind>\\<kind>-<version>. Example: kind = postgresql, version = 19.0, \
                         source = https://get.enterprisedb.com/postgresql/postgresql-19.0-3-windows-x64-binaries.zip. \
                         You can also just copy a folder into bin\\<kind>\\ yourself - it is picked up automatically.",
                    )
                    .small()
                    .weak(),
                );
                egui::Grid::new("qa").num_columns(2).show(ui, |ui| {
                    ui.label("Kind");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.qa_kind).hint_text("php, nginx, apache, mariadb, mysql, postgresql, redis, go, nodejs...").desired_width(320.0));
                        egui::ComboBox::from_id_salt("qa-kinds").selected_text("pick").width(60.0).show_ui(ui, |ui| {
                            for k in ["php", "nginx", "apache", "frankenphp", "mariadb", "mysql", "postgresql", "redis", "mailpit", "go", "nodejs", "composer", "git"] {
                                if ui.selectable_label(self.qa_kind == k, k).clicked() {
                                    self.qa_kind = k.into();
                                }
                            }
                        });
                    });
                    ui.end_row();
                    ui.label("Version");
                    ui.add(egui::TextEdit::singleline(&mut self.qa_version).hint_text("19.0").desired_width(120.0));
                    ui.end_row();
                    ui.label("Source");
                    ui.add(egui::TextEdit::singleline(&mut self.qa_src).hint_text("https://...zip  or  D:\\downloads\\x.zip  or  a folder").desired_width(460.0));
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.qa_save, "Remember URL in catalog.toml");
                    let ok = !self.qa_kind.trim().is_empty() && !self.qa_version.trim().is_empty() && !self.qa_src.trim().is_empty();
                    if ui.add_enabled(ok, egui::Button::new("⬇ Add")).clicked() {
                        let c = self.core.clone();
                        let (k, v, src, save) = (self.qa_kind.clone(), self.qa_version.clone(), self.qa_src.clone(), self.qa_save);
                        self.core.spawn_task(format!("Quick add {k} {v}"), move |t| {
                            let t2 = t.clone();
                            c.quick_add(&k, &v, &src, save, &move |done, total| {
                                if let Some(total) = total {
                                    t2.progress(done as f32 / total as f32);
                                }
                                t2.status(format!("{:.1} MB", done as f64 / 1e6));
                            })?;
                            t.status("Done");
                            Ok(())
                        });
                        self.qa_src.clear();
                    }
                });
            });
        ui.add_space(6.0);
    }

    fn ui_packages(&mut self, ui: &mut egui::Ui) {
        self.ui_quick_add(ui);
        ui.horizontal(|ui| {
            ui.label("Built-in packages download the latest versions from official sources. Your own entries live in catalog.toml.");
            if ui.small_button("Open catalog.toml").clicked() {
                platform::open(&self.core.paths.catalog_file().display().to_string());
            }
        });
        let cat = self.core.catalog.read().unwrap().clone();
        let mut action: Option<(String, String, bool)> = None; // (kind, dir, remove?)
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("pkgs").num_columns(3).striped(true).spacing([12.0, 8.0]).show(ui, |ui| {
                let mut last_kind = String::new();
                for p in &cat.packages {
                    ui.label(RichText::new(&p.label).strong());
                    if ui.button("⬇ Install").clicked() {
                        self.install(&p.id);
                    }
                    if p.kind != last_kind {
                        let current = self.core.current_dir(&p.kind).and_then(|d| d.file_name().map(|n| n.to_string_lossy().to_string()));
                        ui.horizontal_wrapped(|ui| {
                            for v in self.core.installed(&p.kind) {
                                let is_cur = current.as_deref() == Some(v.as_str());
                                let txt = if is_cur { RichText::new(format!("✔ {v}")).color(Color32::from_rgb(22, 163, 74)) } else { RichText::new(&v) };
                                ui.menu_button(txt, |ui| {
                                    if ui.button("Use this version").clicked() {
                                        action = Some((p.kind.clone(), v.clone(), false));
                                        ui.close();
                                    }
                                    if ui.button("Delete").clicked() {
                                        action = Some((p.kind.clone(), v.clone(), true));
                                        ui.close();
                                    }
                                });
                            }
                        });
                    } else {
                        ui.label("");
                    }
                    last_kind = p.kind.clone();
                    ui.end_row();
                }
            });
        });
        if let Some((kind, dir, remove)) = action {
            let r = if remove { self.core.remove_version(&kind, &dir) } else { self.core.use_version(&kind, &dir) };
            if let Err(e) = r {
                self.error = Some(e.to_string());
            }
            self.web_needs_restart = true;
            self.ext_cache = None;
        }
    }

    fn ui_php(&mut self, ui: &mut egui::Ui) {
        let cfg = self.core.cfg();
        let kind = if cfg.web_server == WebServer::FrankenPHP { "frankenphp" } else { "php" };
        ui.horizontal(|ui| {
            ui.label(if kind == "php" { "PHP version:" } else { "FrankenPHP (embedded PHP):" });
            self.version_combo(ui, kind, "ver-php-tab");
        });
        let Some(dir) = self.core.current_dir(kind) else {
            ui.label("PHP is not installed.");
            return;
        };
        ui.horizontal(|ui| {
            if ui.button("Open php.ini").clicked() {
                platform::open(&phpini::ini_path(&dir).display().to_string());
            }
            if ui.button("Open ext folder").clicked() {
                platform::open(&dir.join("ext").display().to_string());
            }
            if ui.button("⟳ Restart web server").clicked() {
                self.group_action("web", "Restart");
                self.web_needs_restart = false;
            }
        });
        if self.ext_cache.as_ref().map(|(d, _)| d != &dir).unwrap_or(true) {
            self.ext_cache = Some((dir.clone(), phpini::list_extensions(&dir).unwrap_or_default()));
        }
        ui.add_space(6.0);
        ui.heading("Extensions");
        let mut toggle = None;
        if let Some((_, exts)) = &mut self.ext_cache {
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("exts").num_columns(4).show(ui, |ui| {
                    for (i, (name, on)) in exts.iter_mut().enumerate() {
                        if ui.checkbox(on, name.as_str()).changed() {
                            toggle = Some((name.clone(), *on));
                        }
                        if i % 4 == 3 {
                            ui.end_row();
                        }
                    }
                });
            });
        }
        if let Some((name, on)) = toggle {
            match phpini::set_extension(&dir, &name, on) {
                Ok(_) => self.web_needs_restart = true,
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        if self.web_needs_restart {
            ui.colored_label(ORANGE, "⚠ Restart the web server to apply.");
        }
    }

    fn ui_settings(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            let d = &mut self.draft;
            ui.heading("Web server");
            ui.horizontal(|ui| {
                for w in WebServer::ALL {
                    ui.radio_value(&mut d.web_server, w, w.label());
                }
            });
            if d.web_server == WebServer::FrankenPHP {
                ui.label(RichText::new("FrankenPHP ships its own embedded PHP (no php-cgi needed). Native Windows support since v1.12.").small().weak());
            }
            ui.heading("Database");
            ui.horizontal(|ui| {
                for db in [Database::MariaDB, Database::MySQL, Database::None] {
                    ui.radio_value(&mut d.database, db, db.label());
                }
            });
            ui.checkbox(&mut d.postgres, "PostgreSQL");
            ui.checkbox(&mut d.redis, "Redis");
            ui.checkbox(&mut d.mailpit, "Mailpit (catch all mail sent from PHP)");
            ui.add_space(6.0);
            ui.heading("Virtual host & SSL");
            ui.checkbox(&mut d.auto_vhosts, "Auto virtual host for every folder in www/");
            ui.horizontal(|ui| {
                ui.label("Domain TLD:");
                ui.add(egui::TextEdit::singleline(&mut d.tld).desired_width(80.0));
            });
            ui.checkbox(&mut d.ssl, "Enable HTTPS (certificates issued by the Rustagon Root CA)");
            let mut docroot = d.document_root.clone().unwrap_or_default();
            ui.horizontal(|ui| {
                ui.label("Document root:");
                ui.add(egui::TextEdit::singleline(&mut docroot).hint_text("(default: <rustagon>\\www)").desired_width(320.0));
            });
            d.document_root = if docroot.trim().is_empty() { None } else { Some(docroot) };
            if self.extra_domains_text.is_empty() && !d.extra_domains.is_empty() {
                self.extra_domains_text = d.extra_domains.join(", ");
            }
            ui.horizontal(|ui| {
                ui.label("Extra domains:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.extra_domains_text)
                        .hint_text("shop.local, api.erp.test  (hosts file + SSL, for your own vhosts)")
                        .desired_width(420.0),
                );
            });
            d.extra_domains = self
                .extra_domains_text
                .split([',', ' ', ';'])
                .map(|x| x.trim().to_lowercase())
                .filter(|x| !x.is_empty())
                .collect();
            ui.add_space(6.0);
            ui.heading("Clean machine");
            ui.checkbox(&mut d.isolate, "Keep tool caches inside the Rustagon folder (GOPATH, GOCACHE, COMPOSER_HOME, npm cache/global)");
            ui.label(
                RichText::new("Extra env vars, per-service extra_args and background processes: edit rustagon.toml ([env], [extra_args], [[process]]).")
                    .small()
                    .weak(),
            );
            ui.add_space(6.0);
            ui.heading("Port");
            egui::Grid::new("ports").num_columns(4).show(ui, |ui| {
                let port = |ui: &mut egui::Ui, label: &str, v: &mut u16| {
                    ui.label(label);
                    ui.add(egui::DragValue::new(v).range(1..=65535));
                };
                port(ui, "HTTP", &mut d.http_port);
                port(ui, "HTTPS", &mut d.https_port);
                ui.end_row();
                port(ui, "MySQL/MariaDB", &mut d.mysql_port);
                port(ui, "PostgreSQL", &mut d.postgres_port);
                ui.end_row();
                port(ui, "Redis", &mut d.redis_port);
                port(ui, "php-cgi (first)", &mut d.php_cgi_port);
                ui.end_row();
                port(ui, "Mailpit SMTP", &mut d.mailpit_smtp_port);
                port(ui, "Mailpit Web", &mut d.mailpit_ui_port);
                ui.end_row();
                port(ui, "Go apps (first)", &mut d.app_port_start);
                ui.end_row();
            });
            ui.horizontal(|ui| {
                ui.label("php-cgi workers:");
                ui.add(egui::DragValue::new(&mut d.php_cgi_workers).range(1..=32));
            });
            ui.horizontal(|ui| {
                ui.label("MySQL root password:");
                ui.add(egui::TextEdit::singleline(&mut d.mysql_root_password).password(true).desired_width(160.0));
            });
            ui.label(RichText::new("(Only used when the data folder is first initialized)").small().weak());
            ui.add_space(6.0);
            ui.heading("Startup");
            ui.checkbox(&mut d.start_all_on_launch, "Start All when Rustagon opens");
            ui.checkbox(&mut d.close_to_tray, "Close button minimizes to the system tray");
            if ui.checkbox(&mut self.autostart, "Start with Windows").changed() {
                if let Ok(exe) = std::env::current_exe() {
                    if let Err(e) = platform::set_autostart(self.autostart, &exe) {
                        self.error = Some(e.to_string());
                    }
                }
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new("💾 Save settings").strong()).fill(ORANGE.gamma_multiply(0.25))).clicked() {
                    let mut new = self.draft.clone();
                    // keep what is only editable in rustagon.toml (you may have changed it by hand)
                    if let Ok(disk) = Config::load(&self.core.paths.config_file()) {
                        new.env = disk.env;
                        new.extra_args = disk.extra_args;
                        new.processes = disk.processes;
                        new.selected = disk.selected;
                    }
                    let changed_server = new.web_server != self.core.cfg().web_server;
                    if changed_server && self.core.sup.group_running("web") {
                        services::stop_group(&self.core, "web");
                    }
                    match self.core.update_cfg(|c| *c = new) {
                        Ok(_) => {
                            self.web_needs_restart = true;
                            crate_info("Settings saved");
                        }
                        Err(e) => self.error = Some(e.to_string()),
                    }
                }
                if ui.button("Discard changes").clicked() {
                    self.draft = self.core.cfg();
                    self.extra_domains_text.clear();
                }
                if ui.button("⟳ Reload rustagon.toml").on_hover_text("Use after editing rustagon.toml by hand").clicked() {
                    match self.core.reload_cfg() {
                        Ok(_) => {
                            self.draft = self.core.cfg();
                            self.extra_domains_text.clear();
                            self.web_needs_restart = true;
                        }
                        Err(e) => self.error = Some(format!("rustagon.toml: {e}")),
                    }
                }
            });
            ui.separator();
            ui.heading("Tools");
            ui.horizontal_wrapped(|ui| {
                if ui.button("🔒 Trust Root CA in Windows").on_hover_text("So browsers trust https://*.test").clicked() {
                    let ssl = self.core.paths.ssl();
                    let r = rustagon::ssl::ensure_ca(&ssl).and_then(|_| platform::trust_ca(&rustagon::ssl::files(&ssl).ca_cert));
                    if let Err(e) = r {
                        self.error = Some(e.to_string());
                    }
                }
                if ui.button("➕ Add php/composer/node... to PATH").clicked() {
                    let r = self.core.write_shims().and_then(|_| platform::add_to_user_path(&self.core.paths.shims()));
                    match r {
                        Ok(_) => crate_info("Added bin\\shims to PATH - open a new terminal to use it"),
                        Err(e) => self.error = Some(e.to_string()),
                    }
                }
                if ui.button("📝 Edit hosts file").clicked() {
                    platform::open(&platform::hosts_file().display().to_string());
                }
                if ui.button("📂 Config folder (etc)").clicked() {
                    platform::open(&self.core.paths.etc().display().to_string());
                }
                if ui.button("📝 rustagon.toml").clicked() {
                    platform::open(&self.core.paths.config_file().display().to_string());
                }
            });
        });
    }

    fn ui_logs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("Clear").clicked() {
                rustagon::log::clear();
            }
            if ui.button("📂 Logs folder").clicked() {
                platform::open(&self.core.paths.logs().display().to_string());
            }
        });
        let lines = rustagon::log::lines();
        egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false; 2]).show(ui, |ui| {
            for l in lines {
                let color = if l.contains("[ERROR]") {
                    Color32::from_rgb(185, 28, 28)
                } else if l.contains("[WARN]") {
                    ORANGE
                } else {
                    ui.visuals().text_color()
                };
                ui.label(RichText::new(l).monospace().size(12.0).color(color));
            }
        });
    }

    fn ui_tasks(&mut self, ui: &mut egui::Ui) {
        let tasks = self.core.tasks.lock().unwrap().clone();
        if tasks.is_empty() {
            return;
        }
        ui.separator();
        for t in &tasks {
            ui.horizontal(|ui| {
                if !t.done {
                    ui.spinner();
                } else if t.error.is_some() {
                    ui.colored_label(Color32::from_rgb(185, 28, 28), "✖");
                } else {
                    ui.colored_label(Color32::from_rgb(22, 163, 74), "✔");
                }
                ui.label(RichText::new(&t.title).strong());
                if !t.done && t.progress >= 0.0 {
                    ui.add(egui::ProgressBar::new(t.progress).desired_width(160.0).show_percentage());
                }
                let msg = t.error.clone().unwrap_or_else(|| t.status.clone());
                let short: String = msg.lines().next().unwrap_or("").chars().take(110).collect();
                ui.label(RichText::new(short).small()).on_hover_text(msg);
            });
        }
        if tasks.iter().all(|t| t.done) && ui.small_button("Hide").clicked() {
            self.core.clear_finished_tasks();
        }
    }
}

fn crate_info(msg: &str) {
    rustagon::log::write("INFO", msg);
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Runs even while the window is hidden in the tray
        self.handle_tray(ctx);
        if self.last_tick.elapsed() >= Duration::from_secs(1) {
            self.core.sup.tick();
            self.last_tick = Instant::now();
        }
        if self.last_refresh.elapsed() >= Duration::from_millis(700) {
            self.refresh();
        }
        // Close button -> hide to tray
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            if self._tray.is_some() && self.core.cfg().close_to_tray {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            } else {
                self.quitting = true;
                services::stop_all(&self.core);
            }
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("🦀 Rustagon").size(22.0).strong().color(ORANGE));
                ui.label(RichText::new(env!("CARGO_PKG_VERSION")).weak());
                ui.separator();
                for (t, name) in [
                    (Tab::Dashboard, "Dashboard"),
                    (Tab::Sites, "Sites"),
                    (Tab::Packages, "Packages"),
                    (Tab::Php, "PHP"),
                    (Tab::Settings, "Settings"),
                    (Tab::Logs, "Log"),
                ] {
                    ui.selectable_value(&mut self.tab, t, name);
                }
            });
            ui.add_space(4.0);
        });
        egui::Panel::bottom("tasks").show(ui, |ui| {
            self.ui_tasks(ui);
            ui.add_space(2.0);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(err) = self.error.clone() {
                ui.horizontal(|ui| {
                    ui.colored_label(Color32::from_rgb(185, 28, 28), format!("✖ {err}"));
                    if ui.small_button("OK").clicked() {
                        self.error = None;
                    }
                });
            }
            match self.tab {
                Tab::Dashboard => self.ui_dashboard(ui),
                Tab::Sites => self.ui_sites(ui),
                Tab::Packages => self.ui_packages(ui),
                Tab::Php => self.ui_php(ui),
                Tab::Settings => self.ui_settings(ui),
                Tab::Logs => self.ui_logs(ui),
            }
        });
        let _ = &self.tray_tx;
    }

    fn on_exit(&mut self) {
        services::stop_all(&self.core);
    }
}

fn main() -> eframe::Result {
    let core = match Core::open(Paths::detect(), false) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Rustagon failed to start: {e:#}");
            std::process::exit(1);
        }
    };
    let minimized = std::env::args().any(|a| a == "--minimized") || core.cfg().start_minimized;
    let _ = catalog::version_key; // keep import
    let icon = egui::IconData { rgba: icon_rgba(64), width: 64, height: 64 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Rustagon")
            .with_inner_size([820.0, 560.0])
            .with_min_inner_size([640.0, 420.0])
            .with_icon(icon)
            .with_visible(!(minimized && cfg!(windows))),
        ..Default::default()
    };
    eframe::run_native("Rustagon", options, Box::new(move |cc| Ok(Box::new(App::new(cc, core)))))
}
