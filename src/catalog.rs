//! Downloadable package catalog (like Laragon's "Quick add" menu).
//! The first run writes `catalog.toml` - edit it to add versions/URLs without rebuilding.

use anyhow::{Context, Result, anyhow, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Source {
    /// Fixed URL.
    Url { url: String, version: String },
    /// Latest PHP release of a branch, from windows.php.net/downloads/releases/releases.json
    PhpRelease { minor: String },
    /// Asset of the latest GitHub release (matched by file-name regex).
    GithubLatest { repo: String, asset: String },
    /// Scrape a web page for a version (regex group 1) and insert it into `url` via `{v}`.
    Scrape {
        page: String,
        pattern: String,
        url: String,
        /// "max" = highest version, "first" = first match, "second" = second match
        #[serde(default = "default_pick")]
        pick: String,
    },
    /// Latest Node.js LTS (nodejs.org/dist/index.json)
    NodeLts,
    /// Latest stable Go release (go.dev/dl/?mode=json)
    GoLatest,
    /// Newest patch of a Python minor (e.g. "3.13") from astral-sh/python-build-standalone:
    /// a complete, relocatable CPython (pip, venv, tkinter) - unzip and run.
    PythonStandalone { minor: String },
}

fn default_pick() -> String {
    "max".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    /// Unique id, used by the CLI: `rgn install php-8.4`
    pub id: String,
    /// Kind = folder name under bin/  (php, nginx, frankenphp, mariadb, ...)
    pub kind: String,
    pub label: String,
    pub source: Source,
    /// For single-file packages (composer.phar, adminer.php, cacert.pem): target file name
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub single_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Catalog {
    #[serde(rename = "package", default)]
    pub packages: Vec<Entry>,
}

/// Resolved download.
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
            e(&format!("php-{minor}"), "php", &format!("PHP {minor} (x64)"), Source::PhpRelease { minor: minor.into() })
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
        // EDB publishes Windows zip binaries; the download page lists "<ver>-<build>" in its checksum links
        let pg = |major: &str| {
            e(
                &format!("postgresql-{major}"),
                "postgresql",
                &format!("PostgreSQL {major} (EDB binaries)"),
                Source::Scrape {
                    page: "https://www.enterprisedb.com/download-postgresql-binaries".into(),
                    pattern: format!(r"postgresql-({}\.\d+-\d+)-windows-x64-binaries\.zip", regex::escape(major)),
                    url: "https://get.enterprisedb.com/postgresql/postgresql-{v}-windows-x64-binaries.zip".into(),
                    pick: "max".into(),
                },
            )
        };
        let python = |minor: &str| {
            e(&format!("python-{minor}"), "python", &format!("Python {minor}"), Source::PythonStandalone { minor: minor.into() })
        };
        let mut packages = vec![
            php("8.6"),
            php("8.5"),
            php("8.4"),
            php("8.3"),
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
            e("frankenphp", "frankenphp", "FrankenPHP (Caddy + embedded PHP, native Windows)", Source::GithubLatest {
                repo: "php/frankenphp".into(),
                // official name: frankenphp-windows-x86_64.zip (older builds: ...-Win32-vs17-x64.zip)
                asset: FRANKENPHP_ASSET.into(),
            }),
            mariadb("11.8"),
            mariadb("11.4"),
            mariadb("10.11"),
            pg("19"),
            pg("18"),
            pg("17"),
            pg("16"),
            e("redis", "redis", "Redis (Windows build)", Source::GithubLatest {
                repo: "redis-windows/redis-windows".into(),
                asset: REDIS_ASSET.into(),
            }),
            e("mailpit", "mailpit", "Mailpit (local mail catcher)", Source::GithubLatest {
                repo: "axllent/mailpit".into(),
                asset: r"^mailpit-windows-amd64\.zip$".into(),
            }),
            e("nodejs-lts", "nodejs", "Node.js LTS", Source::NodeLts),
            e("go", "go", "Go (latest stable)", Source::GoLatest),
            python("3.14"),
            python("3.13"),
            e("uv", "uv", "uv (fast Python package & venv manager)", Source::GithubLatest {
                repo: "astral-sh/uv".into(),
                asset: r"^uv-x86_64-pc-windows-msvc\.zip$".into(),
            }),
            e("git", "git", "MinGit (minimal Git)", Source::GithubLatest {
                repo: "git-for-windows/git".into(),
                asset: r"^MinGit-[\d.]+-64-bit\.zip$".into(),
            }),
            e("heidisql", "heidisql", "HeidiSQL portable (database GUI)", Source::GithubLatest {
                repo: "HeidiSQL/HeidiSQL".into(),
                asset: r"(?i)64.*portable.*\.zip$".into(),
            }),
            e("dbeaver", "dbeaver", "DBeaver CE (database GUI, Java included)", Source::GithubLatest {
                repo: "dbeaver/dbeaver".into(),
                asset: r"(?i)^dbeaver-ce-[\d.]+-(windows-x86_64|win32\.win32\.x86_64)\.zip$".into(),
            }),
        ];
        // pgAdmin has no portable zip: Rustagon runs its installer silently in per-user mode
        // into bin\pgadmin\<version> and removes its Windows registration (see core.rs)
        let mut pga = e("pgadmin", "pgadmin", "pgAdmin 4 (PostgreSQL GUI, portable)", Source::Scrape {
            page: "https://ftp.postgresql.org/pub/pgadmin/pgadmin4/".into(),
            pattern: r#"href="v(\d+\.\d+)/""#.into(),
            url: "https://ftp.postgresql.org/pub/pgadmin/pgadmin4/v{v}/windows/pgadmin4-{v}-x64.exe".into(),
            pick: "max".into(),
        });
        pga.single_file = Some(PGADMIN_SETUP.into());
        packages.push(pga);
        let mut single = |id: &str, kind: &str, label: &str, source: Source, file: &str| {
            let mut x = e(id, kind, label, source);
            x.single_file = Some(file.into());
            packages.push(x);
        };
        single("composer", "composer", "Composer (latest stable)", Source::Url {
            url: "https://getcomposer.org/download/latest-stable/composer.phar".into(),
            version: "latest".into(),
        }, "composer.phar");
        single("adminer", "adminer", "Adminer (web DB manager: http://localhost/adminer)", Source::GithubLatest {
            repo: "vrana/adminer".into(),
            asset: r"(?i)^adminer-[\d.]+(-en)?\.php$".into(),
        }, "index.php");
        single("cacert", "cacert", "CA bundle for PHP/curl/composer (curl.se)", Source::Url {
            url: "https://curl.se/ca/cacert.pem".into(),
            version: "latest".into(),
        }, "cacert.pem");
        Catalog { packages }
    }

    /// Built-in packages merged with the user's `catalog.toml` (user entries win on the same id).
    pub fn load(path: &Path) -> Result<Self> {
        let mut cat = Self::builtin();
        for e in read_user(path)? {
            cat.upsert(e);
        }
        Ok(cat)
    }

    /// Add/replace one entry in the user's catalog.toml.
    /// Quick list for PHP: the 4 newest branches offered online (e.g. 8.6, 8.5, 8.4, 8.3).
    pub fn add_php_minors(&mut self, minors: &[String]) {
        let entries: Vec<Entry> = minors
            .iter()
            .take(QUICK_PHP)
            .map(|m| e(&format!("php-{m}"), "php", &format!("PHP {m} (x64)"), Source::PhpRelease { minor: m.clone() }))
            .collect();
        if !entries.is_empty() {
            self.replace_builtin_kind("php", entries);
        }
    }

    /// Replace the built-in entries of a kind (keeps their position and any user entries).
    pub fn replace_builtin_kind(&mut self, kind: &str, entries: Vec<Entry>) {
        let builtin: Vec<String> = Self::builtin().packages.iter().filter(|p| p.kind == kind).map(|p| p.id.clone()).collect();
        let pos = self.packages.iter().position(|p| p.kind == kind).unwrap_or(self.packages.len());
        self.packages.retain(|p| !(p.kind == kind && (builtin.contains(&p.id) || p.note.as_deref() == Some(ONLINE))));
        let pos = pos.min(self.packages.len());
        for (i, mut x) in entries.into_iter().enumerate() {
            if self.get(&x.id).is_none() {
                x.note = Some(ONLINE.into());
                self.packages.insert(pos + i, x);
            }
        }
    }

    /// First entry of a kind: `rgn install redis` = newest listed Redis.
    pub fn first_of_kind(&self, kind: &str) -> Option<&Entry> {
        self.packages.iter().find(|p| p.kind == kind)
    }

    pub fn save_user_entry(path: &Path, entry: Entry) -> Result<()> {
        let mut user = Catalog { packages: read_user(path)? };
        user.upsert(entry);
        std::fs::write(path, format!("{USER_HEADER}{}", toml::to_string_pretty(&user)?))?;
        Ok(())
    }

    /// Add or replace an entry (used by Quick add with "save").
    pub fn upsert(&mut self, entry: Entry) {
        match self.packages.iter_mut().find(|p| p.id == entry.id) {
            Some(p) => *p = entry,
            None => self.packages.push(entry),
        }
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.packages.iter().find(|p| p.id == id)
    }
}

