//! Вкладывает в программу значки и сведения о ней.

use std::io;

use zzzvpn_core::APP_NAME;

fn main() -> io::Result<()> {
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return Ok(());
    }
    println!("cargo::rerun-if-changed=assets");
    let installer = std::env::var_os("CARGO_FEATURE_INSTALLER").is_some();
    let remover = std::env::var_os("CARGO_FEATURE_UNINSTALLER").is_some();
    for (enabled, name, file) in
        [(installer, "ZZZVPN_PACKAGE", "engine.bin"), (installer || remover, "ZZZVPN_HELPER", "helper.bin")]
    {
        if !enabled {
            continue;
        }
        println!("cargo::rerun-if-env-changed={name}");
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join(file);
        if let Some(payload) = std::env::var_os(name) {
            let path = std::path::PathBuf::from(payload);
            println!("cargo::rerun-if-changed={}", path.display());
            std::fs::copy(path, out)?;
        } else if std::env::var("PROFILE").as_deref() == Ok("release") {
            return Err(io::Error::other("Build setup with build.ps1 or build.sh"));
        } else {
            std::fs::write(out, b"")?;
        }
    }
    let description = if installer {
        "Установка ZZZvpn"
    } else if remover {
        "Удаление ZZZvpn"
    } else if std::env::var_os("CARGO_FEATURE_DEMO_ONLY").is_some() {
        "ZZZvpn · Демо без VPN"
    } else {
        APP_NAME
    };
    // Explorer and installed shortcuts use the first group. The tray picks
    // groups 2 and 3 explicitly, independently of the client artwork.
    let icon = if remover && !installer { "assets/app.ico" } else { "assets/client.ico" };
    winresource::WindowsResource::new()
        .set_language(0x0419)
        .set("ProductName", APP_NAME)
        .set("ProductVersion", zzzvpn_core::display_version())
        .set("FileVersion", &format!("{}.0", zzzvpn_core::VERSION))
        .set("FileDescription", description)
        .set_icon_with_id(icon, "1")
        .set_icon_with_id("assets/disconnected.ico", "2")
        .set_icon_with_id("assets/connected.ico", "3")
        .compile()
}
