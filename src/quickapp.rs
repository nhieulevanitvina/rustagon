//! Quick App (like Laragon's "Quick app"): project + database + virtual host in one step.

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
    Go,
    Python,
}

impl Template {
    pub const ALL: [Template; 7] = [
        Template::Laravel,
        Template::LaravelFilament,
        Template::WordPress,
        Template::Symfony,
        Template::Go,
        Template::Python,
        Template::Blank,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Template::Blank => "Blank (index.php)",
            Template::Laravel => "Laravel",
            Template::LaravelFilament => "Laravel + Filament",
            Template::Symfony => "Symfony (webapp)",
            Template::WordPress => "WordPress",
            Template::Go => "Go (net/http)",
            Template::Python => "Python (blank + .venv)",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "blank" | "php" => Some(Template::Blank),
            "laravel" => Some(Template::Laravel),
            "filament" | "laravel-filament" => Some(Template::LaravelFilament),
            "symfony" => Some(Template::Symfony),
            "wordpress" | "wp" => Some(Template::WordPress),
            "go" | "golang" => Some(Template::Go),
            "python" | "py" => Some(Template::Python),
            _ => None,
        }
    }
    fn needs_db(self) -> bool {
        !matches!(self, Template::Blank | Template::Go | Template::Python)
    }
}

const PY_SITE: &str = r#"# Rustagon settings for this project.
# Uncomment ONE cmd line (or write your own), then click Reload: Rustagon runs it with
# PORT set (and {port} replaced), and https://<name>.test is proxied to it.
#
# cmd = "uv run uvicorn main:app --reload --port {port}"           # FastAPI / Starlette
# cmd = "uv run flask --app app run --debug --port {port}"         # Flask
# cmd = "uv run python manage.py runserver 127.0.0.1:{port}"       # Django
# cmd = ".venv\Scripts\python.exe main.py"                         # anything else (read PORT)
"#;

const GO_MAIN: &str = r#"package main

import (
	"fmt"
	"log"
	"net/http"
	"os"
	"runtime"
)

func main() {
	// Rustagon passes the port to listen on in PORT and proxies https://<name>.test to it.
	port := os.Getenv("PORT")
	if port == "" {
		port = "8080"
	}
	mux := http.NewServeMux()
	mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		fmt.Fprintf(w, "Hello from Go %s on %s\n", runtime.Version(), r.Host)
	})
	addr := "127.0.0.1:" + port
	log.Printf("listening on http://%s", addr)
	log.Fatal(http.ListenAndServe(addr, mux))
}
"#;

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Run a command, streaming output into the log and task status.
fn run_stream(core: &Core, task: &TaskHandle, cwd: &Path, program: &Path, args: &[&str]) -> Result<()> {
    crate::info!("$ {} {}", program.display(), args.join(" "));
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .env("PATH", core.path_env())
        .envs(core.tool_env())
        .env("COMPOSER_NO_INTERACTION", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::platform::hide_window(&mut cmd);
    let mut child = cmd.spawn().with_context(|| format!("Cannot run {}", program.display()))?;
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
        bail!("Command failed (exit {:?})", st.code());
    }
    Ok(())
}

fn composer(core: &Core, task: &TaskHandle, cwd: &Path, args: &[&str]) -> Result<()> {
    let php = core.require_exe("php", "php")?;
    if core.installed("composer").is_empty() {
        bail!("Composer is not installed - install it in the Packages tab");
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbEngine {
    Auto,
    MariaDB,
    Postgres,
    /// No server database (Laravel keeps SQLite)
    None,
}

impl DbEngine {
    pub const ALL: [DbEngine; 4] = [DbEngine::Auto, DbEngine::MariaDB, DbEngine::Postgres, DbEngine::None];
    pub fn label(self) -> &'static str {
        match self {
            DbEngine::Auto => "Auto",
            DbEngine::MariaDB => "MariaDB",
            DbEngine::Postgres => "PostgreSQL",
            DbEngine::None => "None (SQLite)",
        }
    }
    pub fn group(self) -> Option<&'static str> {
        match self {
            DbEngine::MariaDB => Some("mariadb"),
            DbEngine::Postgres => Some("postgres"),
            _ => None,
        }
    }
    fn from_kind(k: &str) -> Self {
        match k {
            "mariadb" => DbEngine::MariaDB,
            "postgresql" => DbEngine::Postgres,
            _ => DbEngine::None,
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "auto" => Some(DbEngine::Auto),
            "mariadb" => Some(DbEngine::MariaDB),
            "postgres" | "postgresql" | "pgsql" => Some(DbEngine::Postgres),
            "none" | "sqlite" => Some(DbEngine::None),
            _ => None,
        }
    }
}

