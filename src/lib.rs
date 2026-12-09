//! Rustagon - a Laragon-style local PHP development environment, written in Rust.
//!
//! Folder layout (portable, like Laragon):
//! ```text
//! C:\rustagon\
//!   rustagon.exe, rgn.exe, rustagon.toml, catalog.toml
//!   bin\<kind>\<version>\     (php, nginx, apache, frankenphp, mariadb, ...)
//!   bin\shims\                (php.cmd, composer.cmd, node.cmd ... - add to PATH)
//!   etc\                      (generated config: nginx, apache, caddy, ssl, apps)
//!   www\                      (each sub folder = one site  <name>.test)
//!   data\                     (MariaDB/MySQL/PostgreSQL/Redis/Mailpit data)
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
