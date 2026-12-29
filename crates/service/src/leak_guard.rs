//! ZZZvpn owns two distinct WFP sublayers. Permanent deny rules never depend
//! on a GUI or a dynamic engine. Session permits live only on dynamic handles.
use crate::win::{check_code, wide};
use std::{
    io,
    mem::zeroed,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{FWP_E_FILTER_NOT_FOUND, FWP_E_SUBLAYER_NOT_FOUND, HANDLE},
    NetworkManagement::{IpHelper::ConvertInterfaceAliasToLuid, Ndis::NET_LUID_LH, WindowsFilteringPlatform::*},
    System::Rpc::RPC_C_AUTHN_DEFAULT,
};
use windows_sys::core::GUID;
use zzzvpn_core::{
    APP_NAME,
    config::{LOCAL_V4, LOCAL_V6},
    ipc::KillSwitch,
};

// Do not reuse the old ZoneVPN GUID: old and new guards can coexist.
const SESSION: GUID = GUID::from_u128(0x5c3555bc_db67_47ce_a059_675da03d1f89);
const POLICY: GUID = GUID::from_u128(0xaedf20de_49c1_44a4_b733_a6db93a25077);
const OUT: [GUID; 2] = [FWPM_LAYER_ALE_AUTH_CONNECT_V4, FWPM_LAYER_ALE_AUTH_CONNECT_V6];
const IN: [GUID; 2] = [FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4, FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6];
const BOTH: [GUID; 4] = [OUT[0], OUT[1], IN[0], IN[1]];
const DNS: u16 = 53;
const UDP: u8 = 17;
const FIRST_KEY: u128 = 0x70d3e2d6_2ecb_4b15_b6ca_8c1acc9f0100;

fn same(a: GUID, b: GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}
fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

#[derive(Clone, Copy)]
enum Priority {
    Deny = 0,
    Lan = 2,
    Routed = 3,
    Dns = 4,
    Tunnel = 6,
    Service = 8,
    Local = 10,
    Gate = 12,
    Probe = 14,
}

struct Engine {
    handle: HANDLE,
    layer: GUID,
}
unsafe impl Send for Engine {}
impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: this struct owns one successful engine-open call.
        unsafe {
            FwpmEngineClose0(self.handle);
        }
    }
}
impl Engine {
    fn open(layer: GUID, dynamic: bool) -> io::Result<Self> {
        let mut handle = null_mut();
        let session = FWPM_SESSION0 {
            flags: if dynamic { FWPM_SESSION_FLAG_DYNAMIC } else { 0 },
            txnWaitTimeoutInMSec: 5000,
            ..Default::default()
        };
        unsafe {
            check_code(FwpmEngineOpen0(null(), RPC_C_AUTHN_DEFAULT as u32, null(), &session, &mut handle))?;
        }
        Ok(Self { handle, layer })
    }
    fn transaction(&self, write: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        unsafe {
            check_code(FwpmTransactionBegin0(self.handle, 0))?;
        }
        let result = write().and_then(|_| check_code(unsafe { FwpmTransactionCommit0(self.handle) }));
        if result.is_err() {
            unsafe {
                FwpmTransactionAbort0(self.handle);
            }
        }
        result
    }
    fn add_layer(&self, persistent: bool) -> io::Result<()> {
        let mut name = wide(APP_NAME);
        let layer = FWPM_SUBLAYER0 {
            subLayerKey: self.layer,
            displayData: FWPM_DISPLAY_DATA0 { name: name.as_mut_ptr(), description: null_mut() },
            flags: if persistent { FWPM_SUBLAYER_FLAG_PERSISTENT } else { 0 },
            weight: 0xb650,
            ..Default::default()
        };
        check_code(unsafe { FwpmSubLayerAdd0(self.handle, &layer, null_mut()) })
    }
    fn layer_present(&self) -> io::Result<bool> {
        let mut info = null_mut();
        unsafe {
            let code = FwpmSubLayerGetByKey0(self.handle, &self.layer, &mut info);
            if code == FWP_E_SUBLAYER_NOT_FOUND as u32 {
                return Ok(false);
            }
            check_code(code)?;
            let valid = (*info).flags & FWPM_SUBLAYER_FLAG_PERSISTENT != 0 && (*info).weight == 0xb650;
            FwpmFreeMemory0((&raw mut info).cast());
            if !valid {
                return Err(invalid());
            }
        }
        Ok(true)
    }
    fn put(
        &self,
        layer: GUID,
        priority: Priority,
        action: u32,
        conditions: &[Condition],
        fixed: Option<(GUID, u32)>,
    ) -> io::Result<()> {
        let mut values = conditions.iter().map(ConditionValue::new).collect::<io::Result<Vec<_>>>()?;
        let mut raw: Vec<_> = values.iter_mut().map(ConditionValue::as_condition).collect();
        let mut name = wide(APP_NAME);
        let mut filter = FWPM_FILTER0 {
            layerKey: layer,
            subLayerKey: self.layer,
            displayData: FWPM_DISPLAY_DATA0 { name: name.as_mut_ptr(), description: null_mut() },
            numFilterConditions: raw.len() as u32,
            filterCondition: if raw.is_empty() { null_mut() } else { raw.as_mut_ptr() },
            ..Default::default()
        };
        if let Some((id, flags)) = fixed {
            filter.filterKey = id;
            filter.flags = flags;
        }
        filter.weight.r#type = FWP_UINT8;
        filter.weight.Anonymous.uint8 = priority as u8;
        filter.action.r#type = action;
        // SAFETY: values, app id blobs, name and conditions live to the end of the call.
        check_code(unsafe { FwpmFilterAdd0(self.handle, &filter, null_mut(), null_mut()) })
    }
    fn permit(&self, layers: &[GUID], p: Priority, c: &[Condition]) -> io::Result<()> {
        for &layer in layers {
            self.put(layer, p, FWP_ACTION_PERMIT, c, None)?;
        }
        Ok(())
    }
    fn lan(&self, strict: bool) -> io::Result<()> {
        for (addr, n) in LOCAL_V4 {
            if addr == "127.0.0.0" {
                continue;
            }
            let net = Condition::NetworkV4(addr.parse().map_err(|_| invalid())?, n);
            self.permit(&[OUT[0]], Priority::Lan, &[net])?;
            if strict {
                self.permit(&[IN[0]], Priority::Lan, &[Condition::NetworkV4(addr.parse().map_err(|_| invalid())?, n)])?;
            }
        }
        for (addr, n) in LOCAL_V6 {
            if addr == "::1" {
                continue;
            }
            let net = Condition::NetworkV6(addr.parse().map_err(|_| invalid())?, n);
            self.permit(&[OUT[1]], Priority::Lan, &[net])?;
            if strict {
                self.permit(&[IN[1]], Priority::Lan, &[Condition::NetworkV6(addr.parse().map_err(|_| invalid())?, n)])?;
            }
        }
        Ok(())
    }
}

