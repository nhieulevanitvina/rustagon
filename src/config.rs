use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum WebServer {
    #[default]
    Nginx,
    Apache,
    FrankenPHP,
}

impl WebServer {
    pub const ALL: [WebServer; 3] = [WebServer::Nginx, WebServer::Apache, WebServer::FrankenPHP];
    pub fn kind(self) -> &'static str {
        match self {
            WebServer::Nginx => "nginx",
            WebServer::Apache => "apache",
            WebServer::FrankenPHP => "frankenphp",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            WebServer::Nginx => "Nginx",
            WebServer::Apache => "Apache",
            WebServer::FrankenPHP => "FrankenPHP",
        }
    }
    /// Nginx/Apache cần php-cgi; FrankenPHP nhúng sẵn PHP.
    pub fn needs_php_cgi(self) -> bool {
        !matches!(self, WebServer::FrankenPHP)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Database {
    #[default]
    MariaDB,
    MySQL,
    None,
}

impl Database {
    pub fn kind(self) -> Option<&'static str> {
        match self {
            Database::MariaDB => Some("mariadb"),
            Database::MySQL => Some("mysql"),
            Database::None => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Database::MariaDB => "MariaDB",
            Database::MySQL => "MySQL",
            Database::None => "(không dùng)",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub web_server: WebServer,
    pub database: Database,
    /// Đuôi domain cho virtual host tự động: blog → blog.test
    pub tld: String,
    pub auto_vhosts: bool,
    pub ssl: bool,
    pub http_port: u16,
    pub https_port: u16,
    pub mysql_port: u16,
    pub mysql_root_password: String,
    pub php_cgi_port: u16,
    /// php-cgi trên Windows xử lý 1 request/lần → chạy nhiều worker.
    pub php_cgi_workers: u8,
    pub postgres: bool,
    pub postgres_port: u16,
    pub redis: bool,
    pub redis_port: u16,
    pub mailpit: bool,
    pub mailpit_smtp_port: u16,
    pub mailpit_ui_port: u16,
    /// Phiên bản đang dùng của từng loại: "php" → "php-8.4.15"
    pub selected: BTreeMap<String, String>,
    pub start_all_on_launch: bool,
    pub start_minimized: bool,
    pub close_to_tray: bool,
    /// Thư mục www khác (để trống = <root>/www)
    pub document_root: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            web_server: WebServer::Nginx,
            database: Database::MariaDB,
            tld: "test".into(),
            auto_vhosts: true,
            ssl: true,
            http_port: 80,
            https_port: 443,
            mysql_port: 3306,
            mysql_root_password: String::new(),
            php_cgi_port: 9100,
            php_cgi_workers: 4,
            postgres: false,
            postgres_port: 5432,
            redis: false,
            redis_port: 6379,
            mailpit: true,
            mailpit_smtp_port: 1025,
            mailpit_ui_port: 8025,
            selected: BTreeMap::new(),
            start_all_on_launch: false,
            start_minimized: false,
            close_to_tray: true,
            document_root: None,
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        if !path.exists() {
            let c = Self::default();
            c.save(path)?;
            return Ok(c);
        }
        let text = std::fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let text = format!(
            "# Cấu hình Rustagon — có thể sửa tay, khởi động lại Rustagon để áp dụng\n{}",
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
        let c: Config = toml::from_str("web_server = \"frankenphp\"\nredis = true\n").unwrap();
        assert_eq!(c.web_server, WebServer::FrankenPHP);
        assert!(c.redis);
        assert_eq!(c.tld, "test");
        let s = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&s).unwrap();
        assert_eq!(back.web_server, WebServer::FrankenPHP);
    }
}
