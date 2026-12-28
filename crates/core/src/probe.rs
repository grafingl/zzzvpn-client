//! Candidate checks use a private select group never referenced by user
//! traffic. Each worker owns a separate selector. B always has dialer-proxy.
use crate::{
    config::{self, Endpoints, Mode},
    profile::Id,
    server::{Route, Server},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const SLOTS: usize = 3;
pub const CAP: usize = 2048;
pub const DESTINATION: &str = "https://cp.cloudflare.com/generate_204";
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Role {
    #[default]
    Single,
    Entry(Id),
    Exit(Id),
}
impl Role {
    pub fn fixed(self) -> Option<Id> {
        match self {
            Self::Entry(id) | Self::Exit(id) => Some(id),
            Self::Single => None,
        }
    }
    pub fn pair(self, id: Id) -> (Option<Id>, Id) {
        match self {
            Self::Entry(b) => (Some(id), b),
            Self::Exit(a) => (Some(a), id),
            Self::Single => (None, id),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: Id,
    pub server: Server,
}
pub fn version(server: &Server) -> u64 {
    let bytes = serde_json::to_vec(server.options()).expect("validated JSON");
    u64::from_le_bytes(Sha256::digest(bytes)[..8].try_into().unwrap())
}
impl Node {
    pub fn key(&self) -> String {
        format!("n{:x}-{:016x}", self.id, version(&self.server))
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Batch {
    pub token: u64,
    pub role: Role,
    pub ids: Vec<Id>,
    pub nodes: Vec<Node>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Measured(u32),
    Timeout,
    Unavailable,
    Cancelled,
    SameNode,
    NeedUdp,
    Protected,
    Missing,
    Unsupported,
    Changed,
    Busy,
    Tls,
}
impl Outcome {
    pub fn label(self) -> String {
        match self {
            Self::Measured(n) if n > 0 => format!("{n} мс"),
            Self::Timeout => "Тайм-аут".into(),
            Self::Cancelled => "Отменено".into(),
            _ => "Недоступен".into(),
        }
    }
    pub fn reason(self) -> &'static str {
        match self {
            Self::Measured(_) => "HTTPS через проверяемый маршрут до cp.cloudflare.com, с установкой TLS",
            Self::Timeout => "Ответ не получен за 5 секунд",
            Self::Unavailable => "Ядро не получило подтверждённый ответ HTTPS",
            Self::Cancelled => "Проверка отменена",
            Self::SameNode => "Вход и выход должны быть разными",
            Self::NeedUdp => "Выходу нужен вход с поддержкой UDP",
            Self::Protected => "Kill Switch не разрешает обращение к этому входу",
            Self::Missing => "Сначала выберите второй узел",
            Self::Unsupported => "Для этого транспорта невозможно безопасно проверить маршрут",
            Self::Changed => "Конфигурация изменилась. Проверьте после следующего подключения или отключения",
            Self::Busy => "Идёт смена подключения или другая проверка",
            Self::Tls => "Проверка отключена для узла без проверки сертификата",
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub token: u64,
    pub done: Vec<(Id, Outcome, u64)>,
    pub finished: bool,
    pub error: Option<Outcome>,
}
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    nodes: BTreeMap<Id, Node>,
}
impl Catalog {
    pub fn new(nodes: Vec<Node>) -> Self {
        Self { nodes: nodes.into_iter().take(CAP).map(|n| (n.id, n)).collect() }
    }
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
    /// Recover only a unique, still present configuration. A deleted,
    /// ambiguous or replaced subscription entry must not be reactivated.
    pub fn unique_id(&self, server: &Server) -> Option<Id> {
        let mut matches = self.nodes.values().filter(|n| n.server.options() == server.options());
        let id = matches.next()?.id;
        matches.next().is_none().then_some(id)
    }
    fn passive(n: &Node) -> bool {
        // Only lazy transports. Never put eager sessions or persistent peers
        // in a candidate catalog.
        matches!(
            n.server.options().get("type").and_then(Value::as_str),
            Some(
                "http"
                    | "socks5"
                    | "ss"
                    | "ssr"
                    | "trojan"
                    | "vmess"
                    | "vless"
                    | "anytls"
                    | "snell"
                    | "hysteria2"
                    | "tuic"
            )
        )
    }
    fn allowed(n: &Node) -> bool {
        !n.server.options().iter().any(|(key, value)| {
            matches!(key.to_ascii_lowercase().replace(['-', '_'], "").as_str(), "skipcertverify" | "insecure")
                && (value == true || value == "true" || value == 1)
        })
    }

    pub fn attach(&self, config: &mut Value) {
        let Some(proxies) = config["proxies"].as_array_mut() else { return };
        let mut keys = Vec::new();
        for n in self.nodes.values().filter(|n| Self::passive(n) && Self::allowed(n)) {
            let name = n.key();
            let mut first = n.server.options().clone();
            first.insert("name".into(), json!(&name));
            keys.push(name.clone());
            proxies.push(Value::Object(first.clone()));
            for slot in 0..SLOTS {
                let mut exit = first.clone();
                exit.insert("name".into(), json!(format!("test-{slot}-{name}")));
                exit.insert("dialer-proxy".into(), json!(format!("test-in-{slot}")));
                proxies.push(Value::Object(exit));
            }
        }
        if keys.is_empty() {
            return;
        }
        config["proxy-groups"] = Value::Array(
            (0..SLOTS)
                .map(|i| {
                    json!({
                        "name":format!("test-in-{i}"),"type":"select","proxies":keys,"hidden":true
                    })
                })
                .collect(),
        );
    }

    /// Disconnected only. No listener for traffic, no DNS listener, no TUN
    /// and no default path. All requests go through the authenticated API.
    pub fn offline_config(&self, ports: &Endpoints) -> Option<Value> {
        let node = self.nodes.values().find(|n| Self::passive(n) && Self::allowed(n))?;
        let mut config = config::build_route(&Route::single(node.server.clone()), Mode::Proxy, ports, false);
        config["mixed-port"] = json!(0);
        config["proxies"] = json!([]);
        config["rules"] = json!(["MATCH,REJECT"]);
        config["dns"] = json!({"enable":false});
        self.attach(&mut config);
        Some(config)
    }

    pub fn paths(&self, batch: &Batch, active: Option<&Route>, guarded: bool) -> Vec<(Id, Result<Path, Outcome>)> {
        use crate::server::RouteError;
        let expected: BTreeMap<Id, u64> = batch.nodes.iter().map(|n| (n.id, version(&n.server))).collect();
        let select = |id: Id| {
            let n = self.nodes.get(&id).ok_or(if id == 0 { Outcome::Missing } else { Outcome::Changed })?;
            if expected.get(&id) != Some(&version(&n.server)) {
                return Err(Outcome::Changed);
            }
            if !Self::allowed(n) {
                return Err(Outcome::Tls);
            }
            if !Self::passive(n) {
                return Err(Outcome::Unsupported);
            }
            Ok(n)
        };
        let build = |id| {
            let (a, b) = batch.role.pair(id);
            if batch.role.fixed() == Some(0) {
                return Err(Outcome::Missing);
            }
            let exit = select(b)?;
            let entry = a.map(select).transpose()?;
            if let Some(first) = entry {
                Route::double(first.server.clone(), exit.server.clone()).map_err(|why| match why {
                    RouteError::Same => Outcome::SameNode,
                    RouteError::Udp => Outcome::NeedUdp,
                    _ => Outcome::Unsupported,
                })?;
                if matches!(exit.server.options().get("type").and_then(Value::as_str), Some("tuic" | "hysteria2"))
                    && exit.server.endpoint().0.parse::<std::net::IpAddr>().is_err()
                {
                    return Err(Outcome::Unsupported);
                }
            }
            let first = &entry.unwrap_or(exit).server;
            if let Some(live) = active {
                if live.is_double() && (entry.is_none() || first.same_node(live.exit())) {
                    return Err(Outcome::Unsupported);
                }
                if guarded && live.first().options() != first.options() {
                    return Err(Outcome::Protected);
                }
            } else if guarded {
                return Err(Outcome::Protected);
            }
            Ok(Path { entry: entry.map(Node::key), exit: exit.key() })
        };
        let mut used = BTreeSet::new();
        batch.ids.iter().copied().take(CAP).filter(|id| used.insert(*id)).map(|id| (id, build(id))).collect()
    }
}
#[derive(Clone, Debug)]
pub struct Path {
    pub entry: Option<String>,
    pub exit: String,
}
impl Path {
    pub fn test_name(&self, slot: usize) -> String {
        if self.entry.is_some() { format!("test-{slot}-{}", self.exit) } else { self.exit.clone() }
    }
}
