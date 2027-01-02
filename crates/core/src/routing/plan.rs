use super::database::{Database, database, domain_rule};
use super::{Bundle, MAX_RECORDS, Model, Result, safe_text};
use crate::{
    config::{self, Endpoints, Mode},
    server::Route,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::net::IpAddr;

const RESERVED: &[&str] = &[
    "ipwho.is",
    "api.ip.sb",
    "ifconfig.co",
    "get.geojs.io",
    "cp.cloudflare.com",
    "www.gstatic.com",
    "www.msftconnecttest.com",
    "cloudflare-dns.com",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// True only when direct exceptions are forbidden, including app paths.
    pub kill_switch: bool,
    pub allow_lan: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Reject,
    Vpn,
    Direct,
}
impl Decision {
    pub fn label(self) -> &'static str {
        match self {
            Self::Reject => "Блокировать",
            Self::Vpn => "Через VPN",
            Self::Direct => "Напрямую",
        }
    }
    fn target(self) -> &'static str {
        match self {
            Self::Reject => "REJECT",
            Self::Vpn => "vpn",
            Self::Direct => "DIRECT",
        }
    }
    fn parse(value: &str) -> Result<Self> {
        match value {
            "block" => Ok(Self::Reject),
            "proxy" => Ok(Self::Vpn),
            "direct" => Ok(Self::Direct),
            _ => Err("Неверное действие RouteOrder.".into()),
        }
    }
}
#[derive(Debug, Clone)]
struct Group {
    action: Decision,
    sites: Vec<String>,
    ips: Vec<String>,
}
#[derive(Debug, Clone)]
pub struct Plan {
    groups: Vec<Group>,
    model: Option<Model>,
    applications: Vec<super::Executable>,
    addresses: BTreeMap<String, String>,
    fallback: Decision,
    allow_lan: bool,
}
fn address(value: &str) -> Result<String> {
    let err = "Неверный IP-адрес или размер сети CIDR.";
    let (a, b) = value.split_once('/').map_or((value, None), |(a, b)| (a, Some(b)));
    let ip = a.parse::<IpAddr>().map_err(|_| err)?;
    let bits = if ip.is_ipv4() { 32 } else { 128u8 };
    let size = b.map(|v| v.parse::<u8>()).transpose().map_err(|_| err)?.unwrap_or(bits);
    if size > bits {
        return Err(err.into());
    }
    Ok(format!("{ip}/{size}"))
}
fn expand(list: &[String], sites: bool, db: &Database, count: &mut usize) -> Result<Vec<String>> {
    let mut group = Vec::new();
    for token in list {
        if let Some(key) = token.strip_prefix(if sites { "geosite:" } else { "geoip:" }) {
            if key.is_empty()
                || key.len() > 96
                || !key.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
            {
                return Err("Не поддерживается фильтр внутри категории.".into());
            }
            let items = db
                .get(&key.to_ascii_lowercase())
                .filter(|g| !g.is_empty())
                .ok_or_else(|| format!("В указанной базе отсутствует категория {token}."))?;
            *count += items.len();
            if *count > MAX_RECORDS {
                return Err("Слишком много правил после раскрытия категорий.".into());
            }
            group.extend_from_slice(items);
        } else if sites {
            let (kind, s) = match token.split_once(':') {
                Some(("domain", s)) => (2, s),
                Some(("full", s)) => (3, s),
                Some(("regexp", s)) => (1, s),
                Some(("keyword", s)) => (0, s),
                None => (2, token.as_str()),
                _ => return Err("Ожидается имя домена, geosite, full, domain, keyword или regexp.".into()),
            };
            group.push(domain_rule(kind, s)?);
            *count += 1;
        } else {
            group.push(address(token)?);
            *count += 1;
        }
    }
    Ok(group)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Normal,
    Guarded,
    Checking,
    DirectOnly,
}

impl Policy {
    pub fn check(self, m: &Model) -> Result<()> {
        if self.kill_switch && m.has_direct() {
            return Err(
                "Строгий Kill Switch запрещает прямые правила. Выберите «С маршрутизацией» в настройках соединения."
                    .into(),
            );
        }
        if !self.allow_lan
            && m.direct_sites
                .iter()
                .chain(&m.direct_ip)
                .any(|s| s.eq_ignore_ascii_case("geosite:private") || s.eq_ignore_ascii_case("geoip:private"))
        {
            return Err("Правило private требует доступа к локальной сети. Настройки сети сохранены.".into());
        }
        Ok(())
    }
}

