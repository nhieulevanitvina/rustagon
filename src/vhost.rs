//! Auto virtual hosts (like Laragon's "Auto Virtual Hosts"):
//! each folder in www/ -> <name>.test; generates Nginx / Apache / FrankenPHP (Caddyfile) config,
//! updates the hosts file and the SSL certificate.

use crate::config::WebServer;
use crate::core::Core;
use crate::paths::fwd;
use anyhow::Result;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Site {
    pub name: String,
    pub domain: String,
    pub dir: PathBuf,
    pub root: PathBuf,
    /// Set for app sites (Go, or anything with a `.rustagon.toml` `cmd`):
    /// Rustagon runs the command and reverse-proxies the domain to `port`.
    pub app: Option<App>,
    /// false = no generated vhost (you write your own in etc/<server>/sites/)
    pub auto: bool,
    /// Extra domains from .rustagon.toml `domains = [...]`: added to hosts + SSL,
    /// and served as aliases when `auto` is on.
    pub aliases: Vec<String>,
}

impl Site {
    /// Names for the generated vhost: domain, *.domain, aliases
    pub fn server_names(&self) -> Vec<String> {
        let mut v = vec![self.domain.clone(), format!("*.{}", self.domain)];
        v.extend(self.aliases.iter().cloned());
        v
    }

    /// Domains to put in the hosts file / SSL certificate for this site.
    pub fn hosted_domains(&self) -> Vec<String> {
        let mut v = vec![];
        if self.auto {
            v.push(self.domain.clone());
        }
        v.extend(self.aliases.iter().filter(|d| !d.contains('*')).cloned());
        v
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub cmd: String,
    pub port: u16,
    pub kind: &'static str,
}

/// Optional per-site settings file: www/<site>/.rustagon.toml
///
/// ```toml
/// cmd     = "air"                      # command to run (gets PORT in its environment)
/// port    = 8200                       # fixed port (otherwise assigned from app_port_start)
/// root    = "dist"                     # custom document root for PHP/static sites
/// auto    = false                      # no generated vhost: write your own in etc/<server>/sites/
/// domains = ["shop.local", "www.shop.local"]   # extra domains (hosts file + SSL)
/// ```
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct SiteFile {
    pub cmd: Option<String>,
    pub port: Option<u16>,
    pub root: Option<String>,
    pub auto: Option<bool>,
    pub domains: Vec<String>,
}

pub fn read_site_file(dir: &Path) -> SiteFile {
    std::fs::read_to_string(dir.join(".rustagon.toml"))
        .ok()
        .and_then(|t| match toml::from_str(&t) {
            Ok(f) => Some(f),
            Err(e) => {
                crate::warn!("{}: {e}", dir.join(".rustagon.toml").display());
                None
            }
        })
        .unwrap_or_default()
}

/// A Go module without a PHP entry point is treated as a Go app.
pub fn is_go_app(dir: &Path) -> bool {
    dir.join("go.mod").is_file()
        && !dir.join("index.php").is_file()
        && !dir.join("public").join("index.php").is_file()
        && !dir.join("artisan").is_file()
}

/// Folder name -> valid domain label: "My_Blog" -> "my-blog"
pub fn slug(name: &str) -> String {
    let s: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '-' })
        .collect();
    s.trim_matches(|c| c == '-' || c == '.').to_string()
}

/// Document root: prefer public/ (Laravel), web/ (Craft), public_html/, docroot/ (Drupal)
pub fn doc_root(dir: &Path) -> PathBuf {
    for sub in ["public", "web", "public_html", "docroot"] {
        let p = dir.join(sub);
        if p.is_dir() {
            return p;
        }
    }
    dir.to_path_buf()
}

pub fn site_list(core: &Core) -> Vec<Site> {
    let c = core.cfg();
    detect_sites(&core.www(), &c.tld, c.app_port_start)
}

pub fn detect_sites(www: &Path, tld: &str, app_port_start: u16) -> Vec<Site> {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(www) {
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if !p.is_dir() || name.starts_with('.') || name.starts_with('_') {
                continue;
            }
            let s = slug(&name);
            if s.is_empty() {
                continue;
            }
            let sf = read_site_file(&p);
            let root = match &sf.root {
                Some(r) => p.join(r),
                None => doc_root(&p),
            };
            let app = match (&sf.cmd, is_go_app(&p)) {
                (Some(cmd), _) => Some(App { cmd: cmd.clone(), port: sf.port.unwrap_or(0), kind: "app" }),
                (None, true) => Some(App { cmd: "go run .".into(), port: sf.port.unwrap_or(0), kind: "go" }),
                _ => None,
            };
            let auto = sf.auto.unwrap_or(true);
            let aliases = sf.domains.iter().map(|d| d.trim().to_lowercase()).filter(|d| !d.is_empty()).collect();
            // Manual sites never get a port/process unless they ask for one with `cmd`
            let app = if auto || sf.cmd.is_some() { app } else { None };
            out.push(Site { domain: format!("{s}.{tld}"), root, dir: p, name, app, auto, aliases });
        }
    }
    out.sort_by(|a, b| a.domain.cmp(&b.domain));
    // Assign ports to apps without a fixed one (stable: sorted by domain, skipping fixed ports)
    let fixed: Vec<u16> = out.iter().filter_map(|s| s.app.as_ref()).map(|a| a.port).filter(|p| *p != 0).collect();
    let mut next = app_port_start;
    for s in out.iter_mut() {
        if let Some(a) = s.app.as_mut() {
            if a.port == 0 {
                while fixed.contains(&next) {
                    next += 1;
                }
                a.port = next;
                next += 1;
            }
        }
    }
    out
}

