//! Tạo và chỉnh php.ini: bật extension, đặt giá trị mặc định thân thiện cho dev.

use anyhow::Result;
use regex::Regex;
use std::path::{Path, PathBuf};

pub struct IniContext {
    pub cacert: Option<PathBuf>,
    pub smtp_port: Option<u16>,
    pub tmp_dir: PathBuf,
}

/// Extension bật sẵn (đủ cho Laravel/Filament/WordPress/Symfony).
pub const DEFAULT_EXTS: &[&str] = &[
    "bz2", "curl", "fileinfo", "gd", "gettext", "intl", "mbstring", "exif", "mysqli", "openssl",
    "pdo_mysql", "pdo_pgsql", "pdo_sqlite", "pgsql", "sqlite3", "sodium", "zip", "xsl", "ftp",
];

pub fn ini_path(php_dir: &Path) -> PathBuf {
    php_dir.join("php.ini")
}

pub fn ensure_ini(php_dir: &Path, ctx: &IniContext) -> Result<()> {
    let ini = ini_path(php_dir);
    if !ini.exists() {
        let tpl = ["php.ini-development", "php.ini-production"]
            .iter()
            .map(|n| php_dir.join(n))
            .find(|p| p.exists());
        let base = match tpl {
            Some(t) => std::fs::read_to_string(t)?,
            None => String::from("[PHP]\n"),
        };
        std::fs::write(&ini, base)?;
        let available: Vec<String> = list_extensions(php_dir)?.into_iter().map(|(n, _)| n).collect();
        for e in DEFAULT_EXTS {
            if available.iter().any(|a| a == e) {
                set_extension(php_dir, e, true)?;
            }
        }
    }
    apply_settings(php_dir, ctx)
}

/// Luôn ghi lại các giá trị phụ thuộc đường dẫn (vì thư mục Rustagon có thể bị di chuyển).
pub fn apply_settings(php_dir: &Path, ctx: &IniContext) -> Result<()> {
    let ini = ini_path(php_dir);
    let mut text = std::fs::read_to_string(&ini)?;
    let ext_dir = php_dir.join("ext");
    let mut kv: Vec<(&str, String)> = vec![];
    let mut set = |k: &'static str, v: &str| kv.push((k, v.to_string()));
    if ext_dir.is_dir() {
        set("extension_dir", &quote(&ext_dir));
    }
    set("memory_limit", "512M");
    set("upload_max_filesize", "256M");
    set("post_max_size", "256M");
    set("max_execution_time", "300");
    set("max_input_vars", "5000");
    set("display_errors", "On");
    set("error_reporting", "E_ALL");
    set("realpath_cache_size", "4096K");
    set("upload_tmp_dir", &quote(&ctx.tmp_dir));
    set("sys_temp_dir", &quote(&ctx.tmp_dir));
    set("session.save_path", &quote(&ctx.tmp_dir));
    if let Some(ca) = &ctx.cacert {
        if ca.exists() {
            set("curl.cainfo", &quote(ca));
            set("openssl.cafile", &quote(ca));
        }
    }
    if let Some(p) = ctx.smtp_port {
        set("SMTP", "127.0.0.1");
        set("smtp_port", &p.to_string());
    }
    set("opcache.enable", "1");
    set("opcache.enable_cli", "0");
    set("opcache.validate_timestamps", "1");
    set("opcache.revalidate_freq", "0");
    for (k, v) in kv {
        text = set_directive(&text, k, &v);
    }
    // OPcache: tăng tốc rõ rệt cho Laravel
    if ext_dir.join("php_opcache.dll").exists() && !Regex::new(r#"(?m)^\s*zend_extension\s*=\s*"?(php_)?opcache"#)?.is_match(&text) {
        text.push_str("\nzend_extension=opcache\n");
    }
    std::fs::write(&ini, text)?;
    Ok(())
}

fn quote(p: &Path) -> String {
    format!("\"{}\"", crate::paths::fwd(p))
}

