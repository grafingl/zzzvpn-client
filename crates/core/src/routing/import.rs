//! Adapt app exports at the file/link boundary. Keep the service's Model
//! strict, and never let export metadata choose a source or a refresh policy.
use super::{Model, Result, public_url};
use serde::de::{
    DeserializeSeed, Error, IgnoredAny, IntoDeserializer, MapAccess, Visitor, value::MapAccessDeserializer,
};
use serde::{Deserialize, Deserializer};
use std::net::IpAddr;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Addresses {
    #[serde(rename = "DoH")]
    doh: Option<String>,
    // These are alternative protocols, not bootstrap IPs for the DoH endpoint.
    #[serde(rename = "DoT")]
    _dot: Option<String>,
    #[serde(rename = "DoU")]
    _dou: Option<String>,
    #[serde(rename = "TCP")]
    _tcp: Option<String>,
}

struct Fields<A> {
    input: A,
    remote: Option<Addresses>,
    domestic: Option<Addresses>,
}

// Pass through the original tokens so duplicate routing keys, unknown
// directives, wrong types and line numbers retain normal serde behaviour.
impl<'de, A: MapAccess<'de>> MapAccess<'de> for Fields<A> {
    type Error = A::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> std::result::Result<Option<K::Value>, A::Error> {
        while let Some(key) = self.input.next_key::<String>()? {
            match key.as_str() {
                "remoteDnsAddresses" | "domesticDnsAddresses" => {
                    let slot = if key == "remoteDnsAddresses" { &mut self.remote } else { &mut self.domestic };
                    if slot.is_some() {
                        return Err(A::Error::custom("duplicate DNS address book"));
                    }
                    *slot = Some(self.input.next_value()?);
                }
                // UI identifiers, cache and provider state belong to the exporting app.
                "id"
                | "description"
                | "type"
                | "isDefault"
                | "isEditable"
                | "sortOrder"
                | "createdAt"
                | "updatedAt"
                | "sourceURL"
                | "updateInterval"
                | "sourceLastUpdated"
                | "geoUpdateIntervalHours"
                | "providerGeoUpdateIntervalHours"
                | "geoLastChecked"
                | "providerSubscriptionId"
                | "providerName"
                | "GeoipHash"
                | "GeositeHash" => {
                    self.input.next_value::<IgnoredAny>()?;
                }
                // LAN and DNS bypass are controlled locally. Import explicit rules only.
                "bypassPrivateIPs" | "bypassLocalDNS" => {
                    self.input.next_value::<bool>()?;
                }
                _ => return seed.deserialize(key.into_deserializer()).map(Some),
            }
        }
        Ok(None)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> std::result::Result<V::Value, A::Error> {
        self.input.next_value_seed(seed)
    }
}

struct Export;
impl<'de> Visitor<'de> for Export {
    type Value = (Model, Option<Addresses>, Option<Addresses>);

    fn expecting(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
        out.write_str("Happ / INCY routing profile")
    }
    fn visit_map<A: MapAccess<'de>>(self, input: A) -> std::result::Result<Self::Value, A::Error> {
        let mut fields = Fields { input, remote: None, domestic: None };
        let model = Model::deserialize(MapAccessDeserializer::new(&mut fields))?;
        Ok((model, fields.remote, fields.domestic))
    }
}

pub(super) fn profile(bytes: &[u8]) -> Result<Model> {
    let bad =
        |e: serde_json::Error| format!("Строка {}. Проверьте JSON, типы и поддерживаемые поля Happ / INCY.", e.line());
    let mut json = serde_json::Deserializer::from_slice(bytes);
    let (mut model, remote, domestic) = json.deserialize_map(Export).map_err(bad)?;
    json.end().map_err(bad)?;
    for (local, addresses) in [(false, remote), (true, domestic)] {
        let (legacy, kind, domain, ip) = if local {
            (&model.domestic_dns, &model.domestic_type, &mut model.domestic_domain, &mut model.domestic_ip)
        } else {
            (&model.remote_dns, &model.remote_type, &mut model.remote_domain, &mut model.remote_ip)
        };
        if kind.is_empty() && addresses.is_some() {
            return Err("Для списка DNS укажите протокол DoH в RemoteDNSType или DomesticDNSType.".into());
        }
        if !kind.eq_ignore_ascii_case("doh") {
            continue;
        }
        if let Some(doh) = addresses.and_then(|v| v.doh).filter(|s| !s.is_empty()) {
            if !domain.is_empty() && *domain != doh {
                return Err("Поля адреса и домена DNS не согласованы.".into());
            }
            *domain = doh;
        }
        if domain.is_empty() && legacy.starts_with("https://") {
            domain.clone_from(legacy);
        }
        if ip.is_empty() && legacy.parse::<IpAddr>().is_err() {
            let url = public_url(domain)?;
            let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
            // Resolve only literal IPs, explicit pins and known DoH endpoints.
            // No system DNS lookup, and no requests to a provider during parsing.
            *ip = if host.parse::<IpAddr>().is_ok() {
                host.to_owned()
            } else if let Some(addr) = model.dns_hosts.get(host) {
                addr.clone()
            } else {
                match url.as_str() {
                    "https://common.dot.dns.yandex.net/dns-query" => "77.88.8.8",
                    super::CLOUDFLARE_DOH => super::CLOUDFLARE_IP,
                    _ => {
                        return Err(
                            "Для защищённого DNS укажите адрес в RemoteDNSIP, DomesticDNSIP или DnsHosts.".into()
                        );
                    }
                }
                .to_owned()
            };
        }
    }
    model.validate()?;
    Ok(model)
}
