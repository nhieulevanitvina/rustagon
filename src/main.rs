// Ẩn console đen khi chạy GUI trên Windows (bản release)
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
}

// ───────────────────────────── icon ─────────────────────────────

/// Icon 32x32 vẽ bằng code: ô vuông bo góc màu cam + chữ "R" trắng.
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
        ("show", "Mở Rustagon"),
        ("start", "▶ Start All"),
        ("stop", "■ Stop All"),
        ("web", "Mở http://localhost"),
        ("term", "Terminal"),
        ("root", "Thư mục www"),
        ("quit", "Thoát"),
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
    // Segoe UI hiển thị tiếng Việt đẹp hơn font mặc định của egui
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

// ───────────────────────────── App ─────────────────────────────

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
        let c = self.core.cfg();
        self.sites = vhost::detect_sites(&self.core.www(), &c.tld);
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
        self.core.spawn_task("Reload", move |_| services::reload(&c));
    }
    fn open_web(&self) {
        let c = self.core.cfg();
        let port = if c.http_port == 80 { String::new() } else { format!(":{}", c.http_port) };
        platform::open(&format!("http://localhost{port}"));
    }
    fn open_terminal(&mut self) {
        if let Err(e) = platform::open_terminal(&self.core.www(), &self.core.tool_paths()) {
            self.error = Some(format!("Không mở được terminal: {e}"));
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

    // ───────────── các tab ─────────────

    fn ui_dashboard(&mut self, ui: &mut egui::Ui) {
        let cfg = self.core.cfg();
        egui::Grid::new("svc").num_columns(6).spacing([16.0, 10.0]).striped(true).show(ui, |ui| {
            ui.strong("");
            ui.strong("Dịch vụ");
            ui.strong("Phiên bản");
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
                // Chọn phiên bản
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
            ui.colored_label(ORANGE, "⚠ Có thay đổi cần Reload web server.");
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
            if ui.add(big("⟳ Reload")).on_hover_text("Quét lại www/, sinh lại vhost/SSL/hosts").clicked() {
                self.reload();
            }
            if cfg.mailpit && ui.add(big("✉ Mail")).clicked() {
                platform::open(&format!("http://localhost:{}", cfg.mailpit_ui_port));
            }
        });
        ui.add_space(8.0);
        ui.label(RichText::new(format!("Thư mục: {}", self.core.paths.root.display())).small().weak());
        let missing: Vec<&str> = ["php", cfg.web_server.kind(), "composer", "cacert"]
            .into_iter()
            .chain(cfg.database.kind())
            .filter(|k| !(*k == "php" && !cfg.web_server.needs_php_cgi()) && self.core.installed(k).is_empty())
            .collect();
        if !missing.is_empty() {
            ui.add_space(8.0);
            ui.group(|ui| {
                ui.colored_label(ORANGE, format!("Chưa cài: {}", missing.join(", ")));
                if ui.button("⬇ Tải bộ khởi đầu (bản mới nhất)").clicked() {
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
        self.core.spawn_task(format!("Cài {id}"), move |t| {
            t.status("Đang tìm bản mới nhất…");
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
            .unwrap_or_else(|| "(chưa cài)".into());
        let mut chosen = None;
        egui::ComboBox::from_id_salt(id).selected_text(&current).show_ui(ui, |ui| {
            for v in &installed {
                if ui.selectable_label(*v == current, v).clicked() {
                    chosen = Some(v.clone());
                }
            }
            if installed.is_empty() {
                ui.label("Vào tab Gói để tải");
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
            ui.add(egui::TextEdit::singleline(&mut self.quick_name).hint_text("tên-project").desired_width(180.0));
            ui.label(format!(".{}", cfg.tld));
            let ok = rustagon::quickapp::valid_name(&self.quick_name);
            if ui.add_enabled(ok, egui::Button::new("Tạo")).clicked() {
                let c = self.core.clone();
                let (tpl, name) = (self.quick_tpl, self.quick_name.clone());
                self.core.spawn_task(format!("Tạo {} ({})", name, tpl.label()), move |t| {
                    rustagon::quickapp::create(&c, t, tpl, &name)
                });
                self.quick_name.clear();
            }
        });
        ui.label(RichText::new("Tự tạo thư mục, database (nếu cần), virtual host và SSL.").small().weak());
        ui.add_space(10.0);
        ui.separator();
        ui.horizontal(|ui| {
            ui.heading(format!("Sites ({})", self.sites.len()));
            if ui.button("⟳ Quét lại & Reload").clicked() {
                self.reload();
            }
        });
        let scheme = if cfg.ssl { "https" } else { "http" };
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("sites").num_columns(3).striped(true).spacing([12.0, 6.0]).show(ui, |ui| {
                for s in &self.sites {
                    ui.hyperlink_to(&s.domain, format!("{scheme}://{}", s.domain));
                    ui.label(RichText::new(s.root.display().to_string()).small());
                    ui.horizontal(|ui| {
                        if ui.small_button("📁").on_hover_text("Mở thư mục").clicked() {
                            platform::open(&s.dir.display().to_string());
                        }
                        if ui.small_button("⌨").on_hover_text("Terminal tại đây").clicked() {
                            let _ = platform::open_terminal(&s.dir, &self.core.tool_paths());
                        }
                    });
                    ui.end_row();
                }
            });
        });
    }

    fn ui_packages(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Tải phiên bản mới nhất từ nguồn chính thức. Sửa catalog.toml để thêm phiên bản/URL khác.");
            if ui.small_button("Mở catalog.toml").clicked() {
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
                    if ui.button("⬇ Cài").clicked() {
                        self.install(&p.id);
                    }
                    if p.kind != last_kind {
                        let current = self.core.current_dir(&p.kind).and_then(|d| d.file_name().map(|n| n.to_string_lossy().to_string()));
                        ui.horizontal_wrapped(|ui| {
                            for v in self.core.installed(&p.kind) {
                                let is_cur = current.as_deref() == Some(v.as_str());
                                let txt = if is_cur { RichText::new(format!("✔ {v}")).color(Color32::from_rgb(22, 163, 74)) } else { RichText::new(&v) };
                                ui.menu_button(txt, |ui| {
                                    if ui.button("Dùng bản này").clicked() {
                                        action = Some((p.kind.clone(), v.clone(), false));
                                        ui.close();
                                    }
                                    if ui.button("Xoá").clicked() {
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
            ui.label(if kind == "php" { "Phiên bản PHP:" } else { "FrankenPHP (PHP nhúng):" });
            self.version_combo(ui, kind, "ver-php-tab");
        });
        let Some(dir) = self.core.current_dir(kind) else {
            ui.label("Chưa cài PHP.");
            return;
        };
        ui.horizontal(|ui| {
            if ui.button("Mở php.ini").clicked() {
                platform::open(&phpini::ini_path(&dir).display().to_string());
            }
            if ui.button("Mở thư mục ext").clicked() {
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
            ui.colored_label(ORANGE, "⚠ Restart web server để áp dụng.");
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
                ui.label(RichText::new("FrankenPHP dùng PHP nhúng sẵn trong gói (không cần php-cgi). Hỗ trợ native Windows từ v1.12.").small().weak());
            }
            ui.heading("Database");
            ui.horizontal(|ui| {
                for db in [Database::MariaDB, Database::MySQL, Database::None] {
                    ui.radio_value(&mut d.database, db, db.label());
                }
            });
            ui.checkbox(&mut d.postgres, "PostgreSQL");
            ui.checkbox(&mut d.redis, "Redis");
            ui.checkbox(&mut d.mailpit, "Mailpit (bắt mọi email gửi từ PHP)");
            ui.add_space(6.0);
            ui.heading("Virtual host & SSL");
            ui.checkbox(&mut d.auto_vhosts, "Tự tạo virtual host cho mỗi thư mục trong www/");
            ui.horizontal(|ui| {
                ui.label("Đuôi domain:");
                ui.add(egui::TextEdit::singleline(&mut d.tld).desired_width(80.0));
            });
            ui.checkbox(&mut d.ssl, "Bật HTTPS (chứng chỉ do Root CA riêng của Rustagon cấp)");
            let mut docroot = d.document_root.clone().unwrap_or_default();
            ui.horizontal(|ui| {
                ui.label("Document root:");
                ui.add(egui::TextEdit::singleline(&mut docroot).hint_text("(mặc định: <rustagon>\\www)").desired_width(320.0));
            });
            d.document_root = if docroot.trim().is_empty() { None } else { Some(docroot) };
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
                port(ui, "php-cgi (bắt đầu)", &mut d.php_cgi_port);
                ui.end_row();
                port(ui, "Mailpit SMTP", &mut d.mailpit_smtp_port);
                port(ui, "Mailpit Web", &mut d.mailpit_ui_port);
                ui.end_row();
            });
            ui.horizontal(|ui| {
                ui.label("Số worker php-cgi:");
                ui.add(egui::DragValue::new(&mut d.php_cgi_workers).range(1..=32));
            });
            ui.horizontal(|ui| {
                ui.label("Mật khẩu root MySQL:");
                ui.add(egui::TextEdit::singleline(&mut d.mysql_root_password).password(true).desired_width(160.0));
            });
            ui.label(RichText::new("(Chỉ áp dụng khi khởi tạo dữ liệu lần đầu)").small().weak());
            ui.add_space(6.0);
            ui.heading("Khởi động");
            ui.checkbox(&mut d.start_all_on_launch, "Start All khi mở Rustagon");
            ui.checkbox(&mut d.close_to_tray, "Bấm X thì thu nhỏ xuống khay hệ thống");
            if ui.checkbox(&mut self.autostart, "Chạy cùng Windows").changed() {
                if let Ok(exe) = std::env::current_exe() {
                    if let Err(e) = platform::set_autostart(self.autostart, &exe) {
                        self.error = Some(e.to_string());
                    }
                }
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new("💾 Lưu cài đặt").strong()).fill(ORANGE.gamma_multiply(0.25))).clicked() {
                    let new = self.draft.clone();
                    let changed_server = new.web_server != self.core.cfg().web_server;
                    if changed_server && self.core.sup.group_running("web") {
                        services::stop_group(&self.core, "web");
                    }
                    match self.core.update_cfg(|c| *c = new) {
                        Ok(_) => {
                            self.web_needs_restart = true;
                            crate_info("Đã lưu cài đặt");
                        }
                        Err(e) => self.error = Some(e.to_string()),
                    }
                }
                if ui.button("Huỷ thay đổi").clicked() {
                    self.draft = self.core.cfg();
                }
            });
            ui.separator();
            ui.heading("Công cụ");
            ui.horizontal_wrapped(|ui| {
                if ui.button("🔒 Cài Root CA vào Windows").on_hover_text("Để trình duyệt tin HTTPS *.test").clicked() {
                    let ssl = self.core.paths.ssl();
                    let r = rustagon::ssl::ensure_ca(&ssl).and_then(|_| platform::trust_ca(&rustagon::ssl::files(&ssl).ca_cert));
                    if let Err(e) = r {
                        self.error = Some(e.to_string());
                    }
                }
                if ui.button("➕ Thêm php/composer/node… vào PATH").clicked() {
                    let r = self.core.write_shims().and_then(|_| platform::add_to_user_path(&self.core.paths.shims()));
                    match r {
                        Ok(_) => crate_info("Đã thêm bin\\shims vào PATH — mở terminal mới để dùng"),
                        Err(e) => self.error = Some(e.to_string()),
                    }
                }
                if ui.button("📝 Sửa file hosts").clicked() {
                    platform::open(&platform::hosts_file().display().to_string());
                }
                if ui.button("📂 Thư mục cấu hình (etc)").clicked() {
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
            if ui.button("Xoá").clicked() {
                rustagon::log::clear();
            }
            if ui.button("📂 Thư mục logs").clicked() {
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
        if tasks.iter().all(|t| t.done) && ui.small_button("Ẩn").clicked() {
            self.core.clear_finished_tasks();
        }
    }
}

fn crate_info(msg: &str) {
    rustagon::log::write("INFO", msg);
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Chạy cả khi cửa sổ đang ẩn dưới khay
        self.handle_tray(ctx);
        if self.last_tick.elapsed() >= Duration::from_secs(1) {
            self.core.sup.tick();
            self.last_tick = Instant::now();
        }
        if self.last_refresh.elapsed() >= Duration::from_millis(700) {
            self.refresh();
        }
        // Đóng cửa sổ → thu xuống khay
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
                    (Tab::Dashboard, "Bảng điều khiển"),
                    (Tab::Sites, "Sites"),
                    (Tab::Packages, "Gói"),
                    (Tab::Php, "PHP"),
                    (Tab::Settings, "Cài đặt"),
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
            eprintln!("Không khởi tạo được Rustagon: {e:#}");
            std::process::exit(1);
        }
    };
    let minimized = std::env::args().any(|a| a == "--minimized") || core.cfg().start_minimized;
    let _ = catalog::version_key; // giữ import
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
