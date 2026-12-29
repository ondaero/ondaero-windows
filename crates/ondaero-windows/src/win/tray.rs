// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RegGetValueW,
};
use windows::Win32::UI::Controls::LoadIconWithScaleDown;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_LARGE_ICON, NIIF_USER, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, HICON, HMENU, LoadIconW,
    MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, PostMessageW, SetForegroundWindow,
    TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx, WM_APP,
    WM_NULL,
};
use windows::core::{PCWSTR, w};

use crate::settings::{Look, Settings, Shape};

/// What the icon sends the island's window: a click, a right-click.
pub const TRAY_MESSAGE: u32 = WM_APP + 2;
/// Of those: the message it showed was clicked (NIN_BALLOONUSERCLICK).
pub const MESSAGE_CLICKED: u32 = 0x0400 + 5;
const ICON_ID: u32 = 1;

/// The menu's choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Open,
    Settings,
    /// The Tasks window.
    Tasks,
    /// Update to the newer version found.
    Update,
    Look(Look),
    Shape(Shape),
    HideInFullscreen,
    OpenOnHover,
    /// The island on the screen, or Tasks alone.
    IslandOn,
    StartWithWindows,
    /// The clipboard's text or link, sent to the phone.
    SendToPhone,
    Quit,
}

const CHOICES: &[(u32, Choice)] = &[
    (1, Choice::Open),
    (2, Choice::Settings),
    (4, Choice::Tasks),
    (3, Choice::Update),
    (10, Choice::Look(Look::Black)),
    (11, Choice::Look(Look::Glass)),
    (20, Choice::Shape(Shape::Notch)),
    (21, Choice::Shape(Shape::Pill)),
    (40, Choice::OpenOnHover),
    (41, Choice::HideInFullscreen),
    (42, Choice::StartWithWindows),
    (43, Choice::IslandOn),
    (50, Choice::SendToPhone),
    (99, Choice::Quit),
];

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    /// The main display's scale (as a DPI), and whether the taskbar was light, the icon was made for.
    made_for: (u32, bool),
}

impl Tray {
    pub fn new(hwnd: HWND) -> Self {
        let made_for = ((taskbar_scale() * 96.0) as u32, taskbar_light());
        let icon = mark_icon(f64::from(made_for.0) / 96.0, made_for.1);
        let tray = Self {
            hwnd,
            icon,
            made_for,
        };
        tray.add();
        tray
    }

    /// Shows the icon (again, after Explorer restarted: its taskbar is new and empty).
    pub fn add(&self) {
        let mut data = self.data();
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &data);
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
        }
    }

    /// The main display's scale changed, or the taskbar turned light or dark: the icon at its new size, in the
    /// taskbar's own contrast.
    pub fn refresh(&mut self) {
        let now = ((taskbar_scale() * 96.0) as u32, taskbar_light());
        if now == self.made_for {
            return;
        }
        self.made_for = now;
        let old = self.icon;
        self.icon = mark_icon(f64::from(now.0) / 96.0, now.1);
        let mut data = self.data();
        data.uFlags = NIF_ICON;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
            let _ = DestroyIcon(old);
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ICON_ID,
            uCallbackMessage: TRAY_MESSAGE,
            hIcon: self.icon,
            ..Default::default()
        };
        let tip: Vec<u16> = "Ondaero".encode_utf16().collect();
        data.szTip[..tip.len()].copy_from_slice(&tip);
        data
    }

    /// Windows' own notification, from the icon: `title` over `text`.
    pub fn say(&self, title: &str, text: &str) {
        let mut data = self.data();
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON;
        // Windows shows nothing without text: a title alone is the text.
        let (title, text) = if text.is_empty() {
            ("Ondaero", title)
        } else {
            (title, text)
        };
        fill(&mut data.szInfoTitle, title);
        fill(&mut data.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    /// The window the menu belongs to.
    pub fn menu_owner(&self) -> HWND {
        self.hwnd
    }
}

/// The menu at `at` (the screen's point Windows gave, for the keyboard's Shift+F10 too) or else at the pointer, for
/// `owner`'s icon; what was picked, if anything.
pub fn menu(
    owner: HWND,
    settings: &Settings,
    starts_with_windows: bool,
    update: Option<&str>,
    at: Option<POINT>,
) -> Option<Choice> {
    {
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            // The submenus are the menu's once appended, and destroyed with it.
            let submenu = || {
                CreatePopupMenu().inspect_err(|_| {
                    let _ = DestroyMenu(menu);
                })
            };
            // Each line in the language chosen now (the menu is made anew each time, so a switch shows at once).
            let words = |text: &str| windows::core::HSTRING::from(super::ru::tr(text).as_ref());
            let item = |menu: HMENU, id: u32, text: &str, checked: bool| {
                let _ = AppendMenuW(
                    menu,
                    MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED },
                    id as usize,
                    &words(text),
                );
            };
            item(menu, 1, "Open Ondaero", false);
            item(menu, 2, "Settings\u{2026}", false);
            item(menu, 4, "Tasks\u{2026}", false);
            if let Some(version) = update {
                item(menu, 3, &format!("Update to Ondaero {version}"), false);
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            item(menu, 43, "Show the Dock", settings.island_on);
            let look = submenu().ok()?;
            item(look, 10, "Black", settings.look == Look::Black);
            item(look, 11, "Glass", settings.look == Look::Glass);
            let _ = AppendMenuW(menu, MF_POPUP, look.0 as usize, &words("Island"));
            let shape = submenu().ok()?;
            item(shape, 20, "Notch", settings.shape == Shape::Notch);
            item(shape, 21, "Pill", settings.shape == Shape::Pill);
            let _ = AppendMenuW(menu, MF_POPUP, shape.0 as usize, &words("Shape"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            item(menu, 40, "Open on hover", settings.open_on_hover);
            item(menu, 41, "Hide in full screen", settings.hide_in_fullscreen);
            item(menu, 42, "Start with Windows", starts_with_windows);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            item(menu, 50, "Send the clipboard to the phone", false);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            item(menu, 99, "Quit Ondaero", false);
            let at = at.unwrap_or_else(|| {
                let mut at = POINT::default();
                let _ = GetCursorPos(&mut at);
                at
            });
            // In front, so the menu closes when clicked away from (Windows' own rule for tray menus).
            let _ = SetForegroundWindow(owner);
            let picked = TrackPopupMenuEx(
                menu,
                (TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN).0,
                at.x,
                at.y,
                owner,
                None,
            );
            // So the next menu opens at once and closes as it should (Windows' rule for a menu shown this way).
            let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            CHOICES
                .iter()
                .find(|(id, _)| *id as i32 == picked.0)
                .map(|&(_, choice)| choice)
        }
    }
}

/// `words` into one of Windows' fixed places for text, as many whole characters as fit before its end mark.
fn fill(place: &mut [u16], words: &str) {
    let mut at = 0;
    for c in words.chars() {
        let mut pair = [0u16; 2];
        let units = c.encode_utf16(&mut pair);
        if at + units.len() >= place.len() {
            break;
        }
        place[at..at + units.len()].copy_from_slice(units);
        at += units.len();
    }
    place[at] = 0;
}

impl Drop for Tray {
    fn drop(&mut self) {
        let data = self.data();
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            let _ = DestroyIcon(self.icon);
        }
    }
}

/// The main display's scale, where the notification area is (its icons are as big as that display's small icons).
fn taskbar_scale() -> f64 {
    let primary = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    let (mut dpi, mut unused) = (96u32, 96u32);
    let _ = unsafe { GetDpiForMonitor(primary, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused) };
    f64::from(dpi.max(96)) / 96.0
}

/// Ondaero's mark as big as the notification area's icons at `scale`, white on a dark taskbar (resource 2 of
/// build.rs) and dark on a light one (3): the picture made for that size, or the next larger one made smaller, never a
/// small one stretched.
fn mark_icon(scale: f64, light: bool) -> HICON {
    let side = (16.0 * scale).round().clamp(16.0, 64.0) as i32;
    // MAKEINTRESOURCE(2 or 3): a number where a name goes, never read as a pointer.
    let name = PCWSTR(std::ptr::without_provenance(if light { 3 } else { 2 }));
    unsafe {
        let instance = GetModuleHandleW(None).ok().map(Into::into);
        LoadIconWithScaleDown(instance, name, side, side)
            .or_else(|_| LoadIconW(instance, name))
            .unwrap_or_default()
    }
}

/// Whether the taskbar is light (Settings → Personalization → Colors: Windows mode); dark when Windows doesn't say.
fn taskbar_light() -> bool {
    let mut light = 0u32;
    let mut size = size_of::<u32>() as u32;
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut size),
        )
    };
    found.is_ok() && light != 0
}

