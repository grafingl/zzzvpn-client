//! Вкладывает в программу значки и сведения о ней.

use std::io;

use zonevpn_core::APP_NAME;

fn main() -> io::Result<()> {
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return Ok(());
    }
    println!("cargo::rerun-if-changed=assets");
    winresource::WindowsResource::new()
        .set_language(0x0419)
        .set("ProductName", APP_NAME)
        .set("FileDescription", APP_NAME)
        .set_icon_with_id("assets/app.ico", "1")
        .set_icon_with_id("assets/disconnected.ico", "2")
        .set_icon_with_id("assets/connected.ico", "3")
        .compile()
}