pub struct GenCtx {
    /// false = listen on 127.0.0.1 only (no Windows Firewall prompts, not reachable from LAN)
    pub lan: bool,
    pub http_port: u16,
    pub https_port: u16,
    /// (cert, key) when SSL is enabled
    pub ssl: Option<(PathBuf, PathBuf)>,
    pub php_ports: Vec<u16>,
    /// Web server install folder (mime.types, fastcgi_params, modules/)
    pub server_dir: PathBuf,
    pub apps_dir: PathBuf,
    pub etc_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub tmp_dir: PathBuf,
}

impl GenCtx {
    /// "127.0.0.1:" or "" (all interfaces)
    pub fn bind_prefix(&self) -> &'static str {
        if self.lan { "" } else { "127.0.0.1:" }
    }
}

// ----------------------------- Nginx -----------------------------

pub const MANAGED: &str = "# Generated by Rustagon - do not edit, it is rewritten on every Reload.";

/// Default content of etc/nginx/http.conf (yours - created once, never overwritten).
pub const NGINX_USER_HTTP: &str = "# Your nginx http { } settings. Rustagon creates this file once and never overwrites it.
# Your own virtual hosts go in etc/nginx/sites/*.conf
sendfile off;
keepalive_timeout 65;
client_max_body_size 1024m;
server_names_hash_bucket_size 128;
types_hash_max_size 4096;
access_log off;
gzip on;
";

pub fn nginx_main(c: &GenCtx) -> String {
    let upstream: String = c.php_ports.iter().map(|p| format!("        server 127.0.0.1:{p};\n")).collect();
    format!(
        r#"{MANAGED}
# Your settings: etc/nginx/http.conf   Your vhosts: etc/nginx/sites/*.conf
daemon off;
worker_processes  auto;
error_log "{logs}/nginx-error.log" warn;
pid       "{tmp}/nginx.pid";

events {{
    worker_connections  1024;
}}

http {{
    include       "{srv}/conf/mime.types";
    default_type  application/octet-stream;
    client_body_temp_path "{tmp}/nginx/client_body";
    proxy_temp_path       "{tmp}/nginx/proxy";
    fastcgi_temp_path     "{tmp}/nginx/fastcgi";
    uwsgi_temp_path       "{tmp}/nginx/uwsgi";
    scgi_temp_path        "{tmp}/nginx/scgi";

    map $http_upgrade $connection_upgrade {{
        default upgrade;
        ''      close;
    }}

    upstream php_upstream {{
{upstream}    }}

    include "{etc}/nginx/http.conf";
    include "{etc}/nginx/rustagon/sites/*.conf";
    include "{etc}/nginx/sites/*.conf";
}}
"#,
        logs = fwd(&c.logs_dir),
        tmp = fwd(&c.tmp_dir),
        srv = fwd(&c.server_dir),
        etc = fwd(&c.etc_dir),
    )
}

/// Reverse-proxy server block for app sites (Go etc.), with WebSocket support.
pub fn nginx_proxy_site(domain_line: &str, port: u16, c: &GenCtx) -> String {
    let mut listen = format!("    listen {}{};\n", c.bind_prefix(), c.http_port);
    let mut ssl = String::new();
    if let Some((cert, key)) = &c.ssl {
        listen.push_str(&format!("    listen {}{} ssl;\n", c.bind_prefix(), c.https_port));
        ssl = format!("    ssl_certificate     \"{}\";\n    ssl_certificate_key \"{}\";\n", fwd(cert), fwd(key));
    }
    format!(
        r#"server {{
{listen}    server_name {domain_line};
{ssl}
    location / {{
        proxy_pass http://127.0.0.1:{port};
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
        proxy_read_timeout 3600;
        proxy_buffering off;
    }}
}}
"#
    )
}