/// File name the pgAdmin installer is saved as before it is unpacked
pub const PGADMIN_SETUP: &str = "pgadmin4-setup.exe";

/// How many versions the quick lists show
const QUICK_PHP: usize = 4;
const ONLINE: &str = "online";
const FRANKENPHP_ASSET: &str = r"(?i)^frankenphp-windows-x86_64\.zip$|windows.*x86_64.*\.zip$|Win32-vs\d+-x64\.zip$";
/// Standalone Redis zips only (not the "-with-Service" variants)
const REDIS_ASSET: &str = r"(?i)^Redis-[\d.]+-Windows-x64-(msys2|cygwin)\.zip$";

/// Recent (non-prerelease) GitHub releases that have a matching asset, newest first.
pub fn github_recent(repo: &str, asset: &str, count: usize, kind: &str, label: &str) -> Result<Vec<Entry>> {
    let json: serde_json::Value =
        serde_json::from_str(&get_text(&format!("https://api.github.com/repos/{repo}/releases?per_page=30"))?)?;
    let re = Regex::new(asset)?;
    // "PHP 8.5" in the release notes - not "FrankenPHP v1.14"
    let php = Regex::new(r"(?:^|[^A-Za-z])PHP\s+v?([789]\.\d+)")?;
    let mut out = vec![];
    for rel in json.as_array().cloned().unwrap_or_default() {
        if rel["prerelease"].as_bool() == Some(true) || rel["draft"].as_bool() == Some(true) {
            continue;
        }
        let assets = rel["assets"].as_array().cloned().unwrap_or_default();
        // prefer the first pattern alternative's order: msys2 before cygwin etc.
        let mut found: Vec<&serde_json::Value> = assets.iter().filter(|a| re.is_match(a["name"].as_str().unwrap_or(""))).collect();
        found.sort_by_key(|a| !a["name"].as_str().unwrap_or("").to_lowercase().contains("msys2"));
        let Some(a) = found.first() else { continue };
        let ver = rel["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_string();
        let mut lbl = format!("{label} {ver}");
        if kind == "frankenphp" {
            // notes also mention older PHP versions (fixes, minimums): the newest one is the
            // embedded PHP (the Dashboard shows the exact version from `frankenphp version`)
            let body = rel["body"].as_str().unwrap_or("");
            if let Some(v) = php.captures_iter(body).map(|m| m[1].to_string()).max_by(|a, b| version_key(a).cmp(&version_key(b))) {
                lbl.push_str(&format!(" (PHP {v})"));
            }
        }
        out.push(Entry {
            id: format!("{kind}-{ver}"),
            kind: kind.into(),
            label: lbl,
            source: Source::Url { url: a["browser_download_url"].as_str().unwrap_or("").into(), version: ver },
            single_file: None,
            note: None,
        });
        if out.len() >= count {
            break;
        }
    }
    Ok(out)
}

/// The newest stable Go releases (go.dev lists the current and the previous minor).
pub fn go_recent(count: usize) -> Result<Vec<Entry>> {
    let json: serde_json::Value = serde_json::from_str(&get_text("https://go.dev/dl/?mode=json")?)?;
    let mut out = vec![];
    for rel in json.as_array().cloned().unwrap_or_default().iter().filter(|r| r["stable"].as_bool() == Some(true)) {
        let one = serde_json::Value::Array(vec![rel.clone()]);
        if let Ok(r) = resolve_go_json(&one) {
            out.push(Entry {
                id: format!("go-{}", r.version),
                kind: "go".into(),
                label: format!("Go {}", r.version),
                source: Source::Url { url: r.url, version: r.version },
                single_file: None,
                note: None,
            });
        }
        if out.len() >= count {
            break;
        }
    }
    Ok(out)
}

/// Newest release of the most recent Node.js LTS lines (one per major).
pub fn node_recent(count: usize) -> Result<Vec<Entry>> {
    let json: serde_json::Value = serde_json::from_str(&get_text("https://nodejs.org/dist/index.json")?)?;
    let mut seen: Vec<String> = vec![];
    let mut out = vec![];
    for rel in json.as_array().cloned().unwrap_or_default().iter().filter(|r| r["lts"].is_string()) {
        let v = rel["version"].as_str().unwrap_or("").to_string();
        let major = v.trim_start_matches('v').split('.').next().unwrap_or("").to_string();
        if seen.contains(&major) {
            continue;
        }
        seen.push(major);
        let ver = v.trim_start_matches('v').to_string();
        out.push(Entry {
            id: format!("nodejs-{ver}"),
            kind: "nodejs".into(),
            label: format!("Node.js {ver} LTS ({})", rel["lts"].as_str().unwrap_or("")),
            source: Source::Url { url: format!("https://nodejs.org/dist/{v}/node-{v}-win-x64.zip"), version: ver },
            single_file: None,
            note: None,
        });
        if out.len() >= count {
            break;
        }
    }
    Ok(out)
}

const USER_HEADER: &str = r#"# rustagon-catalog: v2
# Your own packages (Quick add). Built-in packages are always available;
# an entry here with the same id replaces the built-in one.
#
# Source types: url | php_release | github_latest | scrape | node_lts | go_latest | python_standalone
# Example - an old PHP from the archive:
#
# [[package]]
# id = "php-7.4"
# kind = "php"
# label = "PHP 7.4 (archive)"
# source = { type = "url", url = "https://windows.php.net/downloads/releases/archives/php-7.4.33-nts-Win32-vc15-x64.zip", version = "7.4.33" }

"#;

/// Read the user's catalog.toml (creating it with examples if missing). Files written by
/// Rustagon < 0.3 held a full copy of the built-ins; they are moved to catalog.old.toml.
fn read_user(path: &Path) -> Result<Vec<Entry>> {
    if !path.exists() {
        std::fs::write(path, USER_HEADER)?;
        return Ok(vec![]);
    }
    let text = std::fs::read_to_string(path)?;
    if !text.starts_with("# rustagon-catalog: v2") {
        let old = path.with_file_name("catalog.old.toml");
        std::fs::rename(path, &old)?;
        std::fs::write(path, USER_HEADER)?;
        crate::info!("Old catalog.toml moved to {} (built-ins are now kept in the app)", old.display());
        return Ok(vec![]);
    }
    let c: Catalog = toml::from_str(&text).context("catalog.toml has a syntax error")?;
    Ok(c.packages)
}

pub fn http() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Rustagon/0.1")
        .connect_timeout(std::time::Duration::from_secs(20))
        .timeout(None)
        .build()?)
}

