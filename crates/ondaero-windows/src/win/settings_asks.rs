// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::UI::Controls::Dialogs::{CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING,
    SW_SHOWNORMAL, TPM_NONOTIFY, TPM_RETURNCMD, TPM_TOPALIGN, TrackPopupMenuEx,
};
use windows::core::{HSTRING, PCWSTR, w};

use super::{App, nested, with_app};
use crate::panel::{self, Key};
use crate::updating::Updating;

/// A row's button was pressed.
pub(super) fn press(key: Key) {
    let owner = with_app(|app| app.settings_window.as_ref().map(|w| w.hwnd)).flatten();
    match key {
        // Asked in their rows first (settings_window.rs): pressed here, they were answered.
        Key::ClearClipboard => {
            with_app(App::clips_clear);
        }
        Key::ClearLeftOut => {
            with_app(App::clips_clear_left_out);
        }
        Key::ClearChat => {
            with_app(|app| {
                app.assistant_clear();
                app.draw_settings();
            });
        }
        Key::AddIgnoredApp => add_ignored(owner),
        Key::BotColor | Key::BotGlow => own_colour(owner, key),
        Key::Update => {
            with_app(App::settings_update);
        }
        Key::Do(act) => super::onboarding::press(act),
        // Welcome again, for a hub after all.
        Key::ConnectHub => {
            with_app(App::show_welcome);
        }
        Key::Invite => invite(),
        Key::HubDevice(place) => {
            if let Some(device) = panel::hub_note().devices.get(place).cloned() {
                off_hub(device.id, false);
            }
        }
        Key::EarlierSignIns => {
            let devices = panel::hub_note().devices;
            for place in panel::earlier_sign_ins(&devices) {
                off_hub(devices[place].id.clone(), false);
            }
        }
        Key::ApiToken(place) => {
            if let Some(key) = panel::hub_note()
                .keys
                .and_then(|keys| keys.into_iter().nth(place))
            {
                super::account::revoke_key(key.id);
            }
        }
        Key::LeaveHub | Key::SignOut => {
            let me = panel::hub_note()
                .devices
                .into_iter()
                .find(|device| device.me)
                .map(|device| device.id);
            off_hub(me.unwrap_or_default(), true);
        }
        Key::ForgetHub if !panel::hub_note().flow.busy => forget_stale_hub(),
        Key::DeleteAccount => super::account::ask_delete_code(),
        Key::SaveSettings => save_settings(owner),
        Key::LoadSettings => load_settings(owner),
        Key::BugReport => {
            // Copied already: the button leads to where it is pasted.
            if panel::notes().report_copied {
                unsafe {
                    let _ = ShellExecuteW(
                        None,
                        w!("open"),
                        &HSTRING::from(crate::report::ISSUES),
                        None,
                        None,
                        SW_SHOWNORMAL,
                    );
                }
            } else {
                with_app(App::copy_report);
            }
        }
        _ => {}
    }
}

/// The settings to a file the person names, and the row saying what came of it.
fn save_settings(owner: Option<HWND>) {
    let Some((owner, text)) = with_app(|app| Some((owner?, app.settings.to_carry()))).flatten()
    else {
        return;
    };
    let kind = super::ru::tr("Ondaero settings");
    let Some(path) = nested(|| {
        super::tasks_window::name_a_file(owner, (kind.as_ref(), "*.json"), "Ondaero settings.json")
    }) else {
        return;
    };
    let saved = std::fs::write(path, text).is_ok();
    panel::note(|notes| notes.settings_saved = Some(saved));
    with_app(|app| app.draw_settings());
}

/// The settings from a file the person picks, once asked whether to; another file changes nothing.
fn load_settings(owner: Option<HWND>) {
    /// A file of settings is a few kilobytes; more is another file, not read.
    const MOST: u64 = 1 << 20;
    let Some(owner) = owner else {
        return;
    };
    let kind = super::ru::tr("Ondaero settings");
    let Some(path) =
        nested(|| super::tasks_window::pick_kind_of_file(owner, Some((kind.as_ref(), "*.json"))))
    else {
        return;
    };
    let text = std::fs::metadata(&path)
        .is_ok_and(|file| file.len() <= MOST)
        .then(|| std::fs::read_to_string(&path).ok())
        .flatten();
    with_app(|app| {
        let next = text.and_then(|text| app.settings.carried(&text));
        panel::note(|notes| notes.settings_loaded = Some(next.is_some()));
        if let Some(next) = next {
            app.adopt(next);
        }
        app.draw_settings();
    });
}

/// A new code for a device to join with, and its QR code, shown on the page.
fn invite() {
    let Some(dir) = super::sync::dir() else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("ondaero-invite".into())
        .spawn(move || {
            let made = super::joining::invite(&dir, "owner");
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs());
            panel::note_hub(|note| {
                note.invite = made.map(|(code, link, seconds)| {
                    (code, crate::share::qr_rows(&link), now + seconds)
                });
            });
            super::sync::refresh();
        });
}