pub fn nginx_site(domain_line: &str, root: &Path, c: &GenCtx, default_server: bool) -> String {
    let ds = if default_server { " default_server" } else { "" };
    let mut listen = format!("    listen {}{}{ds};\n", c.bind_prefix(), c.http_port);
    let mut ssl = String::new();
    if let Some((cert, key)) = &c.ssl {
        listen.push_str(&format!("    listen {}{} ssl{ds};\n", c.bind_prefix(), c.https_port));
        ssl = format!(
            "    ssl_certificate     \"{}\";\n    ssl_certificate_key \"{}\";\n",
            fwd(cert),
            fwd(key)
        );
    }
    format!(
        r#"server {{
{listen}    server_name {domain_line};
    root "{root}";
    index index.php index.html index.htm;
    charset utf-8;
{ssl}
    location / {{
        try_files $uri $uri/ /index.php$is_args$args;
    }}

    location ~ \.php$ {{
        try_files $uri =404;
        fastcgi_split_path_info ^(.+\.php)(/.+)$;
        include "{srv}/conf/fastcgi_params";
        fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;
        fastcgi_param PATH_INFO $fastcgi_path_info;
        fastcgi_pass php_upstream;
        fastcgi_read_timeout 300;
        fastcgi_buffers 16 16k;
        fastcgi_buffer_size 32k;
    }}

    location ~ /\.(?!well-known).* {{
        deny all;
    }}
}}
"#,
        root = fwd(root),
        srv = fwd(&c.server_dir),
    )
}

// ----------------------------- Apache -----------------------------

const APACHE_MODULES: &[&str] = &[
    "mpm_event", // Linux only; Windows has mpm_winnt built in (filtered out: no file)
    "access_compat", "actions", "alias", "allowmethods", "auth_basic", "authn_core", "authn_file", "authz_core",
    "authz_host", "authz_user", "autoindex", "deflate", "dir", "env", "expires", "filter", "headers", "include",
    "log_config", "mime", "negotiation", "proxy", "proxy_balancer", "proxy_fcgi", "proxy_http", "proxy_wstunnel",
    "lbmethod_byrequests", "rewrite", "setenvif", "slotmem_shm", "socache_shmcb", "ssl", "status", "version",
];

/// Default content of etc/apache/httpd.conf (yours - created once, never overwritten).
pub const APACHE_USER_CONF: &str = r#"# Your Apache settings, included after the modules are loaded.
# Rustagon creates this file once and never overwrites it.
# Your own virtual hosts go in etc/apache/sites/*.conf
LogLevel warn
DirectoryIndex index.php index.html index.htm
AddType application/x-compress .Z
AddType application/x-gzip .gz .tgz
EnableSendfile off
EnableMMAP off
Timeout 300
LimitRequestBody 0
ProxyTimeout 300
<Files ".ht*">
    Require all denied
</Files>
"#;

pub fn apache_main(c: &GenCtx) -> String {
    let mods: String = APACHE_MODULES
        .iter()
        .filter(|m| !c.server_dir.join("modules").is_dir() || c.server_dir.join(format!("modules/mod_{m}.so")).exists())
        .map(|m| format!("LoadModule {m}_module modules/mod_{m}.so\n"))
        .collect();
    let members: String =
        c.php_ports.iter().map(|p| format!("    BalancerMember \"fcgi://127.0.0.1:{p}\"\n")).collect();
    let https = if c.ssl.is_some() {
        format!("Listen {}{}\nSSLSessionCache \"shmcb:{}/ssl_scache(512000)\"\nSSLProtocol all -SSLv3 -TLSv1 -TLSv1.1\n", c.bind_prefix(), c.https_port, fwd(&c.tmp_dir))
    } else {
        String::new()
    };
    format!(
        r#"{MANAGED}
# Your settings: etc/apache/httpd.conf   Your vhosts: etc/apache/sites/*.conf
Define SRVROOT "{srv}"
ServerRoot "{srv}"
Listen {bind}{http}
{https}
{mods}
ServerName localhost
PidFile "{tmp}/httpd.pid"
ErrorLog "{logs}/apache-error.log"
TypesConfig conf/mime.types
AcceptFilter http none
AcceptFilter https none

<Directory />
    AllowOverride none
    Require all denied
</Directory>

# php-cgi workers (Rustagon runs N processes, Apache load-balances)
<Proxy "balancer://php">
{members}</Proxy>
<FilesMatch "\.php$">
    SetHandler "proxy:balancer://php"
</FilesMatch>

Include "{etc}/apache/httpd.conf"
IncludeOptional "{etc}/apache/rustagon/sites/*.conf"
IncludeOptional "{etc}/apache/sites/*.conf"
"#,
        srv = fwd(&c.server_dir),
        bind = c.bind_prefix(),
        http = c.http_port,
        tmp = fwd(&c.tmp_dir),
        logs = fwd(&c.logs_dir),
        etc = fwd(&c.etc_dir),
    )
}