/// Whether Isle starts when you sign in to Windows: its entry in your own Run list, and not turned off in Windows'
/// Settings → Apps → Startup (or Task Manager's Startup apps), which keeps its own word beside the list.
pub fn starts_with_windows() -> bool {
    let mut size = 0u32;
    let listed = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            w!("Ondaero"),
            windows::Win32::System::Registry::RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
        .is_ok()
    };
    listed && !startup_off()
}

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
/// Where Windows notes the startup apps turned off: 12 bytes, the first odd for off.
const STARTUP_APPROVED: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");

/// Whether Windows' Startup apps has Isle turned off.
fn startup_off() -> bool {
    let mut state = [0u8; 12];
    let mut size = state.len() as u32;
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            STARTUP_APPROVED,
            w!("Ondaero"),
            RRF_RT_REG_BINARY,
            None,
            Some(state.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    found.is_ok() && size > 0 && state[0] & 1 == 1
}

/// Puts Isle in your Run list (this program, as it is installed) or takes it out; turned on, Windows' Startup apps'
/// "off" for it is cleared too, so it does start.
pub fn set_starts_with_windows(on: bool) {
    use windows::Win32::System::Registry::{
        HKEY, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW,
    };
    unsafe {
        if on {
            let mut approved = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                STARTUP_APPROVED,
                None,
                KEY_SET_VALUE,
                &mut approved,
            )
            .is_ok()
            {
                let _ = RegDeleteValueW(approved, w!("Ondaero"));
                let _ = RegCloseKey(approved);
            }
        }
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN, None, KEY_SET_VALUE, &mut key).is_err() {
            return;
        }
        if on {
            let path = std::env::current_exe()
                .map(|p| format!("\"{}\"", p.display()))
                .unwrap_or_default();
            let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2);
            let _ = RegSetValueExW(key, w!("Ondaero"), None, REG_SZ, Some(bytes));
        } else {
            let _ = RegDeleteValueW(key, w!("Ondaero"));
        }
        let _ = RegCloseKey(key);
    }
}

/// A note from the tray icon (Windows shows it as a notification): `title` and `words`.
pub fn note(owner: HWND, title: &str, words: &str) {
    use windows::Win32::UI::Shell::{NIF_INFO, NIIF_INFO};
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: owner,
        uID: ICON_ID,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO,
        ..Default::default()
    };
    let put = |into: &mut [u16], text: &str| {
        let text = super::ru::tr(text);
        let wide: Vec<u16> = text.encode_utf16().take(into.len() - 1).collect();
        into[..wide.len()].copy_from_slice(&wide);
    };
    put(&mut data.szInfoTitle, title);
    put(&mut data.szInfo, words);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}
