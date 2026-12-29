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
pub mod probe;
pub mod profile;
pub mod routing;
pub mod server;
pub mod subscription;
pub mod timezone;
pub mod wireguard;

/// Название программы. Отсюда его берут окно, служба, канал, папки и установщик.
pub const APP_NAME: &str = "ZZZvpn";

/// Cargo owns the numeric version. The UI omits a zero patch.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub fn display_version() -> &'static str {
    if env!("CARGO_PKG_VERSION_PATCH") == "0" {
        concat!(env!("CARGO_PKG_VERSION_MAJOR"), ".", env!("CARGO_PKG_VERSION_MINOR"))
    } else {
        VERSION
    }
}

#[cfg(windows)]
pub mod installed;