pub fn apache_site(server_name: &str, aliases: &str, root: &Path, c: &GenCtx) -> String {
    let dir_block = format!(
        "    DocumentRoot \"{r}\"\n    <Directory \"{r}\">\n        Options Indexes FollowSymLinks\n        AllowOverride All\n        Require all granted\n    </Directory>\n",
        r = fwd(root)
    );
    apache_vhosts(server_name, aliases, &dir_block, c)
}

/// Reverse-proxy virtual hosts for app sites (WebSocket upgrade needs Apache 2.4.47+).
pub fn apache_proxy_site(server_name: &str, aliases: &str, port: u16, c: &GenCtx) -> String {
    let body = format!(
        "    ProxyPreserveHost On\n    ProxyPass / \"http://127.0.0.1:{port}/\" upgrade=websocket\n    ProxyPassReverse / \"http://127.0.0.1:{port}/\"\n"
    );
    apache_vhosts(server_name, aliases, &body, c)
}

fn apache_vhosts(server_name: &str, aliases: &str, dir_block: &str, c: &GenCtx) -> String {
    let alias_line = if aliases.is_empty() { String::new() } else { format!("    ServerAlias {aliases}\n") };
    let mut s = format!(
        "<VirtualHost *:{}>\n    ServerName {server_name}\n{alias_line}{dir_block}</VirtualHost>\n",
        c.http_port
    );
    if let Some((cert, key)) = &c.ssl {
        s.push_str(&format!(
            "<VirtualHost *:{}>\n    ServerName {server_name}\n{alias_line}{dir_block}    SSLEngine on\n    SSLCertificateFile \"{}\"\n    SSLCertificateKeyFile \"{}\"\n</VirtualHost>\n",
            c.https_port,
            fwd(cert),
            fwd(key)
        ));
    }
    s
}

// ----------------------------- FrankenPHP (Caddyfile) -----------------------------

/// Default etc/frankenphp/global.caddy (yours): imported inside the global options block.
pub const CADDY_USER_GLOBAL: &str = "# Your Caddy/FrankenPHP global options (imported inside the global { } block).
# Rustagon creates this file once and never overwrites it. Example:
# frankenphp {
#     num_threads 16
# }
frankenphp
";

pub fn caddyfile(sites: &[Site], c: &GenCtx) -> String {
    let mut s = format!(
        r#"{MANAGED}
# Your global options: etc/frankenphp/global.caddy   Your sites: etc/frankenphp/sites/*.caddy
{{
	admin 127.0.0.1:2019
{bind}	http_port {http}
	https_port {https}
	auto_https off
	storage file_system "{data}"
	import "{etc}/frankenphp/global.caddy"
}}

"#,
        bind = if c.lan { "" } else { "\tdefault_bind 127.0.0.1\n" },
        http = c.http_port,
        https = c.https_port,
        data = fwd(&c.tmp_dir.join("caddy")),
        etc = fwd(&c.etc_dir),
    );
    s.push_str(&caddy_blocks(&["localhost".into(), "127.0.0.1".into()], &caddy_php_body(&c.apps_dir), c));
    for st in sites {
        s.push_str(&caddy_site(st, c));
    }
    s.push_str(&format!("import \"{}/frankenphp/sites/*.caddy\"\n", fwd(&c.etc_dir)));
    s
}

fn caddy_php_body(root: &Path) -> String {
    format!("\troot * \"{}\"\n\tencode zstd gzip\n\tphp_server\n", fwd(root))
}

/// http:// block + https:// block (Caddy cannot mix http and tls in one block).
fn caddy_blocks(hosts: &[String], body: &str, c: &GenCtx) -> String {
    let http: Vec<String> = hosts.iter().map(|h| format!("http://{h}:{}", c.http_port)).collect();
    let mut s = format!("{} {{\n{body}}}\n\n", http.join(", "));
    if let Some((cert, key)) = &c.ssl {
        let https: Vec<String> = hosts.iter().map(|h| format!("https://{h}:{}", c.https_port)).collect();
        s.push_str(&format!(
            "{} {{\n\ttls \"{}\" \"{}\"\n{body}}}\n\n",
            https.join(", "),
            fwd(cert),
            fwd(key)
        ));
    }
    s
}

pub fn caddy_site(st: &Site, c: &GenCtx) -> String {
    let body = match &st.app {
        Some(a) => format!("\treverse_proxy 127.0.0.1:{}\n", a.port),
        None => caddy_php_body(&st.root),
    };
    caddy_blocks(&st.server_names(), &body, c)
}

// ----------------------------- Eject (manual vhost) -----------------------------

