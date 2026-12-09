//! Quick App (giống Laragon "Quick app"): tạo project + database + virtual host trong 1 bước.

use crate::core::{Core, TaskHandle};
use anyhow::{Context, Result, bail};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Template {
    Blank,
    Laravel,
    LaravelFilament,
    Symfony,
    WordPress,
}

impl Template {
    pub const ALL: [Template; 5] =
        [Template::Laravel, Template::LaravelFilament, Template::WordPress, Template::Symfony, Template::Blank];
    pub fn label(self) -> &'static str {
        match self {
            Template::Blank => "Trống (index.php)",
            Template::Laravel => "Laravel",
            Template::LaravelFilament => "Laravel + Filament",
            Template::Symfony => "Symfony (webapp)",
            Template::WordPress => "WordPress",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "blank" | "php" => Some(Template::Blank),
            "laravel" => Some(Template::Laravel),
            "filament" | "laravel-filament" => Some(Template::LaravelFilament),
            "symfony" => Some(Template::Symfony),
            "wordpress" | "wp" => Some(Template::WordPress),
            _ => None,
        }
    }
    fn needs_db(self) -> bool {
        !matches!(self, Template::Blank)
    }
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Chạy lệnh, stream output vào log + status của task.
fn run_stream(core: &Core, task: &TaskHandle, cwd: &Path, program: &Path, args: &[&str]) -> Result<()> {
    crate::info!("$ {} {}", program.display(), args.join(" "));
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .env("PATH", std::env::join_paths(core.tool_paths().into_iter().chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())))?)
        .env("COMPOSER_NO_INTERACTION", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::platform::hide_window(&mut cmd);
    let mut child = cmd.spawn().with_context(|| format!("Không chạy được {}", program.display()))?;
    let stderr = child.stderr.take().unwrap();
    let t2 = task.clone();
    let h = std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if !line.trim().is_empty() {
                crate::info!("  {line}");
                t2.status(line);
            }
        }
    });
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        if !line.trim().is_empty() {
            crate::info!("  {line}");
            task.status(line);
        }
    }
    let _ = h.join();
    let st = child.wait()?;
    if !st.success() {
        bail!("Lệnh thất bại (exit {:?})", st.code());
    }
    Ok(())
}

fn composer(core: &Core, task: &TaskHandle, cwd: &Path, args: &[&str]) -> Result<()> {
    let php = core.require_exe("php", "php")?;
    let phar = core.require_dir("composer")?.join("composer.phar");
    let mut all = vec![phar.to_str().unwrap()];
    all.extend_from_slice(args);
    run_stream(core, task, cwd, &php, &all)
}

fn set_env(file: &Path, pairs: &[(&str, &str)]) -> Result<()> {
    let mut text = std::fs::read_to_string(file).unwrap_or_default();
    for (k, v) in pairs {
        let re = regex::Regex::new(&format!(r"(?m)^#?\s*{}=.*$", regex::escape(k)))?;
        let line = format!("{k}={v}");
        if re.is_match(&text) {
            text = re.replace(&text, line.as_str()).to_string();
        } else {
            text.push_str(&format!("\n{line}"));
        }
    }
    std::fs::write(file, text)?;
    Ok(())
}

pub fn create(core: &Core, task: &TaskHandle, tpl: Template, name: &str) -> Result<()> {
    if !valid_name(name) {
        bail!("Tên project chỉ gồm chữ, số, - và _");
    }
    let www = core.www();
    let dir = www.join(name);
    if dir.exists() {
        bail!("{} đã tồn tại", dir.display());
    }
    let cfg = core.cfg();
    let db = name.replace('-', "_");
    if tpl.needs_db() && cfg.database.kind().is_some() {
        task.status("Tạo database…");
        if !core.sup.group_running("database") {
            crate::services::start_group(core, "database")?;
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
        crate::services::mysql_exec(
            core,
            &format!("CREATE DATABASE IF NOT EXISTS `{db}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;"),
        )?;
        crate::info!("Đã tạo database {db}");
    }
    let domain = format!("{}.{}", crate::vhost::slug(name), cfg.tld);
    let scheme = if cfg.ssl { "https" } else { "http" };
    match tpl {
        Template::Blank => {
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join("index.php"), format!("<?php\necho '<h1>{name}</h1>';\nphpinfo();\n"))?;
        }
        Template::Laravel | Template::LaravelFilament => {
            task.status("composer create-project laravel/laravel …");
            composer(core, task, &www, &["create-project", "laravel/laravel", name, "--prefer-dist"])?;
            if cfg.database.kind().is_some() {
                set_env(
                    &dir.join(".env"),
                    &[
                        ("APP_URL", &format!("{scheme}://{domain}")),
                        ("DB_CONNECTION", if cfg.database == crate::config::Database::MySQL { "mysql" } else { "mariadb" }),
                        ("DB_HOST", "127.0.0.1"),
                        ("DB_PORT", &cfg.mysql_port.to_string()),
                        ("DB_DATABASE", &db),
                        ("DB_USERNAME", "root"),
                        ("DB_PASSWORD", &cfg.mysql_root_password),
                        ("MAIL_MAILER", "smtp"),
                        ("MAIL_HOST", "127.0.0.1"),
                        ("MAIL_PORT", &cfg.mailpit_smtp_port.to_string()),
                    ],
                )?;
                let php = core.require_exe("php", "php")?;
                task.status("php artisan migrate …");
                run_stream(core, task, &dir, &php, &["artisan", "migrate", "--force"])?;
            }
            if tpl == Template::LaravelFilament {
                task.status("composer require filament/filament …");
                composer(core, task, &dir, &["require", "filament/filament", "-W"])?;
                let php = core.require_exe("php", "php")?;
                run_stream(core, task, &dir, &php, &["artisan", "filament:install", "--panels", "--no-interaction"])?;
                crate::info!("Tạo user admin: cd www/{name} && php artisan make:filament-user");
            }
        }
        Template::Symfony => {
            task.status("composer create-project symfony/skeleton …");
            composer(core, task, &www, &["create-project", "symfony/skeleton", name])?;
            composer(core, task, &dir, &["require", "webapp"])?;
        }
        Template::WordPress => {
            task.status("Tải WordPress…");
            let zip = core.paths.tmp().join("wordpress-latest.zip");
            let t = task.clone();
            crate::download::download("https://wordpress.org/latest.zip", &zip, None, &move |d, total| {
                if let Some(tt) = total {
                    t.progress(d as f32 / tt as f32);
                }
            })?;
            crate::download::extract_zip(&zip, &dir)?;
            let _ = std::fs::remove_file(zip);
            let sample = dir.join("wp-config-sample.php");
            if sample.exists() {
                let t = std::fs::read_to_string(&sample)?
                    .replace("database_name_here", &db)
                    .replace("username_here", "root")
                    .replace("password_here", &cfg.mysql_root_password)
                    .replace("'localhost'", &format!("'127.0.0.1:{}'", cfg.mysql_port));
                std::fs::write(dir.join("wp-config.php"), t)?;
            }
        }
    }
    task.status("Cập nhật virtual host…");
    crate::services::reload(core)?;
    let url = format!("{scheme}://{domain}");
    crate::info!("✔ Project {name} sẵn sàng: {url}");
    task.status(format!("Xong: {url}"));
    Ok(())
}
