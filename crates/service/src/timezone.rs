//! Системный часовой пояс.

use std::io;
use std::mem::zeroed;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_NOT_ALL_ASSIGNED, ERROR_SUCCESS, GetLastError, HANDLE, SYSTEMTIME,
};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SE_TIME_ZONE_NAME,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::System::Time::{
    DYNAMIC_TIME_ZONE_INFORMATION, EnumDynamicTimeZoneInformation, GetDynamicTimeZoneInformation,
    SetDynamicTimeZoneInformation, TIME_ZONE_ID_INVALID,
};
use zzzvpn_core::journal::{SavedTimezone, Season};
use zzzvpn_core::timezone::CurrentZone;

use crate::win::{check, from_wide};

const TIME_ZONE_ID_DAYLIGHT: u32 = 2;

pub fn current() -> CurrentZone {
    let Ok((zone, season)) = read() else {
        return CurrentZone::default();
    };
    let seasonal = if season == TIME_ZONE_ID_DAYLIGHT { zone.DaylightBias } else { zone.StandardBias };
    CurrentZone { name: from_wide(&zone.TimeZoneKeyName), utc_offset_minutes: -(zone.Bias + seasonal) }
}

pub fn save() -> io::Result<SavedTimezone> {
    let (zone, _) = read()?;
    Ok(SavedTimezone {
        key: from_wide(&zone.TimeZoneKeyName),
        dynamic_daylight_disabled: zone.DynamicDaylightTimeDisabled,
        bias: zone.Bias,
        standard: season(&zone.StandardName, zone.StandardBias, &zone.StandardDate),
        daylight: season(&zone.DaylightName, zone.DaylightBias, &zone.DaylightDate),
    })
}

pub fn restore(saved: &SavedTimezone) -> io::Result<()> {
    // SAFETY: структура состоит из чисел и массивов, для которых нули допустимы.
    let mut zone: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { zeroed() };
    zone.Bias = saved.bias;
    copy_text(&mut zone.StandardName, &saved.standard.name);
    zone.StandardBias = saved.standard.bias;
    zone.StandardDate = date(saved.standard.starts);
    copy_text(&mut zone.DaylightName, &saved.daylight.name);
    zone.DaylightBias = saved.daylight.bias;
    zone.DaylightDate = date(saved.daylight.starts);
    copy_text(&mut zone.TimeZoneKeyName, &saved.key);
    zone.DynamicDaylightTimeDisabled = saved.dynamic_daylight_disabled;
    write(&zone)?;
    let checked = save()?;
    if checked.key != saved.key
        || checked.dynamic_daylight_disabled != saved.dynamic_daylight_disabled
        || checked.bias != saved.bias
        || checked.standard.bias != saved.standard.bias
        || checked.daylight.bias != saved.daylight.bias
    {
        return Err(io::Error::other("Не удалось вернуть часовой пояс"));
    }
    Ok(())
}

/// Устанавливает пояс по его имени в Windows вместе с правилами перехода на летнее время.
pub fn set(name: &str) -> io::Result<()> {
    if save().is_ok_and(|s| s.key == name && !s.dynamic_daylight_disabled) {
        return Ok(());
    }
    write(&find(name)?)
}

pub(crate) fn find(name: &str) -> io::Result<DYNAMIC_TIME_ZONE_INFORMATION> {
    for index in 0.. {
        // SAFETY: функция заполняет переданную структуру; нулевое начальное значение допустимо.
        let mut zone: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { zeroed() };
        if unsafe { EnumDynamicTimeZoneInformation(index, &mut zone) } != ERROR_SUCCESS {
            break;
        }
        if from_wide(&zone.TimeZoneKeyName) == name {
            return Ok(zone);
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

fn read() -> io::Result<(DYNAMIC_TIME_ZONE_INFORMATION, u32)> {
    // SAFETY: функция заполняет переданную структуру; нулевое начальное значение допустимо.
    let mut zone: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { zeroed() };
    let season = unsafe { GetDynamicTimeZoneInformation(&mut zone) };
    if season == TIME_ZONE_ID_INVALID { Err(io::Error::last_os_error()) } else { Ok((zone, season)) }
}

fn write(zone: &DYNAMIC_TIME_ZONE_INFORMATION) -> io::Result<()> {
    enable_privilege()?;
    // SAFETY: указатель на полностью заполненную структуру.
    check(unsafe { SetDynamicTimeZoneInformation(zone) })
}

/// Право менять пояс у службы есть, но по умолчанию выключено.
fn enable_privilege() -> io::Result<()> {
    // SAFETY: все указатели действительны на время вызовов, описатель закрывается в конце.
    unsafe {
        let mut token: HANDLE = null_mut();
        check(OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token))?;
        let mut privileges = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES { Luid: zeroed(), Attributes: SE_PRIVILEGE_ENABLED }],
        };
        let mut result =
            check(LookupPrivilegeValueW(null_mut(), SE_TIME_ZONE_NAME, &mut privileges.Privileges[0].Luid));
        if result.is_ok() {
            result = check(AdjustTokenPrivileges(token, 0, &privileges, 0, null_mut(), null_mut()));
            if result.is_ok() && GetLastError() == ERROR_NOT_ALL_ASSIGNED {
                result = Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        CloseHandle(token);
        result
    }
}

fn season(name: &[u16], bias: i32, starts: &SYSTEMTIME) -> Season {
    Season {
        name: from_wide(name),
        bias,
        starts: [
            starts.wYear,
            starts.wMonth,
            starts.wDayOfWeek,
            starts.wDay,
            starts.wHour,
            starts.wMinute,
            starts.wSecond,
            starts.wMilliseconds,
        ],
    }
}

fn date([year, month, day_of_week, day, hour, minute, second, milliseconds]: [u16; 8]) -> SYSTEMTIME {
    SYSTEMTIME {
        wYear: year,
        wMonth: month,
        wDayOfWeek: day_of_week,
        wDay: day,
        wHour: hour,
        wMinute: minute,
        wSecond: second,
        wMilliseconds: milliseconds,
    }
}

fn copy_text(target: &mut [u16], text: &str) {
    let room = target.len() - 1;
    for (unit, value) in target[..room].iter_mut().zip(text.encode_utf16()) {
        *unit = value;
    }
}
