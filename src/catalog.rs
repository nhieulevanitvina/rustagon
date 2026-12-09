//! Danh mục gói có thể tải (giống menu "Quick add" của Laragon).
//! Lần chạy đầu sẽ ghi ra `catalog.toml` — bạn có thể sửa/thêm phiên bản mà không cần build lại.

use anyhow::{Context, Result, anyhow, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Source {
    /// URL cố định.
    Url { url: String, version: String },
    /// Bản PHP mới nhất của một nhánh, lấy từ windows.php.net/downloads/releases/releases.json
    PhpRelease { minor: String },
    /// Asset trong release mới nhất trên GitHub (lọc theo regex tên file).
    GithubLatest { repo: String, asset: String },
    /// Đọc một trang web, lấy phiên bản bằng regex (nhóm 1), ráp vào `url` qua `{v}`.
    Scrape {
        page: String,
        pattern: String,
        url: String,
        /// "max" = chọn phiên bản lớn nhất, "first" = khớp đầu tiên, "second" = khớp thứ hai
        #[serde(default = "default_pick")]
        pick: String,
    },
    /// Node.js LTS mới nhất (nodejs.org/dist/index.json)
    NodeLts,
}

fn default_pick() -> String {
    "max".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    /// Mã duy nhất, dùng cho CLI: `rgn install php-8.4`
    pub id: String,
    /// Loại = tên thư mục trong bin/  (php, nginx, apache, frankenphp, mariadb, ...)
    pub kind: String,
    pub label: String,
    pub source: Source,
    /// Nếu là file đơn (composer.phar, adminer.php, cacert.pem): tên file đích
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub single_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Catalog {
    #[serde(rename = "package")]
    pub packages: Vec<Entry>,
}

/// Kết quả phân giải: URL thực tế để tải.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub url: String,
    pub version: String,
    pub sha256: Option<String>,
}

fn e(id: &str, kind: &str, label: &str, source: Source) -> Entry {
    Entry { id: id.into(), kind: kind.into(), label: label.into(), source, single_file: None, note: None }
}

impl Catalog {
    pub fn builtin() -> Self {
        let php = |minor: &str| {
            e(&format!("php-{minor}"), "php", &format!("PHP {minor} (NTS x64)"), Source::PhpRelease { minor: minor.into() })
        };
        let mariadb = |series: &str| {
            e(
                &format!("mariadb-{series}"),
                "mariadb",
                &format!("MariaDB {series}"),
                Source::Scrape {
                    page: "https://archive.mariadb.org/".into(),
                    pattern: format!(r"mariadb-({}\.\d+)/", regex::escape(series)),
                    url: "https://archive.mariadb.org/mariadb-{v}/winx64-packages/mariadb-{v}-winx64.zip".into(),
                    pick: "max".into(),
                },
            )
        };
        let mut packages = vec![
            php("8.5"),
            php("8.4"),
            php("8.3"),
            php("8.2"),
            php("8.1"),
            e("nginx-stable", "nginx", "Nginx (stable)", Source::Scrape {
                page: "https://nginx.org/en/download.html".into(),
                pattern: r"/download/nginx-(\d+\.\d+\.\d+)\.zip".into(),
                url: "https://nginx.org/download/nginx-{v}.zip".into(),
                pick: "second".into(),
            }),
            e("nginx-mainline", "nginx", "Nginx (mainline)", Source::Scrape {
                page: "https://nginx.org/en/download.html".into(),
                pattern: r"/download/nginx-(\d+\.\d+\.\d+)\.zip".into(),
                url: "https://nginx.org/download/nginx-{v}.zip".into(),
                pick: "first".into(),
            }),
            e("apache", "apache", "Apache 2.4 (Apache Lounge, Win64)", Source::Scrape {
                page: "https://www.apachelounge.com/download/".into(),
                pattern: r"(?i)/download/(VS\d+/binaries/httpd-[\d.]+-\d+-win64-VS\d+)\.zip".into(),
                url: "https://www.apachelounge.com/download/{v}.zip".into(),
                pick: "first".into(),
            }),
            e("frankenphp", "frankenphp", "FrankenPHP (Caddy + PHP nhúng, native Windows)", Source::GithubLatest {
                repo: "php/frankenphp".into(),
                asset: r"(?i)Win32-vs\d+-x64\.zip$".into(),
            }),
            mariadb("11.8"),
            mariadb("11.4"),
            mariadb("10.11"),
            e("mysql-8.4", "mysql", "MySQL 8.4 LTS", Source::Url {
                url: "https://cdn.mysql.com/archives/mysql-8.4/mysql-8.4.6-winx64.zip".into(),
                version: "8.4.6".into(),
            }),
            e("postgresql-17", "postgresql", "PostgreSQL 17 (EDB binaries)", Source::Url {
                url: "https://get.enterprisedb.com/postgresql/postgresql-17.6-1-windows-x64-binaries.zip".into(),
                version: "17.6".into(),
            }),
            e("redis", "redis", "Redis (bản build cho Windows)", Source::GithubLatest {
                repo: "redis-windows/redis-windows".into(),
                asset: r"(?i)windows.*x64.*\.zip$".into(),
            }),
            e("mailpit", "mailpit", "Mailpit (bắt email khi dev)", Source::GithubLatest {
                repo: "axllent/mailpit".into(),
                asset: r"^mailpit-windows-amd64\.zip$".into(),
            }),
            e("nodejs-lts", "nodejs", "Node.js LTS", Source::NodeLts),
            e("git", "git", "MinGit (Git tối giản)", Source::GithubLatest {
                repo: "git-for-windows/git".into(),
                asset: r"^MinGit-[\d.]+-64-bit\.zip$".into(),
            }),
            e("heidisql", "heidisql", "HeidiSQL portable (quản lý DB)", Source::GithubLatest {
                repo: "HeidiSQL/HeidiSQL".into(),
                asset: r"(?i)64.*portable.*\.zip$".into(),
            }),
        ];
        let mut single = |id: &str, kind: &str, label: &str, source: Source, file: &str| {
            let mut x = e(id, kind, label, source);
            x.single_file = Some(file.into());
            packages.push(x);
        };
        single("composer", "composer", "Composer (latest stable)", Source::Url {
            url: "https://getcomposer.org/download/latest-stable/composer.phar".into(),
            version: "latest".into(),
        }, "composer.phar");
        single("adminer", "adminer", "Adminer (quản lý DB qua web: http://localhost/adminer)", Source::GithubLatest {
            repo: "vrana/adminer".into(),
            asset: r"(?i)^adminer-[\d.]+(-en)?\.php$".into(),
        }, "index.php");
        single("cacert", "cacert", "CA bundle cho PHP/curl/composer (curl.se)", Source::Url {
            url: "https://curl.se/ca/cacert.pem".into(),
            version: "latest".into(),
        }, "cacert.pem");
        Catalog { packages }
    }

    /// Đọc catalog.toml; nếu chưa có thì ghi bản mặc định.
    pub fn load(path: &Path) -> Result<Self> {
        if path.exists() {
            let text = std::fs::read_to_string(path)?;
            let mut cat: Catalog = toml::from_str(&text).context("catalog.toml lỗi cú pháp")?;
            // Bổ sung gói mới của bản builtin mà file chưa có
            for b in Self::builtin().packages {
                if !cat.packages.iter().any(|p| p.id == b.id) {
                    cat.packages.push(b);
                }
            }
            Ok(cat)
        } else {
            let cat = Self::builtin();
            let text = format!(
                "# Danh mục gói Rustagon. Sửa URL/phiên bản tuỳ ý.\n# type: url | php_release | github_latest | scrape | node_lts\n\n{}",
                toml::to_string_pretty(&cat)?
            );
            std::fs::write(path, text)?;
            Ok(cat)
        }
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.packages.iter().find(|p| p.id == id)
    }
}

pub fn http() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Rustagon/0.1")
        .connect_timeout(std::time::Duration::from_secs(20))
        .timeout(None)
        .build()?)
}

