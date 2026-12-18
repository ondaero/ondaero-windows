// SPDX-License-Identifier: GPL-3.0-or-later

//! This computer's time zone by its IANA name ("Europe/Kyiv"), for an Ondaero account's sign-in (`tz`): from the ICU
//! Windows ships since Windows 10 1903 (`icu.dll` in System32), its default zone, else Windows' own zone id mapped
//! by ICU. None where ICU is missing or knows no name: the hub then keeps its own clock (cloud-hub-design.md §2.4).

use std::sync::OnceLock;

use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Time::{DYNAMIC_TIME_ZONE_INFORMATION, GetDynamicTimeZoneInformation};
use windows::core::{s, w};

/// `int32_t ucal_getDefaultTimeZone(UChar *result, int32_t capacity, UErrorCode *ec)`.
type DefaultZone = unsafe extern "C" fn(*mut u16, i32, *mut i32) -> i32;
/// `int32_t ucal_getTimeZoneIDForWindowsID(const UChar *winid, int32_t len, const char *region, UChar *id,
/// int32_t capacity, UErrorCode *status)`.
type ForWindowsId =
    unsafe extern "C" fn(*const u16, i32, *const u8, *mut u16, i32, *mut i32) -> i32;

struct Icu {
    default_zone: Option<DefaultZone>,
    for_windows_id: Option<ForWindowsId>,
}

/// Windows' ICU, loaded once from System32 and nowhere else.
fn icu() -> Option<&'static Icu> {
    static ICU: OnceLock<Option<Icu>> = OnceLock::new();
    ICU.get_or_init(|| unsafe {
        let library = LoadLibraryExW(w!("icu.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let default_zone = GetProcAddress(library, s!("ucal_getDefaultTimeZone"))
            .map(|found| std::mem::transmute::<_, DefaultZone>(found));
        let for_windows_id = GetProcAddress(library, s!("ucal_getTimeZoneIDForWindowsID"))
            .map(|found| std::mem::transmute::<_, ForWindowsId>(found));
        Some(Icu {
            default_zone,
            for_windows_id,
        })
    })
    .as_ref()
}

/// What ICU wrote, if it says it went well (`U_ZERO_ERROR` or a warning, below zero) and it is an IANA name.
fn written(buffer: &[u16], length: i32, status: i32) -> Option<String> {
    let length = usize::try_from(length).ok()?;
    if status > 0 || length == 0 || length > buffer.len() {
        return None;
    }
    let name = String::from_utf16(&buffer[..length]).ok()?;
    iana(&name).then_some(name)
}

/// A name as the hub takes a zone: "Area/Place" (or UTC), letters, digits and `/_+-` only. ICU's "Etc/Unknown" is
/// none.
pub fn iana(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name != "Etc/Unknown"
        && (name.contains('/') || name == "UTC")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/_+-".contains(c))
}

/// This computer's zone, as an IANA name; none if Windows' ICU can't say.
pub fn this_zone() -> Option<String> {
    let icu = icu()?;
    let mut buffer = [0u16; 128];
    if let Some(default_zone) = icu.default_zone {
        let mut status = 0i32;
        let length = unsafe { default_zone(buffer.as_mut_ptr(), buffer.len() as i32, &mut status) };
        if let Some(name) = written(&buffer, length, status) {
            return Some(name);
        }
    }
    let for_windows_id = icu.for_windows_id?;
    let mut info = DYNAMIC_TIME_ZONE_INFORMATION::default();
    unsafe {
        GetDynamicTimeZoneInformation(&mut info);
    }
    let key = &info.TimeZoneKeyName;
    let key_length = key.iter().position(|&c| c == 0).unwrap_or(key.len());
    if key_length == 0 {
        return None;
    }
    let mut status = 0i32;
    let length = unsafe {
        for_windows_id(
            key.as_ptr(),
            key_length as i32,
            std::ptr::null(),
            buffer.as_mut_ptr(),
            buffer.len() as i32,
            &mut status,
        )
    };
    written(&buffer, length, status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_iana_names_are_sent() {
        for good in [
            "Europe/Kyiv",
            "America/Argentina/Buenos_Aires",
            "Etc/GMT+3",
            "UTC",
        ] {
            assert!(iana(good), "{good}");
        }
        for bad in [
            "",
            "Etc/Unknown",
            "FLE Standard Time",
            "Europe/Kyiv\0",
            "GMT",
        ] {
            assert!(!iana(bad), "{bad}");
        }
        let text: Vec<u16> = "Europe/Kyiv".encode_utf16().collect();
        assert_eq!(written(&text, 11, 0).as_deref(), Some("Europe/Kyiv"));
        assert_eq!(written(&text, 11, 1), None);
        assert_eq!(written(&text, 99, 0), None);
    }

    #[test]
    fn this_computer_s_zone_is_a_name_or_none() {
        // Whatever this computer is set to: an IANA name where Windows' ICU is there.
        if let Some(zone) = this_zone() {
            assert!(iana(&zone), "{zone}");
        }
    }
}