/// A device taken off the hub; `leaving`, this computer itself, whose hub is forgotten here even if the hub is out
/// of reach (it then still lists it, for an owner to remove).
fn off_hub(id: String, leaving: bool) {
    let Some(dir) = super::sync::dir() else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("ondaero-remove".into())
        .spawn(move || {
            if !id.is_empty() {
                super::joining::remove(&dir, &id);
            }
            if leaving {
                super::secret::forget(&dir);
                crate::line::Hub::forget(&dir);
                super::sync::left();
            }
            super::sync::refresh();
        });
}

/// The hub configuration no pinned hub loads from (the first version's, a token left alone, a `hub.json` that can't
/// be read) deleted, so this computer can join again. A pinned hub that loads is left as it is: that one is left
/// with "Leave this hub".
fn forget_stale_hub() {
    let Some(dir) = super::sync::dir() else {
        return;
    };
    if crate::line::Hub::load(&dir)
        .filter(crate::line::Hub::trusted)
        .is_some()
    {
        return;
    }
    super::secret::forget(&dir);
    crate::line::Hub::forget(&dir);
    panel::note_hub(|note| {
        note.stale = false;
        note.flow.status = None;
    });
    super::sync::refresh();
}

thread_local! {
    /// The colour dialog's sixteen colours of one's own, kept for as long as Isle runs.
    static CUSTOM: std::cell::Cell<[COLORREF; 16]> = const { std::cell::Cell::new([COLORREF(0xff_ff_ff); 16]) };
}

/// A colour of one's own for `key`'s row (the assistant's or its glow's), picked in Windows' own colour dialog,
/// which starts at the one set now; Cancel leaves it as it was.
fn own_colour(owner: Option<HWND>, key: Key) {
    let Some(owner) = owner else {
        return;
    };
    let Some([r, g, b]) = with_app(|app| panel::own_colour(&app.settings, key)) else {
        return;
    };
    let mut custom = CUSTOM.get();
    let mut choose = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: owner,
        rgbResult: COLORREF(u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16),
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_RGBINIT | CC_FULLOPEN,
        ..Default::default()
    };
    let picked = nested(|| unsafe { ChooseColorW(&mut choose).as_bool() });
    CUSTOM.set(custom);
    if picked {
        let rgb = choose.rgbResult.0;
        let picked = [rgb as u8, (rgb >> 8) as u8, (rgb >> 16) as u8];
        with_app(|app| {
            let next = panel::with_own_colour(&app.settings, key, picked);
            app.adopt(next);
        });
    }
}

/// How many of the programs that copied lately the Add menu offers.
const RECENT: usize = 6;