impl Plan {
    pub fn from_selection(selection: &super::RoutingSelection, policy: Policy) -> Result<Self> {
        selection.check_applications()?;
        if policy.kill_switch && !selection.applications().is_empty() {
            return Err("Строгий Kill Switch запрещает обход для приложений. Выберите «С маршрутизацией».".into());
        }
        let mut plan = match selection.profile() {
            Some(p) => Self::compile(&p.bundle, policy)?,
            None => Self {
                groups: Vec::new(),
                model: None,
                applications: Vec::new(),
                addresses: BTreeMap::new(),
                fallback: Decision::Vpn,
                allow_lan: policy.allow_lan,
            },
        };
        plan.applications = selection.applications().to_vec();
        Ok(plan)
    }
    pub fn compile(b: &Bundle, policy: Policy) -> Result<Self> {
        let m = &b.model;
        m.validate()?;
        if !safe_text(&b.variant) {
            return Err("Недопустимое название варианта.".into());
        }
        policy.check(m)?;
        if (b.data.sites.is_empty() != m.geosite.is_empty()) || (b.data.ips.is_empty() != m.geoip.is_empty()) {
            return Err("Нет полного комплекта баз по указанным источникам.".into());
        }
        let sites = database(&b.data.sites, true, m.use_chunk_files)?;
        let ips = database(&b.data.ips, false, m.use_chunk_files)?;
        let mut groups = Vec::new();
        let mut count = 0usize;
        for key in m.route_order.split('-') {
            let action = Decision::parse(key)?;
            let (s, i) = match action {
                Decision::Reject => (&m.block_sites, &m.block_ip),
                Decision::Vpn => (&m.proxy_sites, &m.proxy_ip),
                Decision::Direct => (&m.direct_sites, &m.direct_ip),
            };
            groups.push(Group {
                action,
                sites: expand(s, true, &sites, &mut count)?,
                ips: expand(i, false, &ips, &mut count)?,
            });
        }
        let mut addresses = m.dns_hosts.clone();
        let mut standard_cloudflare = false;
        for local in [true, false] {
            if let Some((url, addr)) = m.resolver(local)? {
                let url = super::public_url(&url)?;
                if let Some(url::Host::Domain(domain)) = url.host() {
                    let value = addr.to_string();
                    // The client uses this name for its own DNS bootstrap.
                    // Permit only the built-in address of the selected DoH service.
                    if url.as_str() == super::CLOUDFLARE_DOH && value == super::CLOUDFLARE_IP {
                        standard_cloudflare = true;
                    }
                    if addresses.insert(domain.to_owned(), value.clone()).is_some_and(|s| s != value) {
                        return Err("Адрес DNS противоречит DnsHosts.".into());
                    }
                }
            }
        }
        if addresses.keys().any(|name| {
            RESERVED.iter().any(|r| r.eq_ignore_ascii_case(name))
                && !(standard_cloudflare && name == "cloudflare-dns.com")
        }) {
            return Err("DnsHosts не может изменять служебный адрес ZZZvpn.".into());
        }
        let fallback = if m.global_proxy { Decision::Vpn } else { Decision::Direct };
        Ok(Self {
            groups,
            model: Some(m.clone()),
            applications: Vec::new(),
            addresses,
            fallback,
            allow_lan: policy.allow_lan,
        })
    }
    pub fn has_direct(&self) -> bool {
        !self.applications.is_empty() || self.model.as_ref().is_some_and(Model::has_direct)
    }
    pub fn explicit_direct(&self) -> bool {
        !self.applications.is_empty() || self.model.as_ref().is_some_and(Model::explicit_direct)
    }
    pub fn counts(&self) -> [usize; 3] {
        let mut totals = [0; 3];
        for g in &self.groups {
            totals[match g.action {
                Decision::Direct => 0,
                Decision::Vpn => 1,
                Decision::Reject => 2,
            }] = g.ips.len() + g.sites.len();
        }
        totals
    }
    pub fn check_route(&self, route: &Route) -> Result<()> {
        for host in [route.first().endpoint().0, route.exit().endpoint().0] {
            if self.addresses.keys().any(|k| k.eq_ignore_ascii_case(&host)) {
                return Err("DnsHosts не может изменять адрес узла VPN.".into());
            }
        }
        Ok(())
    }
    /// Preserve the LAN prelude, authentication, TUN, server bootstrap and
    /// dialer-proxy. Never append arbitrary model strings as a rule action.
    pub fn apply(&self, cfg: &mut Value, route: &Route) -> Result<()> {
        self.check_route(route)?;
        self.render(cfg, Scope::Normal)
    }

    /// The guarded path never turns a miss or an unsupported UDP transport
    /// into DIRECT. Only service probes use vpn before it has been confirmed.
    pub fn apply_routed(&self, cfg: &mut Value, route: &Route, checking: bool) -> Result<()> {
        self.check_route(route)?;
        self.render(cfg, if checking { Scope::Checking } else { Scope::Guarded })
    }