fn get_text(url: &str) -> Result<String> {
    let mut req = http()?.get(url);
    // optional token (CI, or users who hit GitHub's 60 requests/hour limit)
    if url.starts_with("https://api.github.com/") {
        if let Ok(t) = std::env::var("GITHUB_TOKEN") {
            if !t.trim().is_empty() {
                req = req.bearer_auth(t.trim());
            }
        }
    }
    let r = req.send().with_context(|| format!("Cannot connect to {url}"))?;
    if !r.status().is_success() {
        bail!("{url} returned HTTP {}", r.status());
    }
    Ok(r.text()?)
}

/// Version ordering: 1.2.10 > 1.2.9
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
    .ok_or_else(|| anyhow!("No version matching {pattern}"))
}

pub fn resolve(entry: &Entry) -> Result<Resolved> {
    match &entry.source {
        Source::Url { url, version } => Ok(Resolved { url: url.clone(), version: version.clone(), sha256: None }),
        Source::PhpRelease { minor } => {
            let (json, base) = php_releases()?;
            let mut r = resolve_php_json(&json, minor)?;
            r.url = format!("{base}{}", r.url.trim_start_matches("https://windows.php.net/downloads/releases/"));
            Ok(r)
        }
        Source::GithubLatest { repo, asset } => {
            let url = format!("https://api.github.com/repos/{repo}/releases/latest");
            let json: serde_json::Value = serde_json::from_str(&get_text(&url)?)?;
            let re = Regex::new(asset)?;
            let tag = json["tag_name"].as_str().unwrap_or("latest").trim_start_matches('v').to_string();
            let assets = json["assets"].as_array().ok_or_else(|| anyhow!("Release of {repo} has no assets"))?;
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
            bail!("No asset matching {asset} in the latest release of {repo}")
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
                .ok_or_else(|| anyhow!("Node LTS not found"))?;
            let v = rel["version"].as_str().unwrap_or_default();
            Ok(Resolved {
                url: format!("https://nodejs.org/dist/{v}/node-{v}-win-x64.zip"),
                version: v.trim_start_matches('v').to_string(),
                sha256: None,
            })
        }
        Source::GoLatest => {
            let json: serde_json::Value = serde_json::from_str(&get_text("https://go.dev/dl/?mode=json")?)?;
            resolve_go_json(&json)
        }
        Source::PythonStandalone { minor } => resolve_python_json(&python_release()?, minor),
    }
}