fn get_text(url: &str) -> Result<String> {
    let r = http()?.get(url).send().with_context(|| format!("Không kết nối được {url}"))?;
    if !r.status().is_success() {
        bail!("{url} trả về HTTP {}", r.status());
    }
    Ok(r.text()?)
}

/// So sánh phiên bản dạng 1.2.10 > 1.2.9
pub fn version_key(v: &str) -> Vec<u64> {
    v.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap_or(0))
        .collect()
}

pub fn pick_version(text: &str, pattern: &str, pick: &str) -> Result<String> {
    let re = Regex::new(pattern)?;
    let found: Vec<String> = re
        .captures_iter(text)
        .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
        .collect();
    let mut uniq: Vec<String> = Vec::new();
    for f in found {
        if !uniq.contains(&f) {
            uniq.push(f);
        }
    }
    match pick {
        "first" => uniq.first().cloned(),
        "second" => uniq.get(1).or(uniq.first()).cloned(),
        _ => uniq.into_iter().max_by(|a, b| version_key(a).cmp(&version_key(b))),
    }
    .ok_or_else(|| anyhow!("Không tìm thấy phiên bản khớp mẫu {pattern}"))
}

pub fn resolve(entry: &Entry) -> Result<Resolved> {
    match &entry.source {
        Source::Url { url, version } => Ok(Resolved { url: url.clone(), version: version.clone(), sha256: None }),
        Source::PhpRelease { minor } => {
            let json: serde_json::Value =
                serde_json::from_str(&get_text("https://windows.php.net/downloads/releases/releases.json")?)?;
            resolve_php_json(&json, minor)
        }
        Source::GithubLatest { repo, asset } => {
            let url = format!("https://api.github.com/repos/{repo}/releases/latest");
            let json: serde_json::Value = serde_json::from_str(&get_text(&url)?)?;
            let re = Regex::new(asset)?;
            let tag = json["tag_name"].as_str().unwrap_or("latest").trim_start_matches('v').to_string();
            let assets = json["assets"].as_array().ok_or_else(|| anyhow!("Release của {repo} không có assets"))?;
            for a in assets {
                let name = a["name"].as_str().unwrap_or_default();
                if re.is_match(name) {
                    return Ok(Resolved {
                        url: a["browser_download_url"].as_str().unwrap_or_default().to_string(),
                        version: tag,
                        sha256: a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_string),
                    });
                }
            }
            bail!("Không có file nào khớp {asset} trong release mới nhất của {repo}")
        }
        Source::Scrape { page, pattern, url, pick } => {
            let v = pick_version(&get_text(page)?, pattern, pick)?;
            Ok(Resolved { url: url.replace("{v}", &v), version: clean_version(&v), sha256: None })
        }
        Source::NodeLts => {
            let json: serde_json::Value = serde_json::from_str(&get_text("https://nodejs.org/dist/index.json")?)?;
            let rel = json
                .as_array()
                .and_then(|a| a.iter().find(|r| r["lts"].is_string()))
                .ok_or_else(|| anyhow!("Không tìm thấy Node LTS"))?;
            let v = rel["version"].as_str().unwrap_or_default();
            Ok(Resolved {
                url: format!("https://nodejs.org/dist/{v}/node-{v}-win-x64.zip"),
                version: v.trim_start_matches('v').to_string(),
                sha256: None,
            })
        }
    }
}

