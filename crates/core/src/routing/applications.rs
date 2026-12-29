//! Local application exceptions. They never come from subscriptions, URLs or
//! remote rule documents. Only active paths are sent to the Windows service.
use super::{Bundle, Library, Result, Stamp};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const LIMIT: usize = 128;
const BAD_PATH: &str = "Выберите локальный файл .exe с полным путём к нему.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct Executable(String);

impl TryFrom<String> for Executable {
    type Error = String;

    fn try_from(path: String) -> Result<Self> {
        let bytes = path.as_bytes();
        if bytes.len() < 8
            || path.encode_utf16().count() > 2048
            || !bytes[0].is_ascii_alphabetic()
            || &bytes[1..3] != b":\\"
            || !bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".exe")
            || path[3..].contains(['/', ':', '*', '?', '<', '>', '"', '|'])
            || path.chars().any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
            || path[3..].split('\\').any(|p| p.is_empty() || p.ends_with(['.', ' ']) || p.encode_utf16().count() > 255)
        {
            return Err(BAD_PATH.into());
        }
        let name = path.rsplit('\\').next().unwrap_or_default();
        if name.len() <= 4 {
            return Err(BAD_PATH.into());
        }
        if ["ZZZvpn.exe", "ZZZvpn Service.exe", "mihomo.exe", "ZZZvpn-Setup.exe", "ZZZvpn-Remove.exe"]
            .iter()
            .any(|item| name.eq_ignore_ascii_case(item))
        {
            return Err("Компоненты ZZZvpn нельзя добавить в обход VPN.".into());
        }
        Ok(Self(path))
    }
}

impl Executable {
    pub fn path(&self) -> &str {
        &self.0
    }
    pub fn name(&self) -> &str {
        self.0.rsplit('\\').next().unwrap_or(&self.0)
    }
    pub(super) fn rule(&self) -> String {
        if !self.0.contains(',') {
            return format!("PROCESS-PATH,{},DIRECT", self.0);
        }
        // Commas delimit fields in the rule grammar. For those filenames only,
        // encode a fully anchored literal. Never interpret a user's path as regex.
        let mut literal = String::from(r"\A");
        for ch in self.0.chars() {
            if ch == ',' {
                literal.push_str(r"\x2c");
                continue;
            }
            if r"\.^$|()[]{}*+?".contains(ch) {
                literal.push('\\');
            }
            literal.push(ch);
        }
        format!(r"PROCESS-PATH-REGEX,{literal}\z,DIRECT")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Application {
    pub exe: Executable,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub id: u64,
    pub bundle: Bundle,
}

impl Selection {
    pub fn stamp(&self) -> Stamp {
        Stamp { id: self.id, fingerprint: self.bundle.fingerprint(), label: self.bundle.label() }
    }
}
/// Keep the old profile-only wire shape. An old service cannot accept an
/// application selection as a profile without the executable exceptions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum RoutingSelection {
    Profile(Selection),
    Applications { profile: Option<Selection>, applications: Vec<Executable> },
}

impl RoutingSelection {
    pub fn profile(&self) -> Option<&Selection> {
        match self {
            Self::Profile(p) => Some(p),
            Self::Applications { profile, .. } => profile.as_ref(),
        }
    }
    pub fn applications(&self) -> &[Executable] {
        match self {
            Self::Profile(_) => &[],
            Self::Applications { applications, .. } => applications,
        }
    }
    pub fn explicit_direct(&self) -> bool {
        !self.applications().is_empty() || self.profile().is_some_and(|p| p.bundle.model.explicit_direct())
    }
    pub fn stamp(&self) -> Stamp {
        let profile = self.profile();
        let applications = self.applications();
        let id = profile.map_or(0, |p| p.id);
        let mut label = profile.map_or_else(|| "Приложения".to_owned(), |p| p.bundle.label());
        let mut fingerprint = profile.map_or_else(String::new, |p| p.bundle.fingerprint());
        if !applications.is_empty() {
            let mut hash = Sha256::new();
            hash.update(b"zzzvpn-applications-v1\0");
            hash.update(fingerprint.as_bytes());
            for exe in applications {
                hash.update([0]);
                hash.update(exe.path().as_bytes());
            }
            fingerprint = format!("{:x}", hash.finalize());
            label = if profile.is_some() {
                format!("{label} · Приложения ({})", applications.len())
            } else {
                format!("{label} ({})", applications.len())
            };
        }
        Stamp { id, fingerprint, label }
    }

    pub(super) fn check_applications(&self) -> Result<()> {
        if let Self::Applications { applications, .. } = self {
            if applications.is_empty() || applications.len() > LIMIT {
                return Err("В списке обхода VPN должно быть от 1 до 128 приложений.".into());
            }
            let mut seen = std::collections::BTreeSet::new();
            if applications.iter().any(|e| !seen.insert(e.path().to_lowercase())) {
                return Err("В списке приложений есть повторяющиеся пути.".into());
            }
        }
        if self.profile().is_some_and(|p| p.id == 0) {
            return Err("Профиль не сохранён.".into());
        }
        Ok(())
    }
}

impl Library {
    pub fn enabled_apps(&self) -> usize {
        self.applications.iter().filter(|a| a.enabled).count()
    }
    pub fn explicit_direct(&self) -> bool {
        self.enabled_apps() > 0
            || self.enabled.and_then(|id| self.get(id)).is_some_and(|p| p.bundle.model.explicit_direct())
    }
    pub fn has_direct(&self) -> bool {
        self.enabled_apps() > 0 || self.enabled.and_then(|id| self.get(id)).is_some_and(|p| p.bundle.model.has_direct())
    }
    pub fn add_applications(&mut self, paths: Vec<Executable>, enabled: bool) -> Result<usize> {
        let mut known: std::collections::BTreeSet<_> =
            self.applications.iter().map(|a| a.exe.path().to_lowercase()).collect();
        let new: Vec<_> = paths.into_iter().filter(|p| known.insert(p.path().to_lowercase())).collect();
        if new.is_empty() {
            return Err("Эти приложения уже есть в списке.".into());
        }
        if self.applications.len() + new.len() > LIMIT {
            return Err("Можно добавить до 128 приложений. Удалите ненужные и повторите.".into());
        }
        let count = new.len();
        self.applications.extend(new.into_iter().map(|exe| Application { exe, enabled }));
        Ok(count)
    }
    /// The local EXE overlay is separate from the portable profile.
    pub fn selected(&self) -> Option<Selection> {
        let id = self.enabled?;
        Some(Selection { id, bundle: self.get(id)?.bundle.clone() })
    }
    pub fn effective(&self) -> Option<RoutingSelection> {
        let profile = self.selected();
        if self.enabled.is_some() && profile.is_none() {
            return None;
        }
        let applications: Vec<_> = self.applications.iter().filter(|a| a.enabled).map(|a| a.exe.clone()).collect();
        if applications.is_empty() {
            profile.map(RoutingSelection::Profile)
        } else {
            Some(RoutingSelection::Applications { profile, applications })
        }
    }
}
