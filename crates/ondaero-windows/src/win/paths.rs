// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::path::PathBuf;

use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::UI::Shell::{
    FOLDERID_LocalAppData, FOLDERID_RoamingAppData, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};
use windows::core::{GUID, PCWSTR, w};

/// %APPDATA%\Ondaero: the user's own, with them on every computer they sign in to.
pub fn roaming() -> PathBuf {
    known(&FOLDERID_RoamingAppData).join("Ondaero")
}

/// %LOCALAPPDATA%\Ondaero: this computer's, all of it fetched or made again if it goes.
pub fn local() -> PathBuf {
    known(&FOLDERID_LocalAppData).join("Ondaero")
}

fn known(folder: &GUID) -> PathBuf {
    // A test that runs the whole app keeps off the person's own data.
    #[cfg(test)]
    if let Some(home) = std::env::var_os("ONDAERO_TEST_HOME") {
        return PathBuf::from(home).join(format!("{:x}", folder.data1));
    }
    unsafe { SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None) }
        .ok()
        .and_then(|path| {
            let text = unsafe { path.to_string() }.ok();
            unsafe { CoTaskMemFree(Some(path.0.cast())) };
            text
        })
        .filter(|text| !text.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

/// Whether `dir` is on a drive mapped to another computer's share (Windows says DRIVE_REMOTE): asked of the drive's
/// letter only, which Windows answers from its own table without reaching that computer.
pub fn network(dir: &std::path::Path) -> bool {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    /// GetDriveTypeW's DRIVE_REMOTE.
    const DRIVE_REMOTE: u32 = 4;
    let text = dir.to_string_lossy();
    let bytes = text.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return false;
    }
    let root: Vec<u16> = format!("{}:\\\0", char::from(bytes[0]))
        .encode_utf16()
        .collect();
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == DRIVE_REMOTE }
}

/// The PATH as Windows has it now: the computer's, then the user's, each from the registry, where an installer writes
/// it (their `%NAMES%` filled in).
pub fn path_now() -> Vec<PathBuf> {
    let machine = w!(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment");
    [
        (HKEY_LOCAL_MACHINE, machine),
        (HKEY_CURRENT_USER, w!("Environment")),
    ]
    .into_iter()
    .filter_map(|(root, key)| registry_text(root, key, w!("Path")))
    .flat_map(|path| {
        path.split(';')
            .map(str::trim)
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .collect::<Vec<_>>()
    })
    .collect()
}

/// A text value in the registry, a REG_EXPAND_SZ's variables filled in (RegGetValueW does that itself).
pub(super) fn registry_text(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<String> {
    let kinds = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
    let mut size = 0u32;
    unsafe { RegGetValueW(root, key, name, kinds, None, None, Some(&mut size)) }
        .ok()
        .ok()?;
    let mut text = vec![0u16; (size as usize).div_ceil(2) + 1];
    let mut size = (text.len() * 2) as u32;
    unsafe {
        RegGetValueW(
            root,
            key,
            name,
            kinds,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    let end = text
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(text.len());
    Some(String::from_utf16_lossy(&text[..end]))
}

/// Ondaero was Isle: its folders (%APPDATA%\Isle, %LOCALAPPDATA%\Isle) become Ondaero's the first time it starts, the
/// paths inside its own files following them, and Isle's entry in the Run list goes (Ondaero's own takes its place
/// when it starts with Windows). Nothing is done once Ondaero has a folder of its own.
pub fn move_from_isle() {
    for (folder, name) in [
        (&FOLDERID_RoamingAppData, "Roaming"),
        (&FOLDERID_LocalAppData, "Local"),
    ] {
        let base = known(folder);
        let (old, new) = (base.join("Isle"), base.join("Ondaero"));
        if new.exists() || !old.is_dir() || std::fs::rename(&old, &new).is_err() {
            continue;
        }
        // The shelf's and clipboard's files kept inside the folder, as their lists name them.
        if let Ok(entries) = std::fs::read_dir(&new) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "json")
                    && let Ok(text) = std::fs::read_to_string(&path)
                {
                    let moved = moved_paths(&text, name);
                    if moved != text {
                        let _ = std::fs::write(&path, moved);
                    }
                }
            }
        }
    }
    forget_isle_autostart();
}

/// `text` (a JSON file of Ondaero's) with each path into AppData\<roaming>\Isle pointing into ...\Ondaero instead: as a
/// path (its backslashes doubled, as JSON writes them) and as a file: link.
fn moved_paths(text: &str, roaming: &str) -> String {
    text.replace(
        &format!("\\\\AppData\\\\{roaming}\\\\Isle\\\\"),
        &format!("\\\\AppData\\\\{roaming}\\\\Ondaero\\\\"),
    )
    .replace(
        &format!("/AppData/{roaming}/Isle/"),
        &format!("/AppData/{roaming}/Ondaero/"),
    )
}

/// Isle's own entry in the Run list, which would start the old program too; Ondaero's in its place.
fn forget_isle_autostart() {
    use windows::Win32::System::Registry::{
        KEY_SET_VALUE, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    };
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Run"),
            None,
            KEY_SET_VALUE,
            &mut key,
        )
        .is_ok()
        {
            let started_with_windows = RegDeleteValueW(key, w!("Isle")).is_ok();
            let _ = RegCloseKey(key);
            // Isle started with Windows: Ondaero does now.
            if started_with_windows {
                super::tray::set_starts_with_windows(true);
            }
        }
    }
}

#[cfg(test)]
mod move_tests {
    #[test]
    fn paths_into_isle_s_folder_move_with_it() {
        let json = r#"{"a":"C:\\Users\\me\\AppData\\Roaming\\Isle\\shelf\\x.jpg","b":"file:///C:/Users/me/AppData/Roaming/Isle/shelf/y.png","c":"C:\\Isle\\z"}"#;
        let moved = super::moved_paths(json, "Roaming");
        assert!(moved.contains(r"AppData\\Roaming\\Ondaero\\shelf\\x.jpg"));
        assert!(moved.contains("AppData/Roaming/Ondaero/shelf/y.png"));
        assert!(moved.contains(r"C:\\Isle\\z"));
    }
}
