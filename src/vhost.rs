//! Virtual host tự động (giống "Auto Virtual Hosts" của Laragon):
//! mỗi thư mục trong www/ → <tên>.test, tự sinh cấu hình Nginx / Apache / FrankenPHP (Caddyfile),
//! cập nhật file hosts và chứng chỉ SSL.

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
}

/// Tên thư mục → phần domain hợp lệ: "My_Blog" → "my-blog"
pub fn slug(name: &str) -> String {
    let s: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '-' })
        .collect();
    s.trim_matches(|c| c == '-' || c == '.').to_string()
}

/// Document root: ưu tiên public/ (Laravel), web/ (Craft), public_html/, docroot/ (Drupal)
pub fn doc_root(dir: &Path) -> PathBuf {
    for sub in ["public", "web", "public_html", "docroot"] {
        let p = dir.join(sub);
        if p.is_dir() {
            return p;
        }
    }
    dir.to_path_buf()
}

pub fn detect_sites(www: &Path, tld: &str) -> Vec<Site> {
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
            out.push(Site { domain: format!("{s}.{tld}"), root: doc_root(&p), dir: p, name });
        }
    }
    out.sort_by(|a, b| a.domain.cmp(&b.domain));
    out
}

pub struct GenCtx {
    pub http_port: u16,
    pub https_port: u16,
    /// (cert, key) nếu bật SSL
    pub ssl: Option<(PathBuf, PathBuf)>,
    pub php_ports: Vec<u16>,
    /// Thư mục cài đặt web server (mime.types, fastcgi_params, modules/)
    pub server_dir: PathBuf,
    pub apps_dir: PathBuf,
    pub etc_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub tmp_dir: PathBuf,
}

// ───────────────────────────── Nginx ─────────────────────────────

pub fn nginx_main(c: &GenCtx) -> String {
    let upstream: String = c.php_ports.iter().map(|p| format!("        server 127.0.0.1:{p};\n")).collect();
    format!(
        r#"# Sinh tự động bởi Rustagon — sửa sẽ bị ghi đè. Thêm cấu hình riêng vào etc/nginx/custom/*.conf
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
    sendfile      off;
    keepalive_timeout 65;
    client_max_body_size 1024m;
    server_names_hash_bucket_size 128;
    types_hash_max_size 4096;
    access_log    off;
    gzip          on;
    client_body_temp_path "{tmp}/nginx/client_body";
    proxy_temp_path       "{tmp}/nginx/proxy";
    fastcgi_temp_path     "{tmp}/nginx/fastcgi";
    uwsgi_temp_path       "{tmp}/nginx/uwsgi";
    scgi_temp_path        "{tmp}/nginx/scgi";

    upstream php_upstream {{
{upstream}    }}

    include "{etc}/nginx/sites-enabled/*.conf";
    include "{etc}/nginx/custom/*.conf";
}}
"#,
        logs = fwd(&c.logs_dir),
        tmp = fwd(&c.tmp_dir),
        srv = fwd(&c.server_dir),
        etc = fwd(&c.etc_dir),
    )
}