    pub fn direct_only(&self, mode: Mode, endpoints: &Endpoints) -> Result<Value> {
        if !self.explicit_direct() {
            return Err("В профиле нет явных прямых правил.".into());
        }
        let mut cfg = config::isolated(mode, endpoints);
        self.render(&mut cfg, Scope::DirectOnly)?;
        Ok(cfg)
    }

    fn render(&self, cfg: &mut Value, scope: Scope) -> Result<()> {
        let offline = matches!(scope, Scope::Checking | Scope::DirectOnly);
        let m = self.model.as_ref();
        if !self.applications.is_empty() {
            cfg["find-process-mode"] = json!("strict");
        }
        if !self.addresses.is_empty() {
            for (host, ip) in &self.addresses {
                cfg["hosts"][host] = json!(ip);
            }
        }
        let dns = &mut cfg["dns"];
        let mut domestic = None;
        if let Some(m) = m {
            dns["use-hosts"] = json!(true);
            dns["use-system-hosts"] = json!(false);
            dns["enhanced-mode"] = json!(if m.fake_dns { "fake-ip" } else { "redir-host" });
            dns["ipv6"] = json!(true);
            if let Some((remote, _)) = m.resolver(false)? {
                dns["nameserver"] = json!([format!("{remote}#vpn")]);
            }
            domestic = m.resolver(true)?.map(|(url, _)| url);
        }
        if offline {
            // Let TUN identify the domain without sending every lookup to
            // the direct resolver. An unmatched DNS query has no fallback.
            dns["use-system-hosts"] = json!(false);
            dns["enhanced-mode"] = json!("fake-ip");
            dns["fake-ip-filter"] = json!([]);
            dns["nameserver-policy"] = json!({});
            if scope == Scope::Checking {
                for host in RESERVED {
                    dns["nameserver-policy"][*host] = dns["nameserver"].clone();
                }
            }
            dns["nameserver"] = json!(["rcode://name_error"]);
            if scope == Scope::DirectOnly {
                dns["proxy-server-nameserver"] = json!(["rcode://name_error"]);
            }
            if self.explicit_direct() {
                let resolver = domestic.unwrap_or_else(|| "https://1.1.1.1/dns-query".into());
                dns["direct-nameserver"] = json!([format!("{resolver}#DIRECT")]);
                dns["direct-nameserver-follow-policy"] = json!(false);
            }
        } else if let Some(domestic) = domestic {
            let via = format!("{domestic}#vpn");
            dns["direct-nameserver"] = json!([via]);
            if m.is_some_and(|m| !m.direct_sites.is_empty()) {
                dns["nameserver-policy"]["rule-set:zzz-direct-sites"] = json!([via]);
            }
        }
        let mut providers = serde_json::Map::new();
        let mut list = cfg["rules"].as_array().cloned().ok_or("Нет базовых правил VPN.")?;
        let mut tail = list.split_off(list.len().checked_sub(2).ok_or("Нет правила по умолчанию.")?);
        let mut rules = Vec::new();
        let service_action = if scope == Scope::DirectOnly { Decision::Reject } else { Decision::Vpn };
        let service_checks = |rules: &mut Vec<Value>| {
            for host in RESERVED {
                guarded(rules, &format!("DOMAIN,{host}"), service_action, false);
            }
        };
        if self.applications.is_empty() {
            service_checks(&mut rules);
        }
        // While disconnected there is no blanket LAN or single-label allowance.
        // Loopback/DHCP are handled by the system guard, not by an Internet rule.
        if !offline {
            rules.append(&mut list);
        } else if !self.allow_lan {
            rules.extend(list.drain(..).filter(|rule| rule.as_str().is_some_and(|s| s.contains(",REJECT"))));
        }
        let strategy = m.map_or("AsIs", |m| m.domain_strategy.as_str());
        let application_offset = rules.len();
        let mut append = |g: &Group, site: bool| {
            let payload = if site { &g.sites } else { &g.ips };
            if payload.is_empty() {
                return;
            }
            let act = match g.action {
                Decision::Direct => "direct",
                Decision::Reject => "block",
                Decision::Vpn => "proxy",
            };
            let key = format!("zzz-{act}-{}", if site { "sites" } else { "ip" });
            let behavior = if site { "classical" } else { "ipcidr" };
            providers.insert(key.clone(), json!({"type":"inline","behavior":behavior,"payload":payload}));
            let action = if offline && g.action == Decision::Vpn { Decision::Reject } else { g.action };
            guarded(&mut rules, &format!("RULE-SET,{key}"), action, !site && strategy == "AsIs");
        };
        if strategy == "IPIfNonMatch" {
            for sites in [true, false] {
                for g in &self.groups {
                    append(g, sites);
                }
            }
        } else {
            for g in &self.groups {
                append(g, true);
                append(g, false);
            }
        }
        if !self.applications.is_empty() {
            // A selected browser can visit an IP-check site directly too.
            // Keep the LAN policy and the leading block group ahead of it.
            // Service checks are still forced through vpn before any profile
            // bypass; ZZZvpn's own components cannot be selected as apps.
            let mut at = application_offset;
            while rules.get(at).and_then(Value::as_str).is_some_and(|s| s.starts_with("RULE-SET,zzz-block-")) {
                at += 1;
            }
            if self.groups.first().is_some_and(|g| g.action == Decision::Reject && !g.ips.is_empty())
                && !rules[application_offset..at]
                    .iter()
                    .any(|r| r.as_str().is_some_and(|s| s.starts_with("RULE-SET,zzz-block-ip,")))
            {
                rules.insert(at, json!("RULE-SET,zzz-block-ip,REJECT,no-resolve"));
                at += 1;
            }
            let mut overrides: Vec<_> = self.applications.iter().map(|path| Value::String(path.rule())).collect();
            service_checks(&mut overrides);
            rules.splice(at..at, overrides);
        }
        if offline {
            rules.push(json!("MATCH,REJECT"));
        } else if scope == Scope::Normal && self.fallback == Decision::Direct {
            rules.push(json!("MATCH,DIRECT"));
        } else {
            // Empty JSONSUB deliberately preserves the connection's ordinary rules.
            rules.append(&mut tail);
        }
        cfg["rules"] = Value::Array(rules);
        if !providers.is_empty() {
            cfg["rule-providers"] = Value::Object(providers);
        }
        Ok(())
    }