pub fn create(core: &Core, task: &TaskHandle, tpl: Template, name: &str, engine: DbEngine) -> Result<()> {
    if !valid_name(name) {
        bail!("Project name may only contain letters, digits, - and _");
    }
    let www = core.www();
    let dir = www.join(name);
    if dir.exists() {
        bail!("{} already exists", dir.display());
    }
    let cfg = core.cfg();
    let db = name.replace('-', "_");
    // Which database engine (Auto = first installed of MariaDB, PostgreSQL)
    let engine = if !tpl.needs_db() {
        DbEngine::None
    } else {
        match engine {
            DbEngine::Auto => ["mariadb", "postgresql"]
                .iter()
                .find(|k| !core.installed(k).is_empty())
                .map(|k| DbEngine::from_kind(k))
                .unwrap_or(DbEngine::None),
            e => e,
        }
    };
    if tpl == Template::WordPress && engine != DbEngine::MariaDB {
        bail!("WordPress needs MariaDB - install it in the Packages tab");
    }
    if let Some(group) = engine.group() {
        task.status(format!("Creating database {db} in {}...", engine.label()));
        if !core.sup.group_running(group) {
            crate::services::start_group(core, group)?;
        }
        crate::services::wait_ready(core, group, 30)?;
        match engine {
            DbEngine::Postgres => {
                // CREATE DATABASE has no IF NOT EXISTS in PostgreSQL; ignore "already exists"
                if let Err(e) = crate::services::pg_exec(core, &format!("CREATE DATABASE \"{db}\";")) {
                    if !e.to_string().contains("already exists") {
                        return Err(e);
                    }
                }
            }
            _ => crate::services::mysql_exec(
                core,
                group,
                &format!("CREATE DATABASE IF NOT EXISTS `{db}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;"),
            )?,
        }
        crate::info!("Created database {db} ({})", engine.label());
    }
    let domain = format!("{}.{}", crate::vhost::slug(name), cfg.tld);
    let scheme = if cfg.ssl { "https" } else { "http" };
    match tpl {
        Template::Blank => {
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join("index.php"), format!("<?php\necho '<h1>{name}</h1>';\nphpinfo();\n"))?;
        }
        Template::Laravel | Template::LaravelFilament => {
            task.status("composer create-project laravel/laravel ...");
            composer(core, task, &www, &["create-project", "laravel/laravel", name, "--prefer-dist"])?;
            let mut env: Vec<(&str, String)> = vec![("APP_URL", format!("{scheme}://{domain}"))];
            // Mailpit installed -> mail goes to it
            if !core.installed("mailpit").is_empty() {
                env.extend([
                    ("MAIL_MAILER", "smtp".into()),
                    ("MAIL_HOST", "127.0.0.1".into()),
                    ("MAIL_PORT", cfg.mailpit_smtp_port.to_string()),
                ]);
            }
            // Redis installed -> cache, sessions and queues on Redis through predis
            // (pure PHP client: works with every PHP version, no phpredis DLL needed)
            let use_redis = !core.installed("redis").is_empty();
            if use_redis {
                task.status("composer require predis/predis ...");
                composer(core, task, &dir, &["require", "predis/predis"])?;
                env.extend([
                    ("REDIS_CLIENT", "predis".into()),
                    ("REDIS_HOST", "127.0.0.1".into()),
                    ("REDIS_PORT", cfg.redis_port.to_string()),
                    ("CACHE_STORE", "redis".into()),
                    ("SESSION_DRIVER", "redis".into()),
                    ("QUEUE_CONNECTION", "redis".into()),
                ]);
            }
            match engine {
                DbEngine::MariaDB => env.extend([
                    ("DB_CONNECTION", "mariadb".into()),
                    ("DB_HOST", "127.0.0.1".into()),
                    ("DB_PORT", crate::services::mysql_like_port(core, engine.group().unwrap()).to_string()),
                    ("DB_DATABASE", db.clone()),
                    ("DB_USERNAME", "root".into()),
                    ("DB_PASSWORD", cfg.mysql_root_password.clone()),
                ]),
                DbEngine::Postgres => env.extend([
                    ("DB_CONNECTION", "pgsql".into()),
                    ("DB_HOST", "127.0.0.1".into()),
                    ("DB_PORT", cfg.postgres_port.to_string()),
                    ("DB_DATABASE", db.clone()),
                    ("DB_USERNAME", "postgres".into()),
                    ("DB_PASSWORD", String::new()),
                ]),
                _ => {} // keep Laravel's default SQLite
            }
            let pairs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
            set_env(&dir.join(".env"), &pairs)?;
            if engine.group().is_some() {
                let php = core.require_exe("php", "php")?;
                task.status("php artisan migrate ...");
                run_stream(core, task, &dir, &php, &["artisan", "migrate", "--force"])?;
            }
            if tpl == Template::LaravelFilament {
                task.status("composer require filament/filament ...");
                composer(core, task, &dir, &["require", "filament/filament", "-W"])?;
                let php = core.require_exe("php", "php")?;
                run_stream(core, task, &dir, &php, &["artisan", "filament:install", "--panels", "--no-interaction"])?;
                crate::info!("Create an admin user: cd www/{name} && php artisan make:filament-user");
            }
        }
        Template::Go => {
            let go = core.require_exe("go", "go")?;
            std::fs::create_dir_all(&dir)?;
            task.status("go mod init ...");
            run_stream(core, task, &dir, &go, &["mod", "init", name])?;
            std::fs::write(dir.join("main.go"), GO_MAIN)?;
            std::fs::write(dir.join(".gitignore"), "/tmp\n*.exe\n")?;
        }
        Template::Python => {
            let py = core.require_exe("python", "python")?;
            std::fs::create_dir_all(&dir)?;
            let py_s = py.display().to_string();
            match core.find_exe("uv", "uv") {
                Some(uv) => {
                    task.status("uv venv ...");
                    run_stream(core, task, &dir, &uv, &["venv", "--python", &py_s])?;
                }
                None => {
                    task.status("python -m venv .venv ...");
                    run_stream(core, task, &dir, &py, &["-m", "venv", ".venv"])?;
                }
            }
            std::fs::write(dir.join(".rustagon.toml"), PY_SITE)?;
            std::fs::write(dir.join(".gitignore"), ".venv/\n__pycache__/\n*.pyc\n")?;
            crate::info!("Python project {name}: install your framework (e.g. cd www/{name} && uv pip install fastapi uvicorn), then set cmd in .rustagon.toml");
        }
        Template::Symfony => {
            task.status("composer create-project symfony/skeleton ...");
            composer(core, task, &www, &["create-project", "symfony/skeleton", name])?;
            composer(core, task, &dir, &["require", "webapp"])?;
        }
        Template::WordPress => {
            task.status("Downloading WordPress...");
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
                    .replace("'localhost'", &format!("'127.0.0.1:{}'", crate::services::mysql_like_port(core, engine.group().unwrap())));
                std::fs::write(dir.join("wp-config.php"), t)?;
            }
        }
    }
    task.status("Updating virtual hosts...");
    crate::services::reload(core)?;
    let url = format!("{scheme}://{domain}");
    crate::info!("Project {name} is ready: {url}");
    task.status(format!("Done: {url}"));
    Ok(())
}
