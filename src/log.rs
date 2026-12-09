//! Log đơn giản: ring buffer trong RAM (hiển thị ở GUI) + ghi ra logs/rustagon.log.

use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

const MAX_LINES: usize = 2000;

struct Sink {
    lines: VecDeque<String>,
    file: Option<PathBuf>,
    echo: bool,
}

fn sink() -> &'static Mutex<Sink> {
    static S: OnceLock<Mutex<Sink>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(Sink {
            lines: VecDeque::new(),
            file: None,
            echo: false,
        })
    })
}

/// Gọi một lần khi khởi động.
pub fn init(file: PathBuf, echo_stdout: bool) {
    let mut s = sink().lock().unwrap();
    s.file = Some(file);
    s.echo = echo_stdout;
}

pub fn write(level: &str, msg: &str) {
    let ts = time::OffsetDateTime::now_local()
        .unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    let line = format!(
        "{:02}:{:02}:{:02} [{level}] {msg}",
        ts.hour(),
        ts.minute(),
        ts.second()
    );
    let mut s = sink().lock().unwrap();
    if s.echo {
        println!("{line}");
    }
    if let Some(f) = &s.file {
        if let Ok(mut fh) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
            let _ = writeln!(fh, "{line}");
        }
    }
    s.lines.push_back(line);
    while s.lines.len() > MAX_LINES {
        s.lines.pop_front();
    }
}

pub fn lines() -> Vec<String> {
    sink().lock().unwrap().lines.iter().cloned().collect()
}

pub fn clear() {
    sink().lock().unwrap().lines.clear();
}

#[macro_export]
macro_rules! info { ($($t:tt)*) => { $crate::log::write("INFO", &format!($($t)*)) } }
#[macro_export]
macro_rules! warn { ($($t:tt)*) => { $crate::log::write("WARN", &format!($($t)*)) } }
#[macro_export]
macro_rules! error { ($($t:tt)*) => { $crate::log::write("ERROR", &format!($($t)*)) } }