struct Rule {
    key: GUID,
    layer: GUID,
    flags: u32,
    action: u32,
    priority: Priority,
    conditions: Vec<Condition<'static>>,
}
fn base_rules() -> Vec<Rule> {
    let mut list = Vec::new();
    for flags in [FWPM_FILTER_FLAG_PERSISTENT, FWPM_FILTER_FLAG_BOOTTIME] {
        for (index, layer) in BOTH.iter().enumerate() {
            let mut add = |priority, action, conditions| {
                list.push(Rule {
                    key: GUID::from_u128(FIRST_KEY + list.len() as u128),
                    layer: *layer,
                    flags,
                    action,
                    priority,
                    conditions,
                })
            };
            add(Priority::Deny, FWP_ACTION_BLOCK, vec![]);
            add(Priority::Local, FWP_ACTION_PERMIT, vec![Condition::Loopback]);
            let (local, remote) = if index % 2 == 0 { (68, 67) } else { (546, 547) };
            add(
                Priority::Service,
                FWP_ACTION_PERMIT,
                vec![
                    Condition::DhcpClient,
                    Condition::Protocol(UDP),
                    Condition::LocalPort(local),
                    Condition::RemotePort(remote),
                ],
            );
            if index % 2 == 1 {
                // ICMPv6 types 133..136: RS, RA, NS and NA. No general ICMP permit.
                for code in 133..=136 {
                    add(
                        Priority::Service,
                        FWP_ACTION_PERMIT,
                        vec![Condition::Protocol(58), Condition::LocalPort(code), Condition::RemotePort(0)],
                    );
                }
            }
            if index < 2 {
                add(Priority::Dns, FWP_ACTION_BLOCK, vec![Condition::RemotePort(DNS)]);
            }
        }
    }
    list
}
fn present(engine: &Engine, rule: &Rule, verify: bool) -> io::Result<bool> {
    let mut filter = null_mut();
    unsafe {
        let result = FwpmFilterGetByKey0(engine.handle, &rule.key, &mut filter);
        if result == FWP_E_FILTER_NOT_FOUND as u32 {
            return Ok(false);
        }
        check_code(result)?;
        let f = &*filter;
        let ours = same(f.subLayerKey, POLICY) && same(f.layerKey, rule.layer);
        let valid = f.action.r#type == rule.action
            && f.flags & rule.flags != 0
            && f.flags & FWPM_FILTER_FLAG_DISABLED == 0
            && f.numFilterConditions as usize == rule.conditions.len()
            && f.weight.r#type == FWP_UINT8
            && f.weight.Anonymous.uint8 == rule.priority as u8
            && (rule.conditions.is_empty()
                || (!f.filterCondition.is_null() && {
                    let active = std::slice::from_raw_parts(f.filterCondition, f.numFilterConditions as usize);
                    rule.conditions.iter().all(|wanted| {
                        let Ok(mut value) = ConditionValue::new(wanted) else {
                            return false;
                        };
                        let expected = value.as_condition();
                        active.iter().any(|v| {
                            same(v.fieldKey, expected.fieldKey)
                                && v.matchType == expected.matchType
                                && v.conditionValue.r#type == expected.conditionValue.r#type
                                && match v.conditionValue.r#type {
                                    FWP_BYTE_BLOB_TYPE => {
                                        let actual = v.conditionValue.Anonymous.byteBlob;
                                        let expected = expected.conditionValue.Anonymous.byteBlob;
                                        !actual.is_null()
                                            && !expected.is_null()
                                            && (*actual).size == (*expected).size
                                            && (*actual).size != 0
                                            && !(*actual).data.is_null()
                                            && !(*expected).data.is_null()
                                            && std::slice::from_raw_parts((*actual).data, (*actual).size as usize)
                                                == std::slice::from_raw_parts(
                                                    (*expected).data,
                                                    (*expected).size as usize,
                                                )
                                    }
                                    FWP_UINT32 => {
                                        v.conditionValue.Anonymous.uint32 == expected.conditionValue.Anonymous.uint32
                                    }
                                    FWP_UINT16 => {
                                        v.conditionValue.Anonymous.uint16 == expected.conditionValue.Anonymous.uint16
                                    }
                                    FWP_UINT8 => {
                                        v.conditionValue.Anonymous.uint8 == expected.conditionValue.Anonymous.uint8
                                    }
                                    _ => false,
                                }
                        })
                    })
                }));
        FwpmFreeMemory0((&raw mut filter).cast());
        if !ours || (verify && !valid) {
            return Err(invalid());
        }
    }
    Ok(true)
}
fn inspect(e: &impl PolicyStore) -> io::Result<bool> {
    if !e.layer()? {
        return Ok(false);
    }
    for rule in base_rules() {
        if !e.contains(&rule, true)? {
            return Err(invalid());
        }
    }
    Ok(true)
}
// This redundant deny records the explicitly chosen mode in the same WFP
// transaction as the base rules. It never grants access. Older installations
// have no marker and therefore stay strict. No per-user preferences are trusted.
fn routed_marker() -> Rule {
    Rule {
        key: GUID::from_u128(FIRST_KEY + 0x100),
        layer: OUT[0],
        flags: FWPM_FILTER_FLAG_PERSISTENT,
        action: FWP_ACTION_BLOCK,
        priority: Priority::Dns,
        conditions: vec![Condition::Protocol(UDP), Condition::RemotePort(DNS)],
    }
}
fn inspect_mode(store: &impl PolicyStore) -> io::Result<KillSwitch> {
    if !inspect(store)? {
        return Ok(KillSwitch::Off);
    }
    Ok(if store.contains(&routed_marker(), true)? { KillSwitch::Routed } else { KillSwitch::Strict })
}
pub fn read_mode() -> io::Result<KillSwitch> {
    inspect_mode(&Engine::open(POLICY, false)?)
}
pub fn read_policy() -> io::Result<bool> {
    read_mode().map(KillSwitch::enabled)
}
/// Deliberately narrower than an arbitrary WFP editor: every transaction
/// uses only this product's sublayer and the keys compiled into base_rules.
trait PolicyStore {
    fn layer(&self) -> io::Result<bool>;
    fn create(&self) -> io::Result<()>;
    fn contains(&self, rule: &Rule, verify: bool) -> io::Result<bool>;
    fn install(&self, rule: &Rule) -> io::Result<()>;
    fn delete(&self, rule: &Rule) -> io::Result<()>;
    fn remove_layer(&self) -> io::Result<()>;
    fn atomic(&self, job: impl FnOnce() -> io::Result<()>) -> io::Result<()>;
}
impl PolicyStore for Engine {
    fn layer(&self) -> io::Result<bool> {
        self.layer_present()
    }
    fn create(&self) -> io::Result<()> {
        self.add_layer(true)
    }
    fn contains(&self, rule: &Rule, verify: bool) -> io::Result<bool> {
        present(self, rule, verify)
    }
    fn install(&self, r: &Rule) -> io::Result<()> {
        self.put(r.layer, r.priority, r.action, &r.conditions, Some((r.key, r.flags)))
    }
    fn delete(&self, r: &Rule) -> io::Result<()> {
        check_code(unsafe { FwpmFilterDeleteByKey0(self.handle, &r.key) })
    }
    fn remove_layer(&self) -> io::Result<()> {
        check_code(unsafe { FwpmSubLayerDeleteByKey0(self.handle, &POLICY) })
    }
    fn atomic(&self, job: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        self.transaction(job)
    }
}
fn write_mode(store: &impl PolicyStore, mode: KillSwitch) -> io::Result<()> {
    store.atomic(|| {
        let exists = store.layer()?;
        let marker = routed_marker();
        if mode.enabled() {
            if !exists {
                store.create()?;
            }
            for rule in base_rules() {
                if exists && store.contains(&rule, true)? {
                    continue;
                }
                store.install(&rule)?;
            }
            let routed = exists && store.contains(&marker, true)?;
            match (mode, routed) {
                (KillSwitch::Routed, false) => store.install(&marker)?,
                (KillSwitch::Strict, true) => store.delete(&marker)?,
                _ => {}
            }
            if inspect_mode(store)? != mode {
                return Err(invalid());
            }
        } else if exists {
            if store.contains(&marker, false)? {
                store.delete(&marker)?;
            }
            for rule in base_rules() {
                if store.contains(&rule, false)? {
                    store.delete(&rule)?;
                }
            }
            store.remove_layer()?;
        }
        Ok(())
    })?;
    if inspect_mode(store)? != mode {
        return Err(invalid());
    }
    Ok(())
}
pub fn set_mode(mode: KillSwitch) -> io::Result<()> {
    write_mode(&Engine::open(POLICY, false)?, mode)
}
pub fn set_policy(on: bool) -> io::Result<()> {
    set_mode(if on { KillSwitch::Strict } else { KillSwitch::Off })
}
#[cfg(test)]
use zzzvpn_core::ipc::Protection;
#[cfg(test)]
fn reconcile(store: &impl PolicyStore, on: bool) -> io::Result<()> {
    write_mode(store, if on { KillSwitch::Strict } else { KillSwitch::Off })
}
#[cfg(test)]
pub fn confirmed(state: io::Result<bool>, active: bool) -> Protection {
    match state {
        Ok(true) if active => Protection::Guarded,
        Ok(true) => Protection::Blocked,
        Ok(false) => Protection::Off,
        Err(_) => Protection::Unknown,
    }
}