/// Turn an auto site into a manual one: write its current vhost into etc/<server>/sites/
/// (yours, never touched again) and set `auto = false` in the site's .rustagon.toml.
/// Returns the vhost file to edit.
pub fn eject_site(core: &Core, name: &str) -> Result<PathBuf> {
    let cfg = core.cfg();
    let site = site_list(core)
        .into_iter()
        .find(|s| s.name == name || s.domain == name)
        .ok_or_else(|| anyhow::anyhow!("No site named {name}"))?;
    if !site.auto {
        anyhow::bail!("{} is already a manual site", site.domain);
    }
    let c = gen_ctx(core)?;
    let header = format!(
        "# Your vhost for {} (ejected from Rustagon). Rustagon never modifies this file.\n# Domains for the hosts file + SSL are listed in {}\n",
        site.domain,
        site.dir.join(".rustagon.toml").display()
    );
    let names = site.server_names();
    let (file, body) = match cfg.web_server {
        WebServer::Nginx => (
            format!("{}.conf", site.domain),
            match &site.app {
                Some(a) => nginx_proxy_site(&names.join(" "), a.port, &c),
                None => nginx_site(&names.join(" "), &site.root, &c, false),
            },
        ),
        WebServer::Apache => (
            format!("{}.conf", site.domain),
            match &site.app {
                Some(a) => apache_proxy_site(&site.domain, &names[1..].join(" "), a.port, &c),
                None => apache_site(&site.domain, &names[1..].join(" "), &site.root, &c),
            },
        ),
        WebServer::FrankenPHP => (format!("{}.caddy", site.domain), caddy_site(&site, &c)),
    };
    let path = core.paths.etc_of(cfg.web_server.kind()).join("sites").join(file);
    std::fs::create_dir_all(path.parent().unwrap())?;
    std::fs::write(&path, format!("{header}{body}"))?;

    // .rustagon.toml: keep existing keys, add auto=false + domains (+ cmd/port for apps)
    let sf = site.dir.join(".rustagon.toml");
    let mut t: toml::Table = std::fs::read_to_string(&sf).ok().and_then(|x| x.parse().ok()).unwrap_or_default();
    t.insert("auto".into(), toml::Value::Boolean(false));
    let mut domains = vec![site.domain.clone()];
    domains.extend(site.aliases.iter().cloned());
    domains.dedup();
    t.insert("domains".into(), toml::Value::Array(domains.into_iter().map(toml::Value::String).collect()));
    if let Some(a) = &site.app {
        t.insert("cmd".into(), toml::Value::String(a.cmd.clone()));
        t.insert("port".into(), toml::Value::Integer(a.port as i64));
    }
    std::fs::write(&sf, toml::to_string_pretty(&t)?)?;
    crate::info!("Ejected {} -> {}", site.domain, path.display());
    Ok(path)
}

// ----------------------------- hosts -----------------------------

const BEGIN: &str = "# >>> rustagon (auto-generated - do not edit this block)";
const END: &str = "# <<< rustagon";