/// Đặt `key = value`: thay dòng đang có (kể cả dòng bị comment `;key =`), nếu không có thì thêm cuối file.
pub fn set_directive(text: &str, key: &str, value: &str) -> String {
    let re = Regex::new(&format!(r"(?m)^[ \t]*;?[ \t]*{}[ \t]*=.*$", regex::escape(key))).unwrap();
    let line = format!("{key} = {value}");
    // Ưu tiên dòng không bị comment
    let active = Regex::new(&format!(r"(?m)^[ \t]*{}[ \t]*=.*$", regex::escape(key))).unwrap();
    if let Some(m) = active.find(text) {
        return format!("{}{}{}", &text[..m.start()], line, &text[m.end()..]);
    }
    if let Some(m) = re.find(text) {
        return format!("{}{}{}", &text[..m.start()], line, &text[m.end()..]);
    }
    let mut t = text.to_string();
    if !t.ends_with('\n') {
        t.push('\n');
    }
    t.push_str(&line);
    t.push('\n');
    t
}

fn ext_regex(name: &str) -> Regex {
    Regex::new(&format!(
        r#"(?m)^[ \t]*(;?)[ \t]*extension[ \t]*=[ \t]*"?(php_)?{}(\.dll)?"?[ \t]*$"#,
        regex::escape(name)
    ))
    .unwrap()
}

/// Danh sách extension có trong ext/ và trạng thái bật/tắt.
pub fn list_extensions(php_dir: &Path) -> Result<Vec<(String, bool)>> {
    let text = std::fs::read_to_string(ini_path(php_dir)).unwrap_or_default();
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(php_dir.join("ext")) {
        for e in rd.flatten() {
            let f = e.file_name().to_string_lossy().to_string();
            if let Some(n) = f.strip_prefix("php_").and_then(|x| x.strip_suffix(".dll")) {
                if n == "opcache" {
                    continue; // zend_extension, xử lý riêng
                }
                let on = ext_regex(n).captures(&text).map(|c| c[1].is_empty()).unwrap_or(false);
                out.push((n.to_string(), on));
            }
        }
    }
    out.sort();
    Ok(out)
}

pub fn set_extension(php_dir: &Path, name: &str, on: bool) -> Result<()> {
    let ini = ini_path(php_dir);
    let text = std::fs::read_to_string(&ini).unwrap_or_default();
    std::fs::write(&ini, toggle_extension(&text, name, on))?;
    Ok(())
}

pub fn toggle_extension(text: &str, name: &str, on: bool) -> String {
    let re = ext_regex(name);
    let line = format!("{}extension={name}", if on { "" } else { ";" });
    if let Some(m) = re.find(text) {
        format!("{}{}{}", &text[..m.start()], line, &text[m.end()..])
    } else if on {
        let mut t = text.to_string();
        if !t.ends_with('\n') {
            t.push('\n');
        }
        t.push_str(&line);
        t.push('\n');
        t
    } else {
        text.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directive() {
        let t = "[PHP]\n;memory_limit = 128M\nmemory_limit = 128M\n;date.timezone =\n";
        let t = set_directive(t, "memory_limit", "512M");
        assert!(t.contains("\nmemory_limit = 512M\n"));
        assert!(t.contains(";memory_limit = 128M"));
        let t = set_directive(&t, "date.timezone", "Asia/Ho_Chi_Minh");
        assert!(t.contains("date.timezone = Asia/Ho_Chi_Minh"));
        let t = set_directive(&t, "new.key", "1");
        assert!(t.ends_with("new.key = 1\n"));
    }

    #[test]
    fn ext_toggle() {
        let t = ";extension=curl\nextension=php_gd.dll\n";
        let t = toggle_extension(t, "curl", true);
        assert!(t.starts_with("extension=curl\n"));
        let t = toggle_extension(&t, "gd", false);
        assert!(t.contains(";extension=gd"));
        let t = toggle_extension(&t, "redis", true);
        assert!(t.ends_with("extension=redis\n"));
        // không nhầm pdo_mysql với mysqli
        let t2 = toggle_extension(";extension=pdo_mysql\n;extension=mysqli\n", "mysqli", true);
        assert_eq!(t2, ";extension=pdo_mysql\nextension=mysqli\n");
    }
}