pub fn nginx_site(domain_line: &str, root: &Path, c: &GenCtx, default_server: bool) -> String {
    let ds = if default_server { " default_server" } else { "" };
    let mut listen = format!("    listen {}{ds};\n", c.http_port);
    let mut ssl = String::new();
    if let Some((cert, key)) = &c.ssl {
        listen.push_str(&format!("    listen {} ssl{ds};\n", c.https_port));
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

// ───────────────────────────── Apache ─────────────────────────────

const APACHE_MODULES: &[&str] = &[
    "mpm_event", // chỉ có trên Linux; Windows dùng mpm_winnt dựng sẵn (bị lọc vì không có file)
    "access_compat", "actions", "alias", "allowmethods", "auth_basic", "authn_core", "authn_file", "authz_core",
    "authz_host", "authz_user", "autoindex", "deflate", "dir", "env", "expires", "filter", "headers", "include",
    "log_config", "mime", "negotiation", "proxy", "proxy_balancer", "proxy_fcgi", "proxy_http", "proxy_wstunnel",
    "lbmethod_byrequests", "rewrite", "setenvif", "slotmem_shm", "socache_shmcb", "ssl", "status", "version",
];

pub fn apache_main(c: &GenCtx) -> String {
    let mods: String = APACHE_MODULES
        .iter()
        .filter(|m| !c.server_dir.join("modules").is_dir() || c.server_dir.join(format!("modules/mod_{m}.so")).exists())
        .map(|m| format!("LoadModule {m}_module modules/mod_{m}.so\n"))
        .collect();
    let members: String =
        c.php_ports.iter().map(|p| format!("    BalancerMember \"fcgi://127.0.0.1:{p}\"\n")).collect();
    let https = if c.ssl.is_some() {
        format!("Listen {}\nSSLSessionCache \"shmcb:{}/ssl_scache(512000)\"\nSSLProtocol all -SSLv3 -TLSv1 -TLSv1.1\n", c.https_port, fwd(&c.tmp_dir))
    } else {
        String::new()
    };
    format!(
        r#"# Sinh tự động bởi Rustagon — sửa sẽ bị ghi đè. Thêm cấu hình riêng vào etc/apache/custom/*.conf
Define SRVROOT "{srv}"
ServerRoot "{srv}"
Listen {http}
{https}
{mods}
ServerName localhost
PidFile "{tmp}/httpd.pid"
ErrorLog "{logs}/apache-error.log"
LogLevel warn
TypesConfig conf/mime.types
AddType application/x-compress .Z
AddType application/x-gzip .gz .tgz
DirectoryIndex index.php index.html index.htm
AcceptFilter http none
AcceptFilter https none
EnableSendfile off
EnableMMAP off
Timeout 300
LimitRequestBody 0

<Directory />
    AllowOverride none
    Require all denied
</Directory>
<Files ".ht*">
    Require all denied
</Files>

# php-cgi workers (Rustagon chạy N tiến trình, Apache cân bằng tải)
<Proxy "balancer://php">
{members}</Proxy>
<FilesMatch "\.php$">
    SetHandler "proxy:balancer://php"
</FilesMatch>
ProxyTimeout 300

IncludeOptional "{etc}/apache/sites-enabled/*.conf"
IncludeOptional "{etc}/apache/custom/*.conf"
"#,
        srv = fwd(&c.server_dir),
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

// ───────────────────────────── FrankenPHP (Caddyfile) ─────────────────────────────

pub fn caddyfile(sites: &[Site], c: &GenCtx) -> String {
    let mut s = format!(
        r#"# Sinh tự động bởi Rustagon — sửa sẽ bị ghi đè. Thêm cấu hình riêng vào etc/frankenphp/custom/*.caddy
{{
	admin 127.0.0.1:2019
	http_port {http}
	https_port {https}
	auto_https off
	frankenphp
	storage file_system "{data}"
}}

"#,
        http = c.http_port,
        https = c.https_port,
        data = fwd(&c.tmp_dir.join("caddy")),
    );
    // Caddy không cho trộn http:// và https:// (có tls) trong cùng 1 khối → tách 2 khối
    let block = |addrs: &[String], root: &Path, tls: bool| -> String {
        let tls_line = match (&c.ssl, tls) {
            (Some((cert, key)), true) => format!("\ttls \"{}\" \"{}\"\n", fwd(cert), fwd(key)),
            _ => String::new(),
        };
        format!(
            "{} {{\n{tls_line}\troot * \"{}\"\n\tencode zstd gzip\n\tphp_server\n}}\n\n",
            addrs.join(", "),
            fwd(root)
        )
    };
    let site = |s: &mut String, hosts: &[String], root: &Path| {
        let http: Vec<String> = hosts.iter().map(|h| format!("http://{h}:{}", c.http_port)).collect();
        s.push_str(&block(&http, root, false));
        if c.ssl.is_some() {
            let https: Vec<String> = hosts.iter().map(|h| format!("https://{h}:{}", c.https_port)).collect();
            s.push_str(&block(&https, root, true));
        }
    };
    site(&mut s, &["localhost".into(), "127.0.0.1".into()], &c.apps_dir);
    for st in sites {
        site(&mut s, &[st.domain.clone(), format!("*.{}", st.domain)], &st.root);
    }
    s.push_str(&format!("import \"{}/frankenphp/custom/*.caddy\"\n", fwd(&c.etc_dir)));
    s
}

// ───────────────────────────── hosts ─────────────────────────────

const BEGIN: &str = "# >>> rustagon (tự động — đừng sửa đoạn này)";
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
            out.push_str(&format!("127.0.0.1 {d}\r\n::1 {d}\r\n"));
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
            crate::info!("Đã cập nhật file hosts ({} domain)", domains.len());
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            // Cần quyền admin → gọi rgn.exe hosts-apply qua UAC
            let tmp = std::env::temp_dir().join("rustagon-hosts.txt");
            std::fs::write(&tmp, &desired)?;
            let rgn = std::env::current_exe()?.with_file_name(crate::paths::exe("rgn"));
            crate::info!("Cần quyền Administrator để sửa file hosts…");
            crate::platform::run_elevated(&rgn, &["hosts-apply".into(), tmp.display().to_string()])?;
            crate::info!("Đã cập nhật file hosts ({} domain)", domains.len());
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

// ───────────────────────────── Trang chủ localhost ─────────────────────────────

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
        rows.push_str(&format!(
            "<li><a href=\"{scheme}://{d}{p}\">{d}</a><small>{root}</small></li>\n",
            d = s.domain,
            p = scheme_port(https),
            root = html_escape(&s.root.display().to_string()),
        ));
    }
    if rows.is_empty() {
        rows = "<li><em>Chưa có project nào — tạo thư mục trong www/ hoặc dùng Quick App.</em></li>".into();
    }
    let mut tools = String::from("<a href=\"/phpinfo.php\">phpinfo()</a>");
    if has_adminer {
        tools.push_str(" · <a href=\"/adminer/\">Adminer</a>");
    }
    if let Some(p) = mailpit_ui {
        tools.push_str(&format!(" · <a href=\"http://localhost:{p}\">Mailpit</a>"));
    }
    format!(
        r#"<!doctype html><html lang="vi"><head><meta charset="utf-8"><title>Rustagon</title>
<style>body{{font-family:system-ui,Segoe UI,sans-serif;max-width:760px;margin:48px auto;padding:0 16px;color:#222}}
h1{{color:#c2410c}}li{{margin:8px 0;list-style:none}}a{{color:#0369a1;text-decoration:none;font-weight:600}}
small{{display:block;color:#888;font-size:12px}}ul{{padding:0}}.tools{{margin:20px 0;padding:12px;background:#f5f5f4;border-radius:8px}}</style></head>
<body><h1>🦀 Rustagon</h1><p>PHP <?= PHP_VERSION ?> · <?= $_SERVER['SERVER_SOFTWARE'] ?? '' ?></p>
<div class="tools">{tools}</div><h2>Projects</h2><ul>
{rows}</ul></body></html>
"#
    )
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

// ───────────────────────────── Đồng bộ tất cả ─────────────────────────────

pub fn gen_ctx(core: &Core) -> Result<GenCtx> {
    let cfg = core.cfg();
    let p = &core.paths;
    let ssl = if cfg.ssl {
        let f = crate::ssl::files(&p.ssl());
        Some((f.cert, f.key))
    } else {
        None
    };
    let server_dir = core.current_dir(cfg.web_server.kind()).unwrap_or_else(|| p.bin_kind(cfg.web_server.kind()));
    Ok(GenCtx {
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

/// Sinh lại toàn bộ cấu hình. Gọi khi Start, khi bấm "Reload", hoặc khi đổi cài đặt.
pub fn sync(core: &Core, touch_hosts: bool) -> Result<Vec<Site>> {
    let cfg = core.cfg();
    let p = &core.paths;
    let sites = if cfg.auto_vhosts { detect_sites(&core.www(), &cfg.tld) } else { vec![] };
    let domains: Vec<String> = sites.iter().map(|s| s.domain.clone()).collect();
    if cfg.ssl {
        crate::ssl::ensure_site_cert(&p.ssl(), &domains)?;
    }
    let c = gen_ctx(core)?;

    // Trang chủ + công cụ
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

    match cfg.web_server {
        WebServer::Nginx => {
            let dir = p.etc_of("nginx");
            let en = dir.join("sites-enabled");
            reset_dir(&en)?;
            std::fs::create_dir_all(dir.join("custom"))?;
            std::fs::write(dir.join("nginx.conf"), nginx_main(&c))?;
            std::fs::write(en.join("00-localhost.conf"), nginx_site("localhost 127.0.0.1", &p.apps(), &c, true))?;
            for s in &sites {
                std::fs::write(
                    en.join(format!("{}.conf", s.domain)),
                    nginx_site(&format!("{d} *.{d}", d = s.domain), &s.root, &c, false),
                )?;
            }
        }
        WebServer::Apache => {
            let dir = p.etc_of("apache");
            let en = dir.join("sites-enabled");
            reset_dir(&en)?;
            std::fs::create_dir_all(dir.join("custom"))?;
            std::fs::write(dir.join("httpd.conf"), apache_main(&c))?;
            std::fs::write(en.join("00-localhost.conf"), apache_site("localhost", "127.0.0.1", &p.apps(), &c))?;
            for s in &sites {
                std::fs::write(
                    en.join(format!("{}.conf", s.domain)),
                    apache_site(&s.domain, &format!("*.{}", s.domain), &s.root, &c),
                )?;
            }
        }
        WebServer::FrankenPHP => {
            let dir = p.etc_of("frankenphp");
            std::fs::create_dir_all(dir.join("custom"))?;
            // Caddy báo lỗi nếu import glob không khớp file nào → tạo file giữ chỗ
            let keep = dir.join("custom/00-empty.caddy");
            if !keep.exists() {
                std::fs::write(keep, "# Thêm site/cấu hình Caddy riêng tại đây\n")?;
            }
            std::fs::write(dir.join("Caddyfile"), caddyfile(&sites, &c))?;
        }
    }

    // php.ini luôn trỏ đúng đường dẫn hiện tại
    let ini_ctx = core.ini_context();
    for kind in ["php", "frankenphp"] {
        if let Some(d) = core.current_dir(kind) {
            if let Err(e) = crate::phpini::ensure_ini(&d, &ini_ctx) {
                crate::warn!("php.ini ({kind}): {e}");
            }
        }
    }
    core.write_shims()?;
    if touch_hosts {
        apply_hosts(&domains)?;
    }
    Ok(sites)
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
        let s = detect_sites(&dir, "test");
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
        }];
        let f = caddyfile(&sites, &c);
        assert!(f.contains("https://erp.test:443"));
        assert!(f.contains("php_server"));
        assert!(f.contains("tls \"C:/r/etc/ssl/a.crt\""));
        assert_eq!(f.matches('{').count(), f.matches('}').count());
    }

    #[test]
    fn hosts_block() {
        let base = "127.0.0.1 localhost\r\n";
        let a = hosts_with_block(base, &["blog.test".into()]);
        assert!(a.contains("127.0.0.1 blog.test"));
        let b = hosts_with_block(&a, &["erp.test".into()]);
        assert!(!b.contains("blog.test") && b.contains("erp.test"));
        assert_eq!(b.matches("rustagon (").count(), 1);
        let c = hosts_with_block(&b, &[]);
        assert_eq!(c, base);
    }
}