/// "Add…": the programs that copied lately, then those with a window open now, as a menu under the button (each part
/// under its heading, as Windows' jump lists have them); then every installed one, and any program by its file.
fn add_ignored(owner: Option<HWND>) {
    let Some(owner) = owner else {
        return;
    };
    let Some((at, ignored, copied)) = with_app(|app| {
        let window = app.settings_window.as_ref()?;
        let copied = app.clips_copied_from();
        Some((
            window.menu_place(Key::AddIgnoredApp, &app.settings)?,
            app.settings.left_out(),
            copied,
        ))
    })
    .flatten() else {
        return;
    };
    // Isle's own copies (a bug report, a card copied again) are no app to leave out.
    let own = std::env::current_exe()
        .ok()
        .and_then(|exe| {
            exe.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_default();
    let recent: Vec<(String, String)> =
        crate::clips::recent_programs(copied.iter().map(String::as_str), &ignored, &own, RECENT)
            .iter()
            .map(|path| super::apps::program(path))
            .collect();
    let open: Vec<(String, String)> = super::apps::open_programs()
        .into_iter()
        .filter(|(file, _)| {
            !crate::clips::ignored(file, &ignored)
                && !recent
                    .iter()
                    .any(|(have, _)| have.eq_ignore_ascii_case(file))
        })
        .collect();
    let file = nested(|| {
        let mut installed = super::desk::installed_programs();
        installed.retain(|(file, _)| {
            !crate::clips::ignored(file, &ignored) && !file.eq_ignore_ascii_case(&own)
        });
        match menu(owner, at, &recent, &open, &installed)? {
            Picked::Listed(place) => recent
                .iter()
                .chain(&open)
                .chain(&installed)
                .nth(place)
                .map(|(file, _)| file.clone()),
            Picked::File => {
                let path = super::tasks_window::pick_kind_of_file(
                    owner,
                    Some((super::ru::tr("Programs").as_ref(), "*.exe")),
                )?;
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .filter(|name| !name.eq_ignore_ascii_case(&own))
            }
        }
    });
    if let Some(file) = file {
        with_app(|app| {
            let mut next = app.settings.clone();
            next.clipboard_ignored_apps =
                crate::clips::ignore_too(&app.settings.clipboard_ignored_apps, &file);
            app.adopt(next);
        });
    }
}

/// A program as the menu names it: its name, and its file where the name doesn't say it.
fn shown(file: &str, name: &str) -> String {
    if name.eq_ignore_ascii_case(file)
        || name.eq_ignore_ascii_case(&crate::apps::name_from_path(file))
    {
        file.to_owned()
    } else {
        format!("{name}  ({file})")
    }
}

/// What was picked in the Add menu: a program by its place among all it lists, or "Choose a file…".
enum Picked {
    Listed(usize),
    File,
}

/// The Add menu's "Choose a file…", past any program's place.
const CHOOSE_FILE: usize = 60_000;

/// The Add menu at `at` on the screen: "Copied from lately" and "Open now", each heading greyed with its programs
/// under it, the installed ones in a menu of their own, then "Choose a file…"; a program's place is among `recent`,
/// `open`, then `installed`.
fn menu(
    owner: HWND,
    at: (i32, i32),
    recent: &[(String, String)],
    open: &[(String, String)],
    installed: &[(String, String)],
) -> Option<Picked> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let mut place = 0usize;
        for (heading, programs) in [("Copied from lately", recent), ("Open right now", open)] {
            if programs.is_empty() {
                continue;
            }
            if place > 0 {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            let _ = AppendMenuW(
                menu,
                MF_STRING | MF_GRAYED,
                0,
                &HSTRING::from(super::ru::tr(heading).as_ref()),
            );
            for (file, name) in programs {
                place += 1;
                let _ = AppendMenuW(menu, MF_STRING, place, &HSTRING::from(shown(file, name)));
            }
        }
        if place > 0 {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        }
        // Destroyed with the menu it hangs from.
        if !installed.is_empty()
            && let Ok(all) = CreatePopupMenu()
        {
            for (file, name) in installed.iter().take(CHOOSE_FILE - 1 - place) {
                place += 1;
                let _ = AppendMenuW(all, MF_STRING, place, &HSTRING::from(shown(file, name)));
            }
            let words = HSTRING::from(super::ru::tr("Installed programs").as_ref());
            if AppendMenuW(menu, MF_POPUP, all.0 as usize, &words).is_err() {
                let _ = DestroyMenu(all);
            }
        }
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CHOOSE_FILE,
            &HSTRING::from(super::ru::tr("Choose a file\u{2026}").as_ref()),
        );
        let picked = TrackPopupMenuEx(
            menu,
            (TPM_RETURNCMD | TPM_NONOTIFY | TPM_TOPALIGN).0,
            at.0,
            at.1,
            owner,
            None,
        );
        let _ = DestroyMenu(menu);
        match picked.0 as usize {
            0 => None,
            CHOOSE_FILE => Some(Picked::File),
            place => Some(Picked::Listed(place - 1)),
        }
    }
}

impl App {
    /// What Settings says that is no setting, as it is now; whether it changed.
    pub(super) fn settings_notes(&mut self) -> bool {
        let update = self.updates.note();
        let chat = !self.assistant.chat.items.is_empty();
        let left_out_kept = self.clips_left_out_kept();
        let now = (super::island::now_ms() / 1000).max(0) as u64;
        let offset = super::shelf::history::clock_offset() / 1000;
        let (agents_found, agents_refused) = self.agents.noted();
        panel::note(|notes| {
            notes.update = update;
            notes.chat = chat;
            notes.left_out_kept = left_out_kept;
            notes.now = now;
            notes.offset = offset;
            notes.agents_found = agents_found;
            notes.agents_refused = agents_refused;
        })
    }

    /// The About page's update button: Update or Try again for a version found, Check now otherwise.
    fn settings_update(&mut self) {
        match self.updates.note().updating {
            Updating::Out(version) | Updating::Failed(version, _) => self.updates.install(version),
            Updating::Current => self.updates.look_now(),
            Updating::Downloading(_) => {}
        }
        self.draw_settings();
    }

    /// The bug report on the clipboard, and Settings saying so.
    fn copy_report(&mut self) {
        let Some(owner) = self.settings_window.as_ref().map(|w| w.hwnd) else {
            return;
        };
        let notes = panel::notes();
        let (title, why, _) = crate::updating::update_row(
            &notes.update,
            self.settings.check_updates,
            notes.now,
            notes.offset,
        );
        let facts = super::report::facts(
            (self.graphics.adapter_name(), self.graphics.software()),
            self.island.blur(),
            format!("{title}. {why}"),
        );
        super::field::set_clipboard(owner, &crate::report::text(&facts, &self.settings));
        panel::note(|notes| notes.report_copied = true);
        self.draw_settings();
    }
}
