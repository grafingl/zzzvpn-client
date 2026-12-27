//! Защита от утечек в режиме TUN.
//!
//! Пока она включена, Windows пропускает в интернет только ядро и туннель. Если ядро
//! упадёт, программы останутся без связи, а не выйдут в сеть мимо VPN. Правила живут,
//! пока открыт движок фильтрации: при завершении службы Windows снимает их сама.

use std::io;
use std::mem::zeroed;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::NetworkManagement::IpHelper::ConvertInterfaceAliasToLuid;
use windows_sys::Win32::NetworkManagement::Ndis::NET_LUID_LH;
use windows_sys::Win32::NetworkManagement::WindowsFilteringPlatform::*;
use windows_sys::Win32::System::Rpc::RPC_C_AUTHN_DEFAULT;
use windows_sys::core::GUID;
use zonevpn_core::APP_NAME;
use zonevpn_core::config::{LOCAL_V4, LOCAL_V6};

use crate::win::{check_code, wide};

const SUBLAYER: GUID = GUID::from_u128(0x8f3c1c52_6d1e_4a57_9d0b_5a4e564e0001);
const LAYERS: [GUID; 2] = [FWPM_LAYER_ALE_AUTH_CONNECT_V4, FWPM_LAYER_ALE_AUTH_CONNECT_V6];

const DNS_PORT: u16 = 53;
const DHCP_SERVER_PORTS: [u16; 2] = [67, 547];
const UDP: u8 = 17;

/// Порядок применения правил: побеждает подходящее правило с наибольшим числом.
#[derive(Clone, Copy)]
enum Priority {
    BlockAll = 0,
    LocalNetwork = 1,
    BlockDns = 2,
    Tunnel = 3,
    Core = 4,
}

pub struct LeakGuard {
    engine: HANDLE,
    tunnel: Option<u64>,
}

// SAFETY: описатель движка фильтрации не привязан к потоку.
unsafe impl Send for LeakGuard {}

impl LeakGuard {
    /// Закрывает интернет для всех, кроме ядра. Местная сеть остаётся доступной.
    pub fn engage(core: &Path) -> io::Result<Self> {
        let mut guard = Self { engine: null_mut(), tunnel: None };
        // SAFETY: структуры заполнены нулями там, где это означает «по умолчанию»,
        // и живут до конца вызовов.
        unsafe {
            let mut session: FWPM_SESSION0 = zeroed();
            session.flags = FWPM_SESSION_FLAG_DYNAMIC;
            check_code(FwpmEngineOpen0(null(), RPC_C_AUTHN_DEFAULT as u32, null(), &session, &mut guard.engine))?;
            check_code(FwpmTransactionBegin0(guard.engine, 0))?;
            let mut name = wide(APP_NAME);
            let mut sublayer: FWPM_SUBLAYER0 = zeroed();
            sublayer.subLayerKey = SUBLAYER;
            sublayer.displayData.name = name.as_mut_ptr();
            sublayer.weight = u16::MAX;
            check_code(FwpmSubLayerAdd0(guard.engine, &sublayer, null_mut()))?;
        }
        guard.add_base_rules(core)?;
        // SAFETY: транзакция открыта выше; без завершения Windows отменит все правила.
        check_code(unsafe { FwpmTransactionCommit0(guard.engine) })?;
        Ok(guard)
    }

    fn add_base_rules(&self, core: &Path) -> io::Result<()> {
        let app = AppId::of(core)?;
        self.permit(Priority::Core, &[Condition::App(&app)])?;
        self.permit(Priority::Core, &[Condition::Loopback])?;

        // Windows спрашивает DNS сразу у всех сетевых карт, поэтому DNS роутера закрыт отдельно.
        self.add(&LAYERS, Priority::BlockDns, FWP_ACTION_BLOCK, &[Condition::RemotePort(DNS_PORT)])?;
        for port in DHCP_SERVER_PORTS {
            self.permit(Priority::LocalNetwork, &[Condition::Protocol(UDP), Condition::RemotePort(port)])?;
        }
        for (address, prefix) in LOCAL_V4 {
            let address: Ipv4Addr = address.parse().map_err(|_| io::ErrorKind::InvalidData)?;
            let network = Condition::NetworkV4(address, prefix);
            self.add(&LAYERS[..1], Priority::LocalNetwork, FWP_ACTION_PERMIT, &[network])?;
        }
        for (address, prefix) in LOCAL_V6 {
            let address: Ipv6Addr = address.parse().map_err(|_| io::ErrorKind::InvalidData)?;
            let network = Condition::NetworkV6(address, prefix);
            self.add(&LAYERS[1..], Priority::LocalNetwork, FWP_ACTION_PERMIT, &[network])?;
        }
        self.add(&LAYERS, Priority::BlockAll, FWP_ACTION_BLOCK, &[])
    }