fn clean_version(v: &str) -> String {
    // "httpd-2.4.65-250724-win64-VS17" → "2.4.65"
    Regex::new(r"\d+\.\d+(\.\d+)?")
        .ok()
        .and_then(|re| re.find(v).map(|m| m.as_str().to_string()))
        .unwrap_or_else(|| v.to_string())
}

pub fn resolve_php_json(json: &serde_json::Value, minor: &str) -> Result<Resolved> {
    let rel = json.get(minor).ok_or_else(|| anyhow!("windows.php.net không còn bản PHP {minor} (có thể đã hết hỗ trợ — dùng type=url với link trong /archives/)"))?;
    let version = rel["version"].as_str().unwrap_or(minor).to_string();
    let obj = rel.as_object().ok_or_else(|| anyhow!("releases.json sai định dạng"))?;
    let (_, build) = obj
        .iter()
        .find(|(k, _)| k.starts_with("nts-") && k.ends_with("-x64"))
        .ok_or_else(|| anyhow!("Không có bản NTS x64 cho PHP {minor}"))?;
    let path = build["zip"]["path"].as_str().ok_or_else(|| anyhow!("Thiếu zip.path"))?;
    Ok(Resolved {
        url: format!("https://windows.php.net/downloads/releases/{path}"),
        version,
        sha256: build["zip"]["sha256"].as_str().map(str::to_string),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn php_json() {
        let j: serde_json::Value = serde_json::from_str(
            r#"{"8.4":{"version":"8.4.15","ts-vs17-x64":{"zip":{"path":"php-8.4.15-Win32-vs17-x64.zip"}},
               "nts-vs17-x64":{"zip":{"path":"php-8.4.15-nts-Win32-vs17-x64.zip","sha256":"ab"}}}}"#,
        )
        .unwrap();
        let r = resolve_php_json(&j, "8.4").unwrap();
        assert_eq!(r.version, "8.4.15");
        assert!(r.url.ends_with("php-8.4.15-nts-Win32-vs17-x64.zip"));
        assert_eq!(r.sha256.as_deref(), Some("ab"));
    }

    #[test]
    fn scrape_pick() {
        let html = "/download/nginx-1.29.3.zip ... /download/nginx-1.28.0.zip ... /download/nginx-1.26.3.zip";
        let p = r"/download/nginx-(\d+\.\d+\.\d+)\.zip";
        assert_eq!(pick_version(html, p, "first").unwrap(), "1.29.3");
        assert_eq!(pick_version(html, p, "second").unwrap(), "1.28.0");
        let idx = "mariadb-11.4.2/ mariadb-11.4.10/ mariadb-11.4.9/";
        assert_eq!(pick_version(idx, r"mariadb-(11\.4\.\d+)/", "max").unwrap(), "11.4.10");
        assert_eq!(clean_version("httpd-2.4.65-250724-win64-VS17"), "2.4.65");
        let al = r#"<a href="/download/VS18/binaries/httpd-2.4.71-261112-Win64-VS18.zip">"#;
        let v = pick_version(al, r"(?i)/download/(VS\d+/binaries/httpd-[\d.]+-\d+-win64-VS\d+)\.zip", "first").unwrap();
        assert_eq!(v, "VS18/binaries/httpd-2.4.71-261112-Win64-VS18");
        assert_eq!(clean_version(&v), "2.4.71");
    }

    #[test]
    fn builtin_serializes() {
        let c = Catalog::builtin();
        let s = toml::to_string_pretty(&c).unwrap();
        let back: Catalog = toml::from_str(&s).unwrap();
        assert_eq!(back.packages.len(), c.packages.len());
        assert!(back.get("frankenphp").is_some());
    }
}