const PYTHON_REPO: &str = "astral-sh/python-build-standalone";

/// The latest python-build-standalone release (one release holds every Python version).
fn python_release() -> Result<serde_json::Value> {
    Ok(serde_json::from_str(&get_text(&format!("https://api.github.com/repos/{PYTHON_REPO}/releases/latest"))?)?)
}

/// (version, url, sha256) of the Windows x64 "install_only" builds (not stripped, not freethreaded)
fn python_assets(json: &serde_json::Value) -> Vec<(String, String, Option<String>)> {
    let re = Regex::new(r"^cpython-(\d+\.\d+\.\d+)\+\d+-x86_64-pc-windows-msvc-install_only\.tar\.gz$").unwrap();
    json["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    let v = re.captures(x["name"].as_str()?)?.get(1)?.as_str().to_string();
                    let sha = x["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_string);
                    Some((v, x["browser_download_url"].as_str()?.to_string(), sha))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn resolve_python_json(json: &serde_json::Value, minor: &str) -> Result<Resolved> {
    python_assets(json)
        .into_iter()
        .filter(|(v, _, _)| v.starts_with(&format!("{minor}.")))
        .max_by(|a, b| version_key(&a.0).cmp(&version_key(&b.0)))
        .map(|(version, url, sha256)| Resolved { url, version, sha256 })
        .ok_or_else(|| anyhow!("No Windows x64 build of Python {minor} in the latest {PYTHON_REPO} release"))
}

/// Quick list: the newest Python minors (e.g. 3.14, 3.13).
pub fn python_recent(count: usize) -> Result<Vec<Entry>> {
    let json = python_release()?;
    let mut minors: Vec<String> = vec![];
    let mut all: Vec<String> = python_assets(&json).into_iter().map(|a| a.0).collect();
    all.sort_by(|a, b| version_key(b).cmp(&version_key(a)));
    for v in all {
        let m = v.rsplitn(2, '.').nth(1).unwrap_or(&v).to_string();
        if !minors.contains(&m) {
            minors.push(m);
        }
    }
    Ok(minors
        .into_iter()
        .take(count)
        .map(|m| e(&format!("python-{m}"), "python", &format!("Python {m}"), Source::PythonStandalone { minor: m }))
        .collect())
}

fn clean_version(v: &str) -> String {
    // "httpd-2.4.65-250724-win64-VS17" -> "2.4.65"
    Regex::new(r"\d+\.\d+(\.\d+)?")
        .ok()
        .and_then(|re| re.find(v).map(|m| m.as_str().to_string()))
        .unwrap_or_else(|| v.to_string())
}

/// PHP's Windows release index; windows.php.net first, the php.net mirror as fallback.
const PHP_RELEASE_BASES: [&str; 2] =
    ["https://windows.php.net/downloads/releases/", "https://www.php.net/~windows/releases/"];

pub fn php_releases() -> Result<(serde_json::Value, &'static str)> {
    let mut last = anyhow!("no source");
    for base in PHP_RELEASE_BASES {
        match get_text(&format!("{base}releases.json")).and_then(|t| Ok(serde_json::from_str(&t)?)) {
            Ok(j) => return Ok((j, base)),
            Err(e) => last = e,
        }
    }
    Err(last.context("Cannot read the PHP release list"))
}

/// PHP branches currently offered for Windows (e.g. ["8.6", "8.5", ...]), newest first.
pub fn online_php_minors() -> Result<Vec<String>> {
    let (json, _) = php_releases()?;
    let mut v: Vec<String> = json.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    v.sort_by(|a, b| version_key(b).cmp(&version_key(a)));
    Ok(v)
}

pub fn resolve_php_json(json: &serde_json::Value, minor: &str) -> Result<Resolved> {
    let rel = json.get(minor).ok_or_else(|| anyhow!("windows.php.net no longer lists PHP {minor} (probably end-of-life - use type=url with a link from /archives/)"))?;
    let version = rel["version"].as_str().unwrap_or(minor).to_string();
    let obj = rel.as_object().ok_or_else(|| anyhow!("Unexpected releases.json format"))?;
    // NTS is the right build for php-cgi; fall back to Thread Safe (also works) if only that exists
    let (_, build) = obj
        .iter()
        .find(|(k, _)| k.starts_with("nts-") && k.ends_with("-x64"))
        .or_else(|| obj.iter().find(|(k, _)| k.starts_with("ts-") && k.ends_with("-x64")))
        .ok_or_else(|| anyhow!("No x64 build for PHP {minor}"))?;
    let path = build["zip"]["path"].as_str().ok_or_else(|| anyhow!("Missing zip.path"))?;
    Ok(Resolved {
        url: format!("https://windows.php.net/downloads/releases/{path}"),
        version,
        sha256: build["zip"]["sha256"].as_str().map(str::to_string),
    })
}

/// Pick the Windows amd64 zip of the first stable release in go.dev's JSON.
pub fn resolve_go_json(json: &serde_json::Value) -> Result<Resolved> {
    let rel = json
        .as_array()
        .and_then(|a| a.iter().find(|r| r["stable"].as_bool() == Some(true)))
        .ok_or_else(|| anyhow!("No stable Go release found"))?;
    let file = rel["files"]
        .as_array()
        .and_then(|f| {
            f.iter().find(|x| x["os"] == "windows" && x["arch"] == "amd64" && x["kind"] == "archive")
        })
        .ok_or_else(|| anyhow!("No Windows amd64 zip in the latest Go release"))?;
    let name = file["filename"].as_str().unwrap_or_default();
    Ok(Resolved {
        url: format!("https://go.dev/dl/{name}"),
        version: rel["version"].as_str().unwrap_or("go").trim_start_matches("go").to_string(),
        sha256: file["sha256"].as_str().map(str::to_string),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn go_json() {
        let j: serde_json::Value = serde_json::from_str(
            r#"[{"version":"go1.25.5","stable":true,"files":[
                {"filename":"go1.25.5.src.tar.gz","os":"","arch":"","kind":"source","sha256":"x"},
                {"filename":"go1.25.5.windows-amd64.msi","os":"windows","arch":"amd64","kind":"installer","sha256":"y"},
                {"filename":"go1.25.5.windows-amd64.zip","os":"windows","arch":"amd64","kind":"archive","sha256":"z"}]}]"#,
        )
        .unwrap();
        let r = resolve_go_json(&j).unwrap();
        assert_eq!(r.url, "https://go.dev/dl/go1.25.5.windows-amd64.zip");
        assert_eq!(r.version, "1.25.5");
        assert_eq!(r.sha256.as_deref(), Some("z"));
    }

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
        let edb = r#"href="https://get.enterprisedb.com/postgresql/postgresql-19.0-3-windows-x64-binaries.zip.sha256" postgresql-18.7-1-windows-x64-binaries.zip"#;
        assert_eq!(pick_version(edb, r"postgresql-(19\.\d+-\d+)-windows-x64-binaries\.zip", "max").unwrap(), "19.0-3");
        assert_eq!(clean_version("19.0-3"), "19.0");
        let idx = "mariadb-11.4.2/ mariadb-11.4.10/ mariadb-11.4.9/";
        assert_eq!(pick_version(idx, r"mariadb-(11\.4\.\d+)/", "max").unwrap(), "11.4.10");
        assert_eq!(clean_version("httpd-2.4.65-250724-win64-VS17"), "2.4.65");
        let al = r#"<a href="/download/VS18/binaries/httpd-2.4.71-261112-Win64-VS18.zip">"#;
        let v = pick_version(al, r"(?i)/download/(VS\d+/binaries/httpd-[\d.]+-\d+-win64-VS\d+)\.zip", "first").unwrap();
        assert_eq!(v, "VS18/binaries/httpd-2.4.71-261112-Win64-VS18");
        assert_eq!(clean_version(&v), "2.4.71");
    }

    #[test]
    fn python_json() {
        let j: serde_json::Value = serde_json::from_str(
            r#"{"assets":[
              {"name":"cpython-3.13.15+20260924-x86_64-pc-windows-msvc-install_only.tar.gz","browser_download_url":"u13","digest":"sha256:aa"},
              {"name":"cpython-3.13.15+20260924-x86_64-pc-windows-msvc-install_only_stripped.tar.gz","browser_download_url":"s"},
              {"name":"cpython-3.13.15+20260924-x86_64-pc-windows-msvc-freethreaded-install_only.tar.gz","browser_download_url":"f"},
              {"name":"cpython-3.14.7+20260924-x86_64-pc-windows-msvc-install_only.tar.gz","browser_download_url":"u14"},
              {"name":"cpython-3.14.7+20260924-x86_64-unknown-linux-gnu-install_only.tar.gz","browser_download_url":"l"},
              {"name":"cpython-3.15.0a2+20260924-x86_64-pc-windows-msvc-install_only.tar.gz","browser_download_url":"a"}]}"#,
        )
        .unwrap();
        let r = resolve_python_json(&j, "3.13").unwrap();
        assert_eq!((r.url.as_str(), r.version.as_str(), r.sha256.as_deref()), ("u13", "3.13.15", Some("aa")));
        assert_eq!(resolve_python_json(&j, "3.14").unwrap().url, "u14");
        assert!(resolve_python_json(&j, "3.15").is_err()); // alphas are ignored
    }

    #[test]
    fn builtin_serializes() {
        let c = Catalog::builtin();
        let s = toml::to_string_pretty(&c).unwrap();
        let back: Catalog = toml::from_str(&s).unwrap();
        assert_eq!(back.packages.len(), c.packages.len());
        assert!(back.get("frankenphp").is_some());
    }

    #[test]
    fn quick_lists() {
        let mut c = Catalog::builtin();
        assert!(c.packages.iter().all(|p| p.kind != "apache" && p.kind != "mysql"));
        c.add_php_minors(&["8.7".into(), "8.6".into(), "8.5".into(), "8.4".into(), "8.3".into()]);
        let php: Vec<&str> = c.packages.iter().filter(|p| p.kind == "php").map(|p| p.id.as_str()).collect();
        assert_eq!(php, ["php-8.7", "php-8.6", "php-8.5", "php-8.4"]);
        let r = |v: &str| Entry {
            id: format!("redis-{v}"),
            kind: "redis".into(),
            label: v.into(),
            source: Source::Url { url: String::new(), version: v.into() },
            single_file: None,
            note: None,
        };
        c.replace_builtin_kind("redis", vec![r("8.2.1"), r("8.0.3")]);
        let ids: Vec<&str> = c.packages.iter().filter(|p| p.kind == "redis").map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["redis-8.2.1", "redis-8.0.3"]);
        assert_eq!(c.first_of_kind("redis").unwrap().id, "redis-8.2.1");
        c.replace_builtin_kind("redis", vec![r("8.4.0")]); // a later refresh replaces the online ones
        assert_eq!(c.packages.iter().filter(|p| p.kind == "redis").count(), 1);
    }

    #[test]
    fn user_catalog_overrides() {
        let dir = std::env::temp_dir().join(format!("rgn-cat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("catalog.toml");
        let _ = std::fs::remove_file(&p);
        let n = Catalog::load(&p).unwrap().packages.len();
        assert!(std::fs::read_to_string(&p).unwrap().starts_with("# rustagon-catalog: v2"));
        let mut x = Catalog::builtin().get("postgresql-17").unwrap().clone();
        x.label = "PG17 custom".into();
        Catalog::save_user_entry(&p, x).unwrap();
        let mut y = Catalog::builtin().get("composer").unwrap().clone();
        y.id = "php-7.4".into();
        Catalog::save_user_entry(&p, y).unwrap();
        let c = Catalog::load(&p).unwrap();
        assert_eq!(c.packages.len(), n + 1);
        assert_eq!(c.get("postgresql-17").unwrap().label, "PG17 custom");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
