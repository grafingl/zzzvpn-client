//! Логика программы, не зависящая от интерфейса и Windows.

pub mod config;
pub mod country;
pub mod failure;
pub mod geo;
pub mod http;
pub mod import;
pub mod ipc;
pub mod journal;
pub mod link;
pub mod mihomo;
pub mod profile;
pub mod server;
pub mod subscription;
pub mod timezone;

/// Название программы. Отсюда его берут окно, служба, канал, папки и установщик.
pub const APP_NAME: &str = "ZoneVPN";
