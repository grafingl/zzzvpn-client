//! Capability probe only. No request for location, prompt for permission,
//! provider activation, attempt to displace another provider or fabricated fix.
use windows::{
    Foundation::Metadata::ApiInformation,
    Win32::{
        Foundation::{APPMODEL_ERROR_NO_PACKAGE, ERROR_INSUFFICIENT_BUFFER},
        Storage::Packaging::Appx::GetCurrentPackageFullName,
        System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    },
    core::HSTRING,
};
#[derive(PartialEq, Eq)]
enum Package {
    Absent,
    Present,
    Unknown,
}
fn describe(api: Option<bool>, package: Package) -> String {
    let api = match api {
        Some(false) => "API поставщика отсутствует в этой версии Windows.",
        Some(true) => "API поставщика доступен.",
        None => "Не удалось подтвердить наличие API поставщика.",
    };
    let package = match package {
        Package::Absent => "Агент не упакован с runFullTrust.",
        Package::Present => "Наличие пакета не подтверждает право runFullTrust.",
        Package::Unknown => "Возможность runFullTrust не подтверждена.",
    };
    format!("{api} {package} Нет разрешения Microsoft на эту функцию. Права и другие поставщики не менялись.")
}
pub fn probe() -> String {
    let mut len = 0u32;
    // SAFETY: passing no buffer queries only presence/length. The package
    // identity itself is neither read nor stored.
    let package = match unsafe { GetCurrentPackageFullName(&mut len, None) } {
        APPMODEL_ERROR_NO_PACKAGE => Package::Absent,
        ERROR_INSUFFICIENT_BUFFER if len > 0 => Package::Present,
        _ => Package::Unknown,
    };
    // SAFETY: this is the agent thread. Balance only our own successful init.
    let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
    let api =
        ApiInformation::IsTypePresent(&HSTRING::from("Windows.Devices.Geolocation.Provider.GeolocationProvider")).ok();
    if initialized {
        unsafe { RoUninitialize() };
    }
    // This distribution has no approved LAF token. Do not query or change
    // the user's precise location or start a provider to discover contention.
    describe(api, package)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn presence_is_not_consent_or_permission() {
        for api in [Some(false), None, Some(true)] {
            for p in [Package::Absent, Package::Present, Package::Unknown] {
                assert!(describe(api, p).contains("Нет разрешения Microsoft"));
            }
        }
    }
}