/// Owned by the client's current pipe lease. Dropping this handle immediately
/// removes the application-specific egress and direct-only tunnel permissions.
pub(crate) struct DirectGrant {
    _session: Engine,
}

pub struct LeakGuard {
    engine: Engine,
    tunnel: Option<u64>,
    strict: bool,
    bypass: bool,
}
impl LeakGuard {
    pub fn engage(core: &Path, lan: bool) -> io::Result<Self> {
        let e =
            Engine::open(if lan { SESSION } else { GUID::from_u128(0x5c3555bc_db67_47ce_a059_675da03d1f90) }, true)?;
        e.transaction(|| {
            e.add_layer(false)?;
            let app = AppId::of(core)?;
            e.permit(&OUT, Priority::Service, &[Condition::App(&app)])?;
            for r in base_rules()
                .into_iter()
                .filter(|r| r.flags == FWPM_FILTER_FLAG_PERSISTENT && OUT.iter().any(|&l| same(l, r.layer)))
            {
                e.put(r.layer, r.priority, r.action, &r.conditions, None)?;
            }
            if lan {
                e.lan(false)?;
            }
            Ok(())
        })?;
        Ok(Self { engine: e, tunnel: None, strict: false, bypass: lan })
    }
    /// The bootstrap process is not the GUI, subscription downloader or DNS service.
    pub fn bootstrap() -> io::Result<Self> {
        let guard = Self::closed()?;
        let exe = AppId::of(&std::env::current_exe()?)?;
        guard.engine.permit(
            &OUT[..1],
            Priority::Service,
            &[
                Condition::App(&exe),
                Condition::Protocol(6),
                Condition::RemotePort(443),
                Condition::NetworkV4(Ipv4Addr::new(1, 1, 1, 1), 32),
            ],
        )?;
        Ok(guard)
    }
    fn closed() -> io::Result<Self> {
        Ok(Self { engine: Engine::open(POLICY, true)?, tunnel: None, strict: true, bypass: false })
    }
    pub fn standby() -> io::Result<Self> {
        Self::closed()
    }

