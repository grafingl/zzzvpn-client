//! Причины неудачи, понятные пользователю.

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
    #[error("Сервер не прошёл проверку: его сертификат не совпадает с указанным в ссылке. Подключение отменено")]
    WrongFingerprint,
    #[error("Сертификат сервера не прошёл проверку. Подключение отменено")]
    UntrustedCertificate,
    #[error("Сервер отклонил вход: возможно, ссылка устарела")]
    Rejected,
    #[error("Адрес сервера не найден. Проверьте интернет и ссылку")]
    AddressNotFound,
    #[error("Сервер не отвечает. Проверьте интернет или выберите другой сервер")]
    Unreachable,
    #[error("Настройки этого сервера не подходят. Добавьте его заново")]
    BadServer,
    #[error("Не удалось изменить системный прокси Windows. Попробуйте режим «TUN»")]
    SystemProxy,
    #[error("Не удалось защитить соединение от утечек. Перезагрузите компьютер и попробуйте снова")]
    LeakProtection,
    #[error("Файлы программы повреждены. Установите её заново")]
    DamagedInstallation,
    #[error("Не удалось запустить VPN. Перезагрузите компьютер и попробуйте снова")]
    CoreNotStarted,
    #[error("Ядро не подтвердило профиль маршрутизации. Проверьте правила, базы и режим защиты.")]
    Routing,
}

impl Failure {
    /// Распознаёт причину в сообщении ядра.
    pub fn from_core_message(message: &str) -> Option<Self> {
        const SIGNS: [(&str, Failure); 8] = [
            ("fingerprints do not match", Failure::WrongFingerprint),
            ("failed to verify certificate", Failure::UntrustedCertificate),
            ("authentication failed", Failure::Rejected),
            ("dns resolve failed", Failure::AddressNotFound),
            ("connect error", Failure::Unreachable),
            ("deadline exceeded", Failure::Unreachable),
            ("Parse config error", Failure::BadServer),
            ("Start TUN listening error", Failure::CoreNotStarted),
        ];
        SIGNS.iter().find(|(sign, _)| message.contains(sign)).map(|(_, failure)| *failure)
    }

    /// Повторять попытку бессмысленно: сервер ответил, но не подошёл.
    pub fn is_final(self) -> bool {
        !matches!(self, Self::Unreachable | Self::AddressNotFound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_core_messages() {
        for (message, failure) in [
            ("CRYPTO_ERROR 0x12a (local): certificate fingerprints do not match", Failure::WrongFingerprint),
            ("a:1 connect error: certificate fingerprints do not match", Failure::WrongFingerprint),
            (
                "tls: failed to verify certificate: x509: certificate signed by unknown authority",
                Failure::UntrustedCertificate,
            ),
            ("authentication failed, status code: 404", Failure::Rejected),
            ("a:1 connect error: REALITY authentication failed", Failure::Rejected),
            ("a:1 connect error: dns resolve failed: couldn't find ip", Failure::AddressNotFound),
            ("a:1 connect error: dial tcp a:1: connect: connection refused", Failure::Unreachable),
            ("context deadline exceeded", Failure::Unreachable),
        ] {
            assert_eq!(Failure::from_core_message(message), Some(failure), "{message}");
        }
        assert_eq!(Failure::from_core_message("[TUN] default interface changed"), None);
    }

    #[test]
    fn only_network_problems_are_retried() {
        assert!(Failure::WrongFingerprint.is_final() && Failure::Rejected.is_final());
        assert!(!Failure::Unreachable.is_final() && !Failure::AddressNotFound.is_final());
    }
}
