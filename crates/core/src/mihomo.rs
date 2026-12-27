//! Зафиксированная версия сетевого ядра.

pub const VERSION: &str = "v1.19.36";

/// SHA-256 файла mihomo.exe из официального архива `mihomo-windows-amd64-v1-v1.19.36.zip`.
pub const EXE_SHA256: &str = "2f36ba5c4168001334f949a3017a6baed7a31dafe106a0d5ac3f492eb1cebcad";

/// Так представляется само ядро, когда загружает подписки: панели отвечают на него форматом Clash.
pub fn user_agent() -> String {
    format!("clash.meta/{VERSION}")
}