    /// The caller has verified the pinned engine and read back its complete
    /// routing table. The exception only follows that executable running as
    /// LocalSystem. A user launching another copy does not match the grant.
    pub fn direct_grant(&self, core: &Path, temporary_tunnel: bool) -> io::Result<DirectGrant> {
        if !self.strict || read_mode()? != KillSwitch::Routed || !self.interface_current() {
            return Err(invalid());
        }
        let app = AppId::of(core)?;
        let session = Engine::open(POLICY, true)?;
        session.transaction(|| {
            for protocol in [6, UDP] {
                session.permit(
                    &OUT,
                    Priority::Routed,
                    &[Condition::App(&app), Condition::System, Condition::Protocol(protocol)],
                )?;
            }
            if temporary_tunnel && let Some(id) = self.tunnel {
                session.permit(&BOTH, Priority::Tunnel, &[Condition::Interface(id)])?;
            }
            Ok(())
        })?;
        Ok(DirectGrant { _session: session })
    }
    pub fn endpoint(core: &Path, ips: &[IpAddr], ports: &[(u16, u16)], lan: bool) -> io::Result<Self> {
        let mut g = Self::closed()?;
        g.bypass = lan;
        let app = AppId::of(core)?;
        g.engine.transaction(|| {
            for &ip in ips {
                for &(low, high) in ports {
                    let addr = match ip {
                        IpAddr::V4(a) => Condition::NetworkV4(a, 32),
                        IpAddr::V6(a) => Condition::NetworkV6(a, 128),
                    };
                    let port = if low == high { Condition::RemotePort(low) } else { Condition::PortRange(low, high) };
                    g.engine.permit(
                        &[OUT[usize::from(ip.is_ipv6())]],
                        Priority::Service,
                        &[Condition::App(&app), addr, port],
                    )?;
                }
            }
            Ok(())
        })?;
        Ok(g)
    }
    /// While a new route is being checked, only the service may use the mixed port.
    pub fn gate(port: u16) -> io::Result<Self> {
        let guard = Self::closed()?;
        let service = AppId::of(&std::env::current_exe()?)?;
        guard.engine.transaction(|| {
            for &layer in &OUT {
                guard.engine.put(
                    layer,
                    Priority::Gate,
                    FWP_ACTION_BLOCK,
                    &[Condition::Loopback, Condition::RemotePort(port)],
                    None,
                )?;
                guard.engine.permit(
                    &[layer],
                    Priority::Probe,
                    &[Condition::Loopback, Condition::RemotePort(port), Condition::App(&service)],
                )?;
            }
            Ok(())
        })?;
        Ok(guard)
    }
    pub fn interface_current(&self) -> bool {
        self.tunnel.is_none_or(|id| tunnel_luid().ok() == Some(id))
    }
    pub fn strict(&self) -> bool {
        self.strict
    }
    pub fn bypass(&self) -> bool {
        self.bypass
    }
    pub fn open_tunnel(&mut self) -> io::Result<()> {
        let luid = tunnel_luid()?;
        if self.strict {
            self.tunnel = Some(luid);
            return Ok(());
        }
        if self.tunnel != Some(luid) {
            self.engine.permit(&OUT, Priority::Tunnel, &[Condition::Interface(luid)])?;
            self.tunnel = Some(luid);
        }
        Ok(())
    }
    pub fn authorize(&self) -> io::Result<()> {
        if self.strict {
            self.engine.transaction(|| {
                if let Some(id) = self.tunnel {
                    self.engine.permit(&BOTH, Priority::Tunnel, &[Condition::Interface(id)])?;
                }
                if self.bypass {
                    self.engine.lan(true)?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }
}

fn tunnel_luid() -> io::Result<u64> {
    // SAFETY: строка завершается нулём; структура читается только при успехе.
    unsafe {
        let mut luid: NET_LUID_LH = zeroed();
        check_code(ConvertInterfaceAliasToLuid(wide(APP_NAME).as_ptr(), &mut luid))?;
        Ok(luid.Value)
    }
}

/// Идентификатор программы для правил фильтрации, выделенный Windows.
struct AppId(*mut FWP_BYTE_BLOB);

impl AppId {
    fn of(exe: &Path) -> io::Result<Self> {
        let mut blob = null_mut();
        // SAFETY: путь завершается нулём, результат освобождается в Drop.
        check_code(unsafe { FwpmGetAppIdFromFileName0(wide(exe).as_ptr(), &mut blob) })?;
        Ok(Self(blob))
    }
}

impl Drop for AppId {
    fn drop(&mut self) {
        // SAFETY: память выделена FwpmGetAppIdFromFileName0 и освобождается один раз.
        unsafe { FwpmFreeMemory0((&raw mut self.0).cast()) };
    }
}

// ALE_USER_ID uses a self-relative security descriptor with
// FWP_ACTRL_MATCH_FILTER (0x1). The SCM runs the pinned worker as SYSTEM.
struct SystemIdentity(FWP_BYTE_BLOB);
impl SystemIdentity {
    fn new() -> io::Result<Self> {
        use windows_sys::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        let mut sd = null_mut();
        let mut size = 0;
        // SAFETY: the string is static and both output pointers are writable.
        crate::win::check(unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                windows_sys::w!("D:(A;;0x1;;;SY)"),
                SDDL_REVISION_1,
                &mut sd,
                &mut size,
            )
        })?;
        Ok(Self(FWP_BYTE_BLOB { size, data: sd.cast() }))
    }
}
impl Drop for SystemIdentity {
    fn drop(&mut self) {
        // SAFETY: ConvertStringSecurityDescriptorToSecurityDescriptorW allocated it.
        unsafe {
            windows_sys::Win32::Foundation::LocalFree(self.0.data.cast());
        }
    }
}

enum Condition<'a> {
    App(&'a AppId),
    System,
    DhcpClient,
    Loopback,
    Interface(u64),
    Protocol(u8),
    RemotePort(u16),
    LocalPort(u16),
    PortRange(u16, u16),
    NetworkV4(Ipv4Addr, u8),
    NetworkV6(Ipv6Addr, u8),
}

/// Условие вместе с данными, на которые оно указывает.
struct ConditionValue {
    field: GUID,
    kind: ValueKind,
}

enum ValueKind {
    App(*mut FWP_BYTE_BLOB),
    System(SystemIdentity),
    Dhcp(AppId),
    Loopback,
    Interface(Box<u64>),
    Byte(u8),
    Word(u16),
    Range(Box<FWP_RANGE0>),
    NetworkV4(Box<FWP_V4_ADDR_AND_MASK>),
    NetworkV6(Box<FWP_V6_ADDR_AND_MASK>),
}

impl ConditionValue {
    fn new(condition: &Condition) -> io::Result<Self> {
        let (field, kind) = match *condition {
            Condition::DhcpClient => {
                use std::os::windows::ffi::OsStringExt;
                let mut path = [0u16; 512];
                let n = unsafe {
                    windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
                        path.as_mut_ptr(),
                        path.len() as u32,
                    )
                } as usize;
                if n == 0 || n >= path.len() {
                    return Err(invalid());
                }
                let exe = std::path::PathBuf::from(std::ffi::OsString::from_wide(&path[..n])).join("svchost.exe");
                (FWPM_CONDITION_ALE_APP_ID, ValueKind::Dhcp(AppId::of(&exe)?))
            }
            Condition::App(app) => (FWPM_CONDITION_ALE_APP_ID, ValueKind::App(app.0)),
            Condition::System => (FWPM_CONDITION_ALE_USER_ID, ValueKind::System(SystemIdentity::new()?)),
            Condition::Loopback => (FWPM_CONDITION_FLAGS, ValueKind::Loopback),
            Condition::Interface(luid) => (FWPM_CONDITION_IP_LOCAL_INTERFACE, ValueKind::Interface(Box::new(luid))),
            Condition::Protocol(protocol) => (FWPM_CONDITION_IP_PROTOCOL, ValueKind::Byte(protocol)),
            Condition::LocalPort(port) => (FWPM_CONDITION_IP_LOCAL_PORT, ValueKind::Word(port)),
            Condition::PortRange(a, b) => {
                let mut range = FWP_RANGE0::default();
                range.valueLow.r#type = FWP_UINT16;
                range.valueLow.Anonymous.uint16 = a;
                range.valueHigh.r#type = FWP_UINT16;
                range.valueHigh.Anonymous.uint16 = b;
                (FWPM_CONDITION_IP_REMOTE_PORT, ValueKind::Range(Box::new(range)))
            }
            Condition::RemotePort(port) => (FWPM_CONDITION_IP_REMOTE_PORT, ValueKind::Word(port)),
            Condition::NetworkV4(address, prefix) => {
                let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
                let network = FWP_V4_ADDR_AND_MASK { addr: address.to_bits(), mask };
                (FWPM_CONDITION_IP_REMOTE_ADDRESS, ValueKind::NetworkV4(Box::new(network)))
            }
            Condition::NetworkV6(address, prefix) => {
                let network = FWP_V6_ADDR_AND_MASK { addr: address.octets(), prefixLength: prefix };
                (FWPM_CONDITION_IP_REMOTE_ADDRESS, ValueKind::NetworkV6(Box::new(network)))
            }
        };
        Ok(Self { field, kind })
    }

    fn as_condition(&mut self) -> FWPM_FILTER_CONDITION0 {
        // SAFETY: нулевое значение структуры допустимо, нужные поля заполняются ниже.
        let mut condition: FWPM_FILTER_CONDITION0 = unsafe { zeroed() };
        condition.fieldKey = self.field;
        condition.matchType = FWP_MATCH_EQUAL;
        let value = &mut condition.conditionValue;
        match &mut self.kind {
            ValueKind::Dhcp(app) => {
                value.r#type = FWP_BYTE_BLOB_TYPE;
                value.Anonymous.byteBlob = app.0;
            }
            ValueKind::System(identity) => {
                value.r#type = FWP_SECURITY_DESCRIPTOR_TYPE;
                value.Anonymous.sd = &raw mut identity.0;
            }
            ValueKind::App(blob) => {
                value.r#type = FWP_BYTE_BLOB_TYPE;
                value.Anonymous.byteBlob = *blob;
            }
            ValueKind::Loopback => {
                condition.matchType = FWP_MATCH_FLAGS_ALL_SET;
                value.r#type = FWP_UINT32;
                value.Anonymous.uint32 = FWP_CONDITION_FLAG_IS_LOOPBACK;
            }
            ValueKind::Interface(luid) => {
                value.r#type = FWP_UINT64;
                value.Anonymous.uint64 = &raw mut **luid;
            }
            ValueKind::Byte(byte) => {
                value.r#type = FWP_UINT8;
                value.Anonymous.uint8 = *byte;
            }
            ValueKind::Word(word) => {
                value.r#type = FWP_UINT16;
                value.Anonymous.uint16 = *word;
            }
            ValueKind::Range(range) => {
                condition.matchType = FWP_MATCH_RANGE;
                value.r#type = FWP_RANGE_TYPE;
                value.Anonymous.rangeValue = &raw mut **range;
            }
            ValueKind::NetworkV4(network) => {
                value.r#type = FWP_V4_ADDR_MASK;
                value.Anonymous.v4AddrMask = &raw mut **network;
            }
            ValueKind::NetworkV6(network) => {
                value.r#type = FWP_V6_ADDR_MASK;
                value.Anonymous.v6AddrMask = &raw mut **network;
            }
        }
        condition
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persisted_and_boot_are_distinct_and_cover_both_families() {
        let rules = base_rules();
        for (i, r) in rules.iter().enumerate() {
            assert!(rules[..i].iter().all(|other| !same(other.key, r.key)));
            assert!(!same(POLICY, SESSION));
            if r.action == FWP_ACTION_PERMIT {
                assert!(matches!(
                    r.conditions.as_slice(),
                    [Condition::Loopback]
                        | [Condition::Protocol(58), Condition::LocalPort(133..=136), Condition::RemotePort(0)]
                        | [
                            Condition::DhcpClient,
                            Condition::Protocol(17),
                            Condition::LocalPort(68),
                            Condition::RemotePort(67)
                        ]
                        | [
                            Condition::DhcpClient,
                            Condition::Protocol(17),
                            Condition::LocalPort(546),
                            Condition::RemotePort(547)
                        ]
                ));
            }
        }
        for f in [FWPM_FILTER_FLAG_PERSISTENT, FWPM_FILTER_FLAG_BOOTTIME] {
            for layer in BOTH {
                assert_eq!(
                    rules
                        .iter()
                        .filter(|r| same(r.layer, layer)
                            && r.flags == f
                            && r.action == FWP_ACTION_BLOCK
                            && r.conditions.is_empty())
                        .count(),
                    1
                );
            }
        }
    }
    #[test]
    fn failed_read_never_asserts_blocked() {
        for active in [true, false] {
            assert_eq!(confirmed(Err(invalid()), active), Protection::Unknown);
            assert_eq!(confirmed(Ok(false), active), Protection::Off);
        }
        assert_eq!(confirmed(Ok(true), false), Protection::Blocked);
        assert_eq!(confirmed(Ok(true), true), Protection::Guarded);
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        collections::BTreeSet,
    };
    #[derive(Default)]
    struct Model {
        exists: Cell<bool>,
        keys: RefCell<BTreeSet<[u8; 8]>>,
        fail: Cell<Option<[u8; 8]>>,
        fail_commit: Cell<bool>,
    }
    impl PolicyStore for Model {
        fn layer(&self) -> io::Result<bool> {
            Ok(self.exists.get())
        }
        fn create(&self) -> io::Result<()> {
            self.exists.set(true);
            Ok(())
        }
        fn contains(&self, r: &Rule, _: bool) -> io::Result<bool> {
            Ok(self.keys.borrow().contains(&r.key.data4))
        }
        fn install(&self, r: &Rule) -> io::Result<()> {
            if self.fail.get() == Some(r.key.data4) {
                return Err(invalid());
            }
            self.keys.borrow_mut().insert(r.key.data4);
            Ok(())
        }
        fn delete(&self, r: &Rule) -> io::Result<()> {
            if self.fail.get() == Some(r.key.data4) {
                return Err(invalid());
            }
            self.keys.borrow_mut().remove(&r.key.data4);
            Ok(())
        }
        fn remove_layer(&self) -> io::Result<()> {
            self.exists.set(false);
            Ok(())
        }
        fn atomic(&self, job: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
            let before = self.keys.borrow().clone();
            let existed = self.exists.get();
            let result = job().and_then(|_| if self.fail_commit.get() { Err(invalid()) } else { Ok(()) });
            if result.is_err() {
                self.exists.set(existed);
                self.keys.replace(before);
            }
            result
        }
    }
    #[test]
    fn offline_removal_is_idempotent_and_preserves_foreign_filters() {
        let store = Model::default();
        store.keys.borrow_mut().insert([99; 8]);
        reconcile(&store, false).unwrap();
        reconcile(&store, true).unwrap();
        reconcile(&store, true).unwrap();
        assert_eq!(confirmed(inspect(&store), false), Protection::Blocked);
        assert_eq!(confirmed(inspect(&store), true), Protection::Guarded);
        store.keys.borrow_mut().remove(&base_rules()[1].key.data4);
        assert_eq!(confirmed(inspect(&store), false), Protection::Unknown);
        reconcile(&store, false).unwrap();
        reconcile(&store, false).unwrap();
        assert_eq!(confirmed(inspect(&store), false), Protection::Off);
        assert_eq!(*store.keys.borrow(), BTreeSet::from([[99; 8]]));
    }
    #[test]
    fn routed_marker_cannot_replace_or_weaken_the_permanent_denies() {
        let marker = routed_marker();
        assert_eq!(marker.action, FWP_ACTION_BLOCK);
        assert!(base_rules().iter().all(|r| !same(r.key, marker.key)));
        let store = Model::default();
        reconcile(&store, true).unwrap();
        let base = store.keys.borrow().clone();
        assert_eq!(inspect_mode(&store).unwrap(), KillSwitch::Strict);
        store.fail.set(Some(marker.key.data4));
        assert!(write_mode(&store, KillSwitch::Routed).is_err());
        assert_eq!(*store.keys.borrow(), base);
        store.fail.set(None);
        write_mode(&store, KillSwitch::Routed).unwrap();
        assert_eq!(inspect_mode(&store).unwrap(), KillSwitch::Routed);
        assert!(base.is_subset(&store.keys.borrow()));
        assert_eq!(store.keys.borrow().len(), base.len() + 1);
        store.fail_commit.set(true);
        assert!(write_mode(&store, KillSwitch::Strict).is_err());
        assert_eq!(inspect_mode(&store).unwrap(), KillSwitch::Routed);
        store.fail_commit.set(false);
        write_mode(&store, KillSwitch::Strict).unwrap();
        assert_eq!(*store.keys.borrow(), base);
        write_mode(&store, KillSwitch::Routed).unwrap();
        store.keys.borrow_mut().remove(&base_rules()[0].key.data4);
        assert!(inspect_mode(&store).is_err());
        reconcile(&store, false).unwrap();
        assert_eq!(inspect_mode(&store).unwrap(), KillSwitch::Off);
        assert!(store.keys.borrow().is_empty());
    }
    #[test]
    fn direct_permission_uses_a_system_identity_and_dns_stays_higher_priority() {
        let mut identity = ConditionValue::new(&Condition::System).unwrap();
        let active = identity.as_condition();
        assert!(same(active.fieldKey, FWPM_CONDITION_ALE_USER_ID));
        assert_eq!(active.conditionValue.r#type, FWP_SECURITY_DESCRIPTOR_TYPE);
        // SAFETY: this is the live self-relative descriptor owned by identity.
        let sd = unsafe { &*active.conditionValue.Anonymous.sd };
        assert!(sd.size > 0 && !sd.data.is_null());
        let priority = Priority::Routed as u8;
        assert!(priority < Priority::Dns as u8 && priority > Priority::Deny as u8);
    }
    #[test]
    fn failed_add_delete_or_commit_is_atomic() {
        for rule in base_rules() {
            let store = Model::default();
            store.fail.set(Some(rule.key.data4));
            assert!(reconcile(&store, true).is_err());
            assert!(!inspect(&store).unwrap());
            store.fail.set(None);
            reconcile(&store, true).unwrap();
            store.fail.set(Some(rule.key.data4));
            assert!(reconcile(&store, false).is_err());
            assert!(inspect(&store).unwrap());
            store.fail.set(None);
            store.fail_commit.set(true);
            assert!(reconcile(&store, false).is_err());
            assert!(inspect(&store).unwrap());
        }
    }
}
