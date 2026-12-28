fn main() -> std::io::Result<()> {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return Ok(());
    }
    winresource::WindowsResource::new()
        .set_language(0x0419)
        .set("ProductName", zzzvpn_core::APP_NAME)
        .set("ProductVersion", zzzvpn_core::display_version())
        .set("FileVersion", &format!("{}.0", zzzvpn_core::VERSION))
        .set("FileDescription", "Служба ZZZvpn")
        .set_icon("../app/assets/app.ico")
        .compile()
}