pub fn hosts_with_block(current: &str, domains: &[String]) -> String {
    let mut out = String::new();
    let mut skipping = false;
    for line in current.lines() {
        if line.trim() == BEGIN {
            skipping = true;
            continue;
        }
        if line.trim() == END {
            skipping = false;
            continue;
        }
        if !skipping {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    while out.ends_with("\r\n\r\n") {
        out.truncate(out.len() - 2);
    }
    if !domains.is_empty() {
        if !out.is_empty() && !out.ends_with("\r\n") {
            out.push_str("\r\n");
        }
        out.push_str(BEGIN);
        out.push_str("\r\n");
        for d in domains {
            // IPv4 only: the servers listen on 127.0.0.1, a ::1 entry would make browsers
            // try IPv6 first and wait for it to fail
            out.push_str(&format!("127.0.0.1 {d}\r\n"));
        }
        out.push_str(END);
        out.push_str("\r\n");
    }
    out
}

pub fn apply_hosts(domains: &[String]) -> Result<()> {
    let path = crate::platform::hosts_file();
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    let desired = hosts_with_block(&current, domains);
    if desired == current {
        return Ok(());
    }
    match std::fs::write(&path, &desired) {
        Ok(_) => {
            crate::info!("Updated hosts file ({} domain(s))", domains.len());
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            // Needs admin rights -> run rgn.exe hosts-apply through UAC
            let tmp = std::env::temp_dir().join("rustagon-hosts.txt");
            std::fs::write(&tmp, &desired)?;
            let rgn = std::env::current_exe()?.with_file_name(crate::paths::exe("rgn"));
            crate::info!("Administrator rights are needed to edit the hosts file...");
            crate::platform::run_elevated(&rgn, &["hosts-apply".into(), tmp.display().to_string()])?;
            crate::info!("Updated hosts file ({} domain(s))", domains.len());
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

// ----------------------------- localhost home page -----------------------------

pub fn home_page(sites: &[Site], c: &GenCtx, mailpit_ui: Option<u16>, has_adminer: bool) -> String {
    let scheme_port = |https: bool| -> String {
        if https {
            if c.https_port == 443 { String::new() } else { format!(":{}", c.https_port) }
        } else if c.http_port == 80 {
            String::new()
        } else {
            format!(":{}", c.http_port)
        }
    };
    let https = c.ssl.is_some();
    let scheme = if https { "https" } else { "http" };
    let mut rows = String::new();
    for s in sites {
        let d = match s.hosted_domains().into_iter().next() {
            Some(d) => d,
            None => continue,
        };
        rows.push_str(&format!(
            "<li><a href=\"{scheme}://{d}{p}\">{d}</a><small>{root}</small></li>\n",
            d = d,
            p = scheme_port(https),
            root = match &s.app {
                Some(a) => format!("{} app on 127.0.0.1:{} ({})", a.kind, a.port, html_escape(&a.cmd)),
                None => html_escape(&s.root.display().to_string()),
            },
        ));
    }
    if rows.is_empty() {
        rows = "<li><em>No projects yet - create a folder in www/ or use Quick App.</em></li>".into();
    }
    let mut tools = String::from("<a href=\"/phpinfo.php\">phpinfo()</a>");
    if has_adminer {
        tools.push_str(" | <a href=\"/adminer/\">Adminer</a>");
    }
    if let Some(p) = mailpit_ui {
        tools.push_str(&format!(" | <a href=\"http://localhost:{p}\">Mailpit</a>"));
    }
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Rustagon</title>
<style>body{{font-family:system-ui,Segoe UI,sans-serif;max-width:760px;margin:48px auto;padding:0 16px;color:#222}}
h1{{color:#c2410c}}li{{margin:8px 0;list-style:none}}a{{color:#0369a1;text-decoration:none;font-weight:600}}
small{{display:block;color:#888;font-size:12px}}ul{{padding:0}}.tools{{margin:20px 0;padding:12px;background:#f5f5f4;border-radius:8px}}</style></head>
<body><h1>Rustagon</h1><p>PHP <?= PHP_VERSION ?> | <?= $_SERVER['SERVER_SOFTWARE'] ?? '' ?></p>
<div class="tools">{tools}</div><h2>Projects</h2><ul>
{rows}</ul></body></html>
"#
    )
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

// ----------------------------- Sync everything -----------------------------

pub fn gen_ctx(core: &Core) -> Result<GenCtx> {
    let cfg = core.cfg();
    let p = &core.paths;
    let ssl = if cfg.ssl {
        let f = crate::ssl::files(&p.ssl());
        Some((f.cert, f.key))
    } else {
        None
    };
    let server_dir = core.home_of(cfg.web_server.kind()).unwrap_or_else(|| p.bin_kind(cfg.web_server.kind()));
    Ok(GenCtx {
        lan: cfg.listen_lan,
        http_port: cfg.http_port,
        https_port: cfg.https_port,
        ssl,
        php_ports: (0..cfg.php_cgi_workers.max(1) as u16).map(|i| cfg.php_cgi_port + i).collect(),
        server_dir,
        apps_dir: p.apps(),
        etc_dir: p.etc(),
        logs_dir: p.logs(),
        tmp_dir: p.tmp(),
    })
}

/// Regenerate all config. Called on Start, on "Reload" and after settings change.
pub fn sync(core: &Core, touch_hosts: bool) -> Result<Vec<Site>> {
    let cfg = core.cfg();
    let p = &core.paths;
    let sites = if cfg.auto_vhosts { site_list(core) } else { vec![] };
    let mut domains: Vec<String> = sites.iter().flat_map(|s| s.hosted_domains()).collect();
    domains.extend(cfg.extra_domains.iter().map(|d| d.trim().to_lowercase()).filter(|d| !d.is_empty() && !d.contains('*')));
    domains.sort();
    domains.dedup();
    if cfg.ssl {
        crate::ssl::ensure_site_cert(&p.ssl(), &domains)?;
    }
    let c = gen_ctx(core)?;

    // Home page + tools
    std::fs::create_dir_all(p.apps())?;
    let adminer = core.current_dir("adminer").map(|d| d.join("index.php")).filter(|f| f.exists());
    if let Some(a) = &adminer {
        std::fs::create_dir_all(p.apps().join("adminer"))?;
        std::fs::copy(a, p.apps().join("adminer/index.php"))?;
    }
    let mailpit = if cfg.mailpit { Some(cfg.mailpit_ui_port) } else { None };
    std::fs::write(p.apps().join("index.php"), home_page(&sites, &c, mailpit, adminer.is_some()))?;
    std::fs::write(p.apps().join("phpinfo.php"), "<?php phpinfo();\n")?;
    for d in ["nginx/client_body", "nginx/proxy", "nginx/fastcgi", "nginx/uwsgi", "nginx/scgi", "caddy"] {
        std::fs::create_dir_all(p.tmp().join(d))?;
    }

    let auto: Vec<&Site> = sites.iter().filter(|s| s.auto).collect();
    let srv_dir = p.etc_of(cfg.web_server.kind());
    migrate_legacy(&srv_dir)?;
    let managed = srv_dir.join("rustagon");
    let managed_sites = managed.join("sites");
    reset_dir(&managed_sites)?;
    std::fs::create_dir_all(srv_dir.join("sites"))?;
    match cfg.web_server {
        WebServer::Nginx => {
            user_file(&srv_dir.join("http.conf"), NGINX_USER_HTTP)?;
            std::fs::write(managed.join("nginx.conf"), nginx_main(&c))?;
            std::fs::write(managed_sites.join("00-localhost.conf"), nginx_site("localhost 127.0.0.1", &p.apps(), &c, true))?;
            for s in &auto {
                let names = s.server_names().join(" ");
                std::fs::write(
                    managed_sites.join(format!("{}.conf", s.domain)),
                    match &s.app {
                        Some(a) => nginx_proxy_site(&names, a.port, &c),
                        None => nginx_site(&names, &s.root, &c, false),
                    },
                )?;
            }
        }
        WebServer::Apache => {
            user_file(&srv_dir.join("httpd.conf"), APACHE_USER_CONF)?;
            std::fs::write(managed.join("httpd.conf"), apache_main(&c))?;
            std::fs::write(managed_sites.join("00-localhost.conf"), apache_site("localhost", "127.0.0.1", &p.apps(), &c))?;
            for s in &auto {
                let aliases = s.server_names()[1..].join(" ");
                std::fs::write(
                    managed_sites.join(format!("{}.conf", s.domain)),
                    match &s.app {
                        Some(a) => apache_proxy_site(&s.domain, &aliases, a.port, &c),
                        None => apache_site(&s.domain, &aliases, &s.root, &c),
                    },
                )?;
            }
        }
        WebServer::FrankenPHP => {
            user_file(&srv_dir.join("global.caddy"), CADDY_USER_GLOBAL)?;
            // Caddy errors if an import glob matches nothing -> keep a placeholder
            user_file(&srv_dir.join("sites/00-readme.caddy"), "# Put your own Caddy sites here (*.caddy). Rustagon never touches this folder.\n")?;
            let owned: Vec<Site> = auto.iter().map(|s| (*s).clone()).collect();
            std::fs::write(managed.join("Caddyfile"), caddyfile(&owned, &c))?;
        }
    }

    // keep php.ini paths pointing at the current location
    let ini_ctx = core.ini_context();
    for kind in ["php", "frankenphp"] {
        if let Some(d) = core.home_of(kind) {
            if let Err(e) = crate::phpini::ensure_ini(&d, &ini_ctx) {
                crate::warn!("php.ini ({kind}): {e}");
            }
        }
    }
    core.write_shims()?;
    if touch_hosts {
        // Not fatal: if the UAC prompt is cancelled the servers still start (sites resolve once
        // the hosts file is updated - click Reload to retry)
        if let Err(e) = apply_hosts(&domains) {
            crate::warn!("hosts file not updated: {e:#}");
        }
    }
    Ok(sites)
}

/// Create a user-owned file once. Files written by older Rustagon versions (which started
/// with "# Generated by Rustagon") are replaced by the new user default.
pub fn user_file(path: &Path, default: &str) -> Result<()> {
    let legacy = std::fs::read_to_string(path).map(|t| t.starts_with("# Generated by Rustagon")).unwrap_or(false);
    if !path.exists() || legacy {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(path, default)?;
    }
    Ok(())
}

/// v0.1/0.2 layout: sites-enabled/ (managed) and custom/ (yours) -> rustagon/sites/ and sites/
fn migrate_legacy(srv_dir: &Path) -> Result<()> {
    let _ = std::fs::remove_dir_all(srv_dir.join("sites-enabled"));
    for f in ["nginx.conf", "Caddyfile"] {
        let p = srv_dir.join(f);
        if std::fs::read_to_string(&p).map(|t| t.starts_with("# Generated by Rustagon")).unwrap_or(false) {
            let _ = std::fs::remove_file(p);
        }
    }
    let custom = srv_dir.join("custom");
    if custom.is_dir() && !srv_dir.join("sites").exists() {
        std::fs::rename(&custom, srv_dir.join("sites"))?;
    }
    Ok(())
}

fn reset_dir(d: &Path) -> Result<()> {
    if d.exists() {
        std::fs::remove_dir_all(d)?;
    }
    std::fs::create_dir_all(d)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(ssl: bool) -> GenCtx {
        GenCtx {
            lan: true,
            http_port: 80,
            https_port: 443,
            ssl: ssl.then(|| (PathBuf::from("C:/r/etc/ssl/a.crt"), PathBuf::from("C:/r/etc/ssl/a.key"))),
            php_ports: vec![9100, 9101],
            server_dir: PathBuf::from("C:/r/bin/nginx/nginx-1.28.0"),
            apps_dir: PathBuf::from("C:/r/etc/apps"),
            etc_dir: PathBuf::from("C:/r/etc"),
            logs_dir: PathBuf::from("C:/r/logs"),
            tmp_dir: PathBuf::from("C:/r/tmp"),
        }
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("My_Blog"), "my-blog");
        assert_eq!(slug("erp"), "erp");
        assert_eq!(slug("  x y "), "x-y");
    }

    #[test]
    fn detect() {
        let dir = std::env::temp_dir().join(format!("rgn-www-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Blog/public")).unwrap();
        std::fs::create_dir_all(dir.join("plain")).unwrap();
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::create_dir_all(dir.join("goapi")).unwrap();
        std::fs::write(dir.join("goapi/go.mod"), "module goapi\n").unwrap();
        std::fs::create_dir_all(dir.join("worker")).unwrap();
        std::fs::write(dir.join("worker/.rustagon.toml"), "cmd = \"air\"\nport = 8100\n").unwrap();
        let s = detect_sites(&dir, "test", 8100);
        assert_eq!(s.len(), 4);
        let go = s.iter().find(|x| x.domain == "goapi.test").unwrap();
        let w = s.iter().find(|x| x.domain == "worker.test").unwrap();
        assert_eq!(w.app.as_ref().unwrap().port, 8100); // fixed port
        assert_eq!(go.app.as_ref().unwrap().port, 8101); // auto port skips the fixed one
        assert_eq!(go.app.as_ref().unwrap().cmd, "go run .");
        let s: Vec<Site> = s.into_iter().filter(|x| x.app.is_none()).collect();
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].domain, "blog.test");
        assert!(s[0].root.ends_with("public"));
        assert_eq!(s[1].root, dir.join("plain"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nginx_gen() {
        let c = ctx(true);
        let m = nginx_main(&c);
        assert!(m.contains("server 127.0.0.1:9100;") && m.contains("server 127.0.0.1:9101;"));
        let s = nginx_site("blog.test *.blog.test", Path::new("C:\\r\\www\\blog\\public"), &c, false);
        assert!(s.contains("listen 443 ssl;"));
        assert!(s.contains("root \"C:/r/www/blog/public\";"));
        assert_eq!(s.matches('{').count(), s.matches('}').count());
    }

    #[test]
    fn apache_gen() {
        let c = ctx(true);
        let m = apache_main(&c);
        assert!(m.contains("LoadModule proxy_fcgi_module modules/mod_proxy_fcgi.so"));
        assert!(m.contains("BalancerMember \"fcgi://127.0.0.1:9101\""));
        assert!(m.contains("Listen 443"));
        let s = apache_site("blog.test", "*.blog.test", Path::new("C:/r/www/blog/public"), &c);
        assert_eq!(s.matches("<VirtualHost").count(), 2);
        assert!(s.contains("SSLEngine on"));
    }

    #[test]
    fn caddy_gen() {
        let c = ctx(true);
        let sites = vec![Site {
            name: "erp".into(),
            domain: "erp.test".into(),
            dir: "C:/r/www/erp".into(),
            root: "C:/r/www/erp/public".into(),
            app: None,
            auto: true,
            aliases: vec![],
        }, Site {
            name: "api".into(),
            domain: "api.test".into(),
            dir: "C:/r/www/api".into(),
            root: "C:/r/www/api".into(),
            app: Some(App { cmd: "go run .".into(), port: 8100, kind: "go" }),
            auto: true,
            aliases: vec![],
        }];
        let f = caddyfile(&sites, &c);
        assert!(f.contains("https://erp.test:443"));
        assert!(f.contains("php_server"));
        assert!(f.contains("reverse_proxy 127.0.0.1:8100"));
        assert!(f.contains("tls \"C:/r/etc/ssl/a.crt\""));
        assert_eq!(f.matches('{').count(), f.matches('}').count());
    }

    #[test]
    fn hosts_block() {
        let base = "127.0.0.1 localhost\r\n";
        assert!(!hosts_with_block(base, &["x.test".into()]).contains("::1"));
        let a = hosts_with_block(base, &["blog.test".into()]);
        assert!(a.contains("127.0.0.1 blog.test"));
        let b = hosts_with_block(&a, &["erp.test".into()]);
        assert!(!b.contains("blog.test") && b.contains("erp.test"));
        assert_eq!(b.matches("rustagon (").count(), 1);
        let c = hosts_with_block(&b, &[]);
        assert_eq!(c, base);
    }
}
