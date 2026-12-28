//! Minimal, bounded reader for the V2Ray GeoSiteList and GeoIPList wire
//! schemas. Categories are private to the calling profile, never installed
//! in a shared mihomo data directory. No files or references in a database
//! are executed. Refuse features we cannot represent.
use super::{MAX_DATABASE, MAX_RECORDS, Result, b64, valid_domain};
use base64::Engine;
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const BAD: &str = "База GeoIP / GeoSite повреждена или использует неподдерживаемые поля.";
#[derive(Debug, Clone, Copy)]
enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}
#[derive(Clone, Copy)]
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn number(&mut self) -> Result<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let (&b, tail) = self.0.split_first().ok_or(BAD)?;
            if shift == 63 && b > 1 {
                return Err(BAD.into());
            }
            self.0 = tail;
            v |= u64::from(b & 127) << shift;
            if b < 128 {
                return Ok(v);
            }
        }
        Err(BAD.into())
    }
    fn next(&mut self) -> Result<Option<(u64, Field<'a>)>> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let tag = self.number()?;
        let n = self.number()?;
        let value = match tag & 7 {
            0 => Field::Number(n),
            2 => {
                let (data, tail) = self.0.split_at_checked(usize::try_from(n).map_err(|_| BAD)?).ok_or(BAD)?;
                self.0 = tail;
                Field::Bytes(data)
            }
            _ => return Err(BAD.into()),
        };
        Ok(Some((tag >> 3, value)))
    }
}
pub type Database = BTreeMap<String, Vec<String>>;

pub fn database(encoded: &str, sites: bool, chunked: bool) -> Result<Database> {
    if encoded.is_empty() {
        return Ok(Database::new());
    }
    if encoded.len() > MAX_DATABASE.div_ceil(3) * 4 {
        return Err(BAD.into());
    }
    let bytes = b64::STANDARD.decode(encoded).map_err(|_| BAD)?;
    if bytes.len() > MAX_DATABASE {
        return Err(BAD.into());
    }
    let mut list = Reader(&bytes);
    let mut categories = Database::new();
    let mut total = 0usize;
    while let Some(item) = list.next()? {
        let (1, Field::Bytes(data)) = item else { return Err(BAD.into()) };
        let mut category = Reader(data);
        let mut name = None;
        let mut rules = Vec::new();
        // UseChunkFiles controls the granularity of decoding, not the
        // source. Read bounded batches from this exact database either way.
        let batch = if chunked { 256 } else { MAX_RECORDS };
        while !category.0.is_empty() {
            for _ in 0..batch {
                let Some(entry) = category.next()? else { break };
                match entry {
                    (1, Field::Bytes(s))
                        if name.is_none()
                            && s.len() <= 96
                            && !s.is_empty()
                            && s.iter().all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(c)) =>
                    {
                        name = Some(as_text(s)?.to_ascii_lowercase());
                    }
                    (2, Field::Bytes(rule)) => {
                        total += 1;
                        if total > MAX_RECORDS {
                            return Err("В базе слишком много записей.".into());
                        }
                        rules.push(if sites { site(rule)? } else { cidr(rule)? });
                    }
                    (3, Field::Number(0)) if !sites => {}
                    _ => return Err(BAD.into()),
                }
            }
        }
        if categories.len() >= 4096 || categories.insert(name.ok_or(BAD)?, rules).is_some() {
            return Err(BAD.into());
        }
    }
    if categories.is_empty() {
        return Err(BAD.into());
    }
    Ok(categories)
}

fn as_text(bytes: &[u8]) -> Result<&str> {
    std::str::from_utf8(bytes).map_err(|_| BAD.into())
}

pub fn domain_rule(kind: u64, value: &str) -> Result<String> {
    if value.is_empty() || value.len() > 512 || value.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(BAD.into());
    }
    let field = match kind {
        0 if !value.contains(',') && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) => {
            "DOMAIN-KEYWORD"
        }
        1 if !value.contains("(?")
            && !value.contains("://")
            && regex_lite::RegexBuilder::new(value).size_limit(384 * 1024).build().is_ok() =>
        {
            "DOMAIN-REGEX"
        }
        2 if valid_domain(value) => "DOMAIN-SUFFIX",
        3 if valid_domain(value) => "DOMAIN",
        _ => return Err("Неподдерживаемое доменное правило GeoSite.".into()),
    };
    Ok(format!("{field},{value}"))
}
fn site(data: &[u8]) -> Result<String> {
    let mut fields = Reader(data);
    let (mut kind, mut value) = (None, None);
    while let Some(field) = fields.next()? {
        match field {
            (1, Field::Number(k)) if kind.is_none() => kind = Some(k),
            (2, Field::Bytes(b)) if value.is_none() => value = Some(as_text(b)?),
            // Attributes annotate members. Unfiltered categories include all members.
            (3, Field::Bytes(b)) if b.len() <= 512 => (),
            _ => return Err(BAD.into()),
        }
    }
    domain_rule(kind.unwrap_or(0), value.ok_or(BAD)?)
}
fn cidr(data: &[u8]) -> Result<String> {
    let mut fields = Reader(data);
    let (mut addr, mut mask) = (None, None);
    while let Some(field) = fields.next()? {
        match field {
            (1, Field::Bytes(b)) if addr.is_none() => {
                addr = Some(match b.len() {
                    4 => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(b).map_err(|_| BAD)?)),
                    16 => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(b).map_err(|_| BAD)?)),
                    _ => return Err(BAD.into()),
                })
            }
            (2, Field::Number(k)) if mask.is_none() => mask = Some(k),
            _ => return Err(BAD.into()),
        }
    }
    let ip = addr.ok_or(BAD)?;
    let prefix = mask.unwrap_or(0);
    if prefix > if ip.is_ipv4() { 32 } else { 128 } {
        return Err(BAD.into());
    }
    Ok(format!("{ip}/{prefix}"))
}

#[test]
fn damaged_or_oversized_protobuf_fails_closed() {
    for bytes in [&[10u8, 128][..], &[10, 2, 10, 0], &[255; 12], &[10, 3, 10, 1, 33], &[10, 2, 7, 0]] {
        assert!(database(&b64::STANDARD.encode(bytes), true, true).is_err());
    }
    assert!(domain_rule(2, "work.test,DIRECT").is_err());
    assert!(domain_rule(1, "[").is_err());
}