    /// Offline contract oracle, separate from a real engine/traffic test.
    pub fn decision(&self, domain: &str, ip: Option<IpAddr>) -> Decision {
        if RESERVED.iter().any(|r| domain.eq_ignore_ascii_case(r)) {
            return Decision::Vpn;
        }
        let domain = domain.trim_end_matches('.').to_ascii_lowercase();
        let Some(model) = self.model.as_ref() else { return self.fallback };
        let can_resolve = model.domain_strategy != "AsIs" || domain.is_empty();
        let site_match = |g: &Group| {
            g.sites.iter().any(|rule| {
                let Some((kind, value)) = rule.split_once(',') else { return false };
                match kind {
                    "DOMAIN" => domain.eq_ignore_ascii_case(value),
                    "DOMAIN-SUFFIX" => {
                        domain.eq_ignore_ascii_case(value)
                            || domain.ends_with(&format!(".{}", value.to_ascii_lowercase()))
                    }
                    "DOMAIN-KEYWORD" => domain.contains(&value.to_ascii_lowercase()),
                    "DOMAIN-REGEX" => regex_lite::Regex::new(value).is_ok_and(|reg| reg.is_match(&domain)),
                    _ => false,
                }
            })
        };
        let ip_match = |g: &Group| can_resolve && ip.is_some_and(|addr| g.ips.iter().any(|s| contains_ip(s, addr)));
        if model.domain_strategy == "IPIfNonMatch" {
            if let Some(g) = self.groups.iter().find(|g| site_match(g)) {
                return g.action;
            }
            if let Some(g) = self.groups.iter().find(|g| ip_match(g)) {
                return g.action;
            }
        } else if let Some(g) = self.groups.iter().find(|g| site_match(g) || ip_match(g)) {
            return g.action;
        }
        self.fallback
    }
}
/// If the selected adapter cannot carry UDP, mihomo skips a rule. The
/// adjacent reject prevents a lower-priority DIRECT or default from winning.
fn guarded(rules: &mut Vec<Value>, pattern: &str, decision: Decision, no_resolve: bool) {
    let suffix = if no_resolve { ",no-resolve" } else { "" };
    rules.push(json!(format!("{pattern},{}{suffix}", decision.target())));
    if decision == Decision::Vpn && pattern != "MATCH" {
        rules.push(json!(format!("{pattern},REJECT{suffix}")));
    }
}

fn contains_ip(s: &str, addr: IpAddr) -> bool {
    let Some((a, p)) = s.split_once('/') else { return false };
    let (Ok(ip), Ok(bits)) = (a.parse::<IpAddr>(), p.parse::<u32>()) else { return false };
    match (ip, addr) {
        (IpAddr::V4(a), IpAddr::V4(b)) => (u32::from(a) ^ u32::from(b)).leading_zeros() >= bits,
        (IpAddr::V6(a), IpAddr::V6(b)) => (u128::from(a) ^ u128::from(b)).leading_zeros() >= bits,
        _ => false,
    }
}