    /// Открывает путь через туннель, который создало ядро.
    pub fn open_tunnel(&mut self) -> io::Result<()> {
        let luid = tunnel_luid()?;
        if self.tunnel != Some(luid) {
            self.permit(Priority::Tunnel, &[Condition::Interface(luid)])?;
            self.tunnel = Some(luid);
        }
        Ok(())
    }

    fn permit(&self, priority: Priority, conditions: &[Condition]) -> io::Result<()> {
        self.add(&LAYERS, priority, FWP_ACTION_PERMIT, conditions)
    }

    fn add(&self, layers: &[GUID], priority: Priority, action: u32, conditions: &[Condition]) -> io::Result<()> {
        // Значения, на которые ссылаются условия, должны жить до конца вызова.
        let mut values: Vec<ConditionValue> = conditions.iter().map(ConditionValue::new).collect();
        let mut conditions: Vec<FWPM_FILTER_CONDITION0> = values.iter_mut().map(ConditionValue::as_condition).collect();
        let mut name = wide(APP_NAME);
        for layer in layers {
            // SAFETY: фильтр и всё, на что он ссылается, живёт до конца вызова.
            unsafe {
                let mut filter: FWPM_FILTER0 = zeroed();
                filter.displayData.name = name.as_mut_ptr();
                filter.layerKey = *layer;
                filter.subLayerKey = SUBLAYER;
                filter.weight.r#type = FWP_UINT8;
                filter.weight.Anonymous.uint8 = priority as u8;
                filter.numFilterConditions = conditions.len() as u32;
                filter.filterCondition = conditions.as_mut_ptr();
                filter.action.r#type = action;
                check_code(FwpmFilterAdd0(self.engine, &filter, null_mut(), null_mut()))?;
            }
        }
        Ok(())
    }
}

impl Drop for LeakGuard {
    fn drop(&mut self) {
        if !self.engine.is_null() {
            // SAFETY: описатель открыт этой структурой; вместе с ним исчезают и правила.
            unsafe { FwpmEngineClose0(self.engine) };
        }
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

enum Condition<'a> {
    App(&'a AppId),
    Loopback,
    Interface(u64),
    Protocol(u8),
    RemotePort(u16),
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
    Loopback,
    Interface(Box<u64>),
    Byte(u8),
    Word(u16),
    NetworkV4(Box<FWP_V4_ADDR_AND_MASK>),
    NetworkV6(Box<FWP_V6_ADDR_AND_MASK>),
}

impl ConditionValue {
    fn new(condition: &Condition) -> Self {
        let (field, kind) = match *condition {
            Condition::App(app) => (FWPM_CONDITION_ALE_APP_ID, ValueKind::App(app.0)),
            Condition::Loopback => (FWPM_CONDITION_FLAGS, ValueKind::Loopback),
            Condition::Interface(luid) => (FWPM_CONDITION_IP_LOCAL_INTERFACE, ValueKind::Interface(Box::new(luid))),
            Condition::Protocol(protocol) => (FWPM_CONDITION_IP_PROTOCOL, ValueKind::Byte(protocol)),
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
        Self { field, kind }
    }

    fn as_condition(&mut self) -> FWPM_FILTER_CONDITION0 {
        // SAFETY: нулевое значение структуры допустимо, нужные поля заполняются ниже.
        let mut condition: FWPM_FILTER_CONDITION0 = unsafe { zeroed() };
        condition.fieldKey = self.field;
        condition.matchType = FWP_MATCH_EQUAL;
        let value = &mut condition.conditionValue;
        match &mut self.kind {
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
