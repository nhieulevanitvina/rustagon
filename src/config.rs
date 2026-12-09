use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum WebServer {
    /// ("apache" from older settings files is read as Nginx - Apache support was removed)
    #[default]
    #[serde(alias = "apache")]
    Nginx,
    FrankenPHP,
}

impl WebServer {
    pub const ALL: [WebServer; 2] = [WebServer::Nginx, WebServer::FrankenPHP];
    pub fn kind(self) -> &'static str {
        match self {
            WebServer::Nginx => "nginx",
            WebServer::FrankenPHP => "frankenphp",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            WebServer::Nginx => "Nginx",
            WebServer::FrankenPHP => "FrankenPHP",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Which web server serves the sites (any installed one)
    pub web_server: WebServer,
    /// "Auto" checkboxes on the Dashboard = included in Start All
    pub web: bool,
    pub mariadb: bool,
    pub mariadb_port: u16,
    /// Pre-0.4 port shared by MariaDB/MySQL; migrated on load
    #[serde(skip_serializing)]
    pub mysql_port: Option<u16>,
    /// Pre-0.4 key ("mariadb" / "mysql" / "none"); migrated on load
    #[serde(skip_serializing)]
    pub database: Option<String>,
    /// TLD for auto virtual hosts: blog -> blog.test
    pub tld: String,
    pub auto_vhosts: bool,
    pub ssl: bool,
    /// Listen on all network interfaces (LAN / phone testing). Off = 127.0.0.1 only,
    /// which also avoids Windows Firewall prompts.
    pub listen_lan: bool,
    pub http_port: u16,
    pub https_port: u16,
    /// MariaDB root password (set at first initialization)
    pub mysql_root_password: String,
    pub php_cgi_port: u16,
    /// php-cgi on Windows handles one request at a time -> run several workers.
    pub php_cgi_workers: u8,
    pub postgres: bool,
    pub postgres_port: u16,
    pub redis: bool,
    pub redis_port: u16,
    pub mailpit: bool,
    pub mailpit_smtp_port: u16,
    pub mailpit_ui_port: u16,
    /// First port handed to app sites (Go apps get PORT=8100, 8101, ...)
    pub app_port_start: u16,
    /// Active version per kind: "php" -> "php-8.4.15"
    pub selected: BTreeMap<String, String>,
    pub start_all_on_launch: bool,
    pub start_minimized: bool,
    pub close_to_tray: bool,
    /// Custom www folder (empty = <root>/www)
    pub document_root: Option<String>,
    /// Extra domains for your own vhosts: added to the hosts file and the SSL certificate
    pub extra_domains: Vec<String>,
    /// Keep tool caches/global installs inside the Rustagon folder
    /// (GOPATH, GOCACHE, COMPOSER_HOME, npm cache/prefix...) instead of your user profile
    pub isolate: bool,
    /// Extra environment variables for every service, app, process and the Terminal
    pub env: BTreeMap<String, String>,
    /// Extra command-line arguments per service:
    /// keys = web, php-cgi, mariadb, postgres, redis, mailpit
    pub extra_args: BTreeMap<String, Vec<String>>,
    /// Background processes (like Laragon's Procfile): queue workers, vite, schedulers...
    #[serde(rename = "process")]
    pub processes: Vec<Process>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Process {
    pub name: String,
    pub cmd: String,
    /// Working folder, relative to the Rustagon folder (e.g. "www/erp") or absolute
    #[serde(default)]
    pub cwd: Option<String>,
    /// Start with Start All (default true)
    #[serde(default = "yes")]
    pub autostart: bool,
}

fn yes() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Self {
            web_server: WebServer::Nginx,
            web: true,
            mariadb: true,
            mariadb_port: 3306,
            database: None,
            tld: "test".into(),
            auto_vhosts: true,
            ssl: true,
            listen_lan: false,
            http_port: 80,
            https_port: 443,
            mysql_port: None,
            mysql_root_password: String::new(),
            php_cgi_port: 9100,
            php_cgi_workers: 4,
            postgres: true,
            postgres_port: 5432,
            redis: true,
            redis_port: 6379,
            mailpit: true,
            mailpit_smtp_port: 1025,
            mailpit_ui_port: 8025,
            app_port_start: 8100,
            selected: BTreeMap::new(),
            start_all_on_launch: false,
            start_minimized: false,
            close_to_tray: true,
            document_root: None,
            extra_domains: vec![],
            isolate: true,
            env: BTreeMap::new(),
            extra_args: BTreeMap::new(),
            processes: vec![],
        }
    }
}

impl Config {
    /// Nginx needs php-cgi workers; FrankenPHP runs its own embedded PHP.
    pub fn uses_php_cgi(&self) -> bool {
        self.web_server == WebServer::Nginx
    }

    pub fn load(path: &Path) -> anyhow::Result<Self> {
        if !path.exists() {
            let c = Self::default();
            c.save(path)?;
            return Ok(c);
        }
        let text = std::fs::read_to_string(path)?;
        let mut c: Config = toml::from_str(&text)?;
        // 0.1-0.3: one `database` choice + one `mysql_port` (MySQL support has since been removed)
        // (0.4-0.5 had a separate MySQL port: just dropped)
        let legacy_db = c.database.take();
        let old_port = c.mysql_port.take();
        if legacy_db.is_some() || old_port.is_some() {
            if let (Some(_), Some(p)) = (legacy_db, old_port) {
                c.mariadb_port = p;
            }
            c.save(path)?;
        }
        Ok(c)
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let text = format!(
            "# Rustagon settings - you may edit by hand; restart Rustagon to apply\n{}",
            toml::to_string_pretty(self)?
        );
        std::fs::write(path, text)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_and_partial() {
        let c: Config = toml::from_str(
            "web_server = \"frankenphp\"\nredis = true\n[extra_args]\nmailpit = [\"--max\", \"500\"]\n[[process]]\nname = \"queue\"\ncmd = \"php artisan queue:work\"\ncwd = \"www/erp\"\n",
        )
        .unwrap();
        assert_eq!(c.processes[0].name, "queue");
        assert!(c.processes[0].autostart);
        assert_eq!(c.extra_args["mailpit"], vec!["--max", "500"]);
        assert_eq!(c.web_server, WebServer::FrankenPHP);
        assert!(c.redis);
        assert_eq!(c.tld, "test");
        let s = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&s).unwrap();
        assert_eq!(back.web_server, WebServer::FrankenPHP);
        assert!(!s.contains("database"));
    }

    #[test]
    fn legacy_settings_migrate() {
        let dir = std::env::temp_dir().join(format!("rgn-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("rustagon.toml");
        std::fs::write(&p, "database = \"mariadb\"\nmysql_port = 3310\nweb_server = \"apache\"\n").unwrap();
        let c = Config::load(&p).unwrap();
        assert_eq!(c.mariadb_port, 3310);
        assert_eq!(c.web_server, WebServer::Nginx);
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(!t.contains("database =") && !t.contains("mysql_port"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
