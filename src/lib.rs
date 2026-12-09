//! Rustagon — môi trường phát triển PHP cục bộ kiểu Laragon, viết bằng Rust.
//!
//! Cấu trúc thư mục (giống Laragon, portable):
//! ```text
//! C:\rustagon\
//!   rustagon.exe, rgn.exe, rustagon.toml, catalog.toml
//!   bin\<kind>\<version>\     (php, nginx, apache, frankenphp, mariadb, ...)
//!   bin\shims\                (php.cmd, composer.cmd, node.cmd ... — thêm vào PATH)
//!   etc\                      (cấu hình sinh tự động: nginx, apache, caddy, ssl, apps)
//!   www\                      (mỗi thư mục con = 1 site  <tên>.test)
//!   data\                     (dữ liệu MariaDB/MySQL/PostgreSQL/Redis/Mailpit)
//!   logs\, tmp\
//! ```

pub mod catalog;
pub mod config;
pub mod core;
pub mod download;
pub mod log;
pub mod paths;
pub mod phpini;
pub mod platform;
pub mod quickapp;
pub mod services;
pub mod ssl;
pub mod supervisor;
pub mod vhost;

pub use crate::core::Core;
