// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

mod account;
mod adb;
pub mod agents;
mod alert;
mod alert_spoken;
mod apps;
mod assistant;
mod audio;
mod aura;
mod battery;
mod behaviour;
mod bot;
mod calendar;
pub(crate) use calendar::{minutes_ahead, zone_places};
mod call;
mod capslock;
mod chimes;
mod connectivity;
mod copies;
mod decision;
mod desk;
mod desktop_link;
mod devices;
pub(crate) mod dongles;
mod field;
mod focus;
mod frame;
mod fullscreen;
mod gcal;
mod glass;
mod graphics;
pub mod handoff;
mod http;
mod icons;
mod identity;
mod island;
#[cfg(test)]
mod island_pictures;
mod joining;
mod lyrics;
mod media;
mod mixer;
mod nav;
mod note_pictures;
mod notifications;
mod onboarding;
mod osd;
mod pages;
mod paint;
mod paths;
mod phonecall;
mod privacy;
mod reminders;
mod remote;
mod report;
pub(crate) mod ru;

/// Whether Ondaero's words are in Russian now (Settings' Language, else Windows' display language).
pub(crate) fn russian() -> bool {
    ru::on()
}
mod secret;
mod selection;
mod settings_asks;
mod settings_window;
mod shelf;
mod shortcuts;
#[cfg(test)]
mod side_tests;
mod space;
mod spoken;
mod sync;
mod tasks_hub;
mod tasks_window;
mod text;
mod theme;
mod toasts;
mod touch;
mod tray;
mod updates;
mod usage;
mod voice;
pub mod wave;
mod welcome_window;
mod zone;

use std::cell::RefCell;
use std::path::PathBuf;

use windows::System::DispatcherQueueController;
use windows::UI::Composition::Compositor;
use windows::Win32::Foundation::RECT;
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SSHORTTIME};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::{GetLocalTime, OSVERSIONINFOW};
use windows::Win32::System::Threading::{CreateMutexW, INFINITE};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
    RO_INIT_SINGLETHREADED, RoInitialize,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::HRAWINPUT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, UnregisterHotKey, VK_SHIFT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW,
    DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos, GetSystemMetrics,
    GetWindowThreadProcessId, HICON, IDC_ARROW, IMAGE_ICON, KillTimer, LR_DEFAULTCOLOR, LR_SHARED,
    LoadCursorW, LoadIconW, LoadImageW, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MINMAXINFO, MSG,
    MWMO_INPUTAVAILABLE, MessageBoxW, MsgWaitForMultipleObjectsEx, PBT_APMRESUMEAUTOMATIC,
    PBT_APMRESUMESUSPEND, PM_REMOVE, PeekMessageW, PostMessageW, PostQuitMessage, QS_ALLINPUT,
    RegisterClassExW, RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON, SMTO_ABORTIFHUNG, SW_HIDE,
    SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageTimeoutW,
    SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, WM_ACTIVATE, WM_APP,
    WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_COPYDATA, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_DWMCOLORIZATIONCOLORCHANGED, WM_ENDSESSION, WM_GETMINMAXINFO, WM_GETOBJECT, WM_HOTKEY,
    WM_INPUT, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCCALCSIZE, WM_NCHITTEST, WM_POWERBROADCAST, WM_QUIT, WM_RBUTTONUP, WM_SETTINGCHANGE,
    WM_SIZE, WM_SYSCHAR, WM_SYSKEYDOWN, WM_THEMECHANGED, WM_TIMECHANGE, WM_TIMER,
    WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, w};

use self::alert::{Alert, Lead, SongArt};
use self::graphics::Graphics;
use self::island::{Island, now_ms};
use self::pages::Action;
use self::pages::timer::Ask;
use self::settings_window::{Asked, SettingsWindow};
use self::tasks_window::TasksWindow;
use self::tray::{Choice, TRAY_MESSAGE, Tray};
use self::welcome_window::WelcomeWindow;
use crate::clock::{Hours, Moment};
use crate::layout::State;
use crate::settings::{ClockFormat, Settings};
use crate::timer::Timer;

/// The next minute's tick, and the wait after the pointer leaves before the island closes (COLLAPSE_DELAY_MS).
const CLOCK_TIMER: usize = 1;
const LEAVE_TIMER: usize = 2;
const LEAVE_MS: u32 = 300;
/// What counts the seconds while it shows: a song's times (every quarter second, PROGRESS_REFRESH_MS in media.js)
/// and the timer's time (just after each second).
const TICK_TIMER: usize = 3;
/// Whether a day has gone since the last look for a new version: asked every hour (the first a minute after start).
const UPDATE_TIMER: usize = 4;
const UPDATE_FIRST_MS: u32 = 60_000;
const UPDATE_EVERY_MS: u32 = 3_600_000;
/// The running timer's phase ends; the alert on show is done.
const PHASE_TIMER: usize = 5;
const ALERT_TIMER: usize = 6;
/// Full screen looked at again a moment after Windows said it changed: its word can come before the window has its
/// new size (an app leaving full screen, a browser's F11).
const FULLSCREEN_TIMER: usize = 9;
const FULLSCREEN_AGAIN_MS: u32 = 400;
/// A new song's alert shows this long (STATUS_DURATION); the timer's, REMINDER_DURATION.
const SONG_ALERT_MS: u32 = 2600;
/// A new song's alert waiting for its cover (`media::COVER_WAIT`).
const SONG_TIMER: usize = 96;
const TIMER_ALERT_MS: u32 = 8000;
/// The pointer rested, and the pointer left (asked for with TrackMouseEvent; winuser.h's values).
const WM_MOUSELEAVE: u32 = 0x02A3;
/// The graphics device made anew again in a moment (it could not be just now); the island's frames while a menu, a
/// question or a drag runs its own loop of messages; the settings saved a moment after the last change.
const GRAPHICS_TIMER: usize = 90;
const GRAPHICS_RETRY_MS: u32 = 1000;
const FRAME_TIMER: usize = 91;
const FRAME_MS: u32 = 15;
const SAVE_TIMER: usize = 92;
const SAVE_MS: u32 = 400;
/// A write Windows refused is tried again this often.
const SAVE_RETRY_MS: u32 = 2000;
/// The island at rest this long: what drawing keeps for itself given back (`Graphics::trim`).
const TRIM_TIMER: usize = 93;
const TRIM_MS: u32 = 10_000;
/// The pointer on the closed island this long opens it (Settings' hover delay), wherever on it the pointer moves
/// meanwhile, as GNOME's does (controller.js's hover wait).
const OPEN_TIMER: usize = 94;
const CAPTURE_TIMER: usize = 95;
/// The pointer on the small tab this long opens the island (GNOME's TAB_REST_MS): one only passing by goes on.
const TAB_TIMER: usize = 97;
const TAB_REST_MS: u32 = 100;
/// Isle started again while it runs (the Start menu, a shortcut): the one running opens Settings.
const AGAIN_MESSAGE: u32 = WM_APP + 70;
/// A task's link pressed in this program (`ask_for_task`): opened here if the task is here, in the browser if not.
const LINK_MESSAGE: u32 = WM_APP + 74;
/// What a second start hands over in WM_COPYDATA: a task's id.
const HANDED_TASK: usize = 0x4f4e_5441;
/// Windows' energy saver turned on or off (its blur behind glass goes with it).
const EFFECTS_MESSAGE: u32 = WM_APP + 71;
/// The compositor's rendering device was replaced: everything drawn again.
const REDRAW_MESSAGE: u32 = WM_APP + 72;
/// The first build of Windows 11.
const WINDOWS_11: u32 = 22000;
/// The oldest Windows Isle runs on: Windows 10's version 2004 (the first to give a program an identity package).
const WINDOWS_10: u32 = 19041;

/// The slider held and dragged: the song's place, or the volume.
#[derive(Clone, PartialEq)]
enum Slide {
    Seek,
    Level,
    /// An app's own volume in the mixer (its program's key).
    App(String),
    /// A slider on the Mixer page.
    Mixer(pages::mixer::Who),
}

struct App {
    /// The alert a screen reader was told of last.
    alert_said: Option<alert_spoken::Said>,
    /// The players' icons as found (by app id), and the apps asked about (`player_logos`).
    logos_found: std::sync::Arc<
        std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<Vec<u8>>>>,
    >,
    logos_asked: Vec<String>,
    /// What a press on the island began on: its release acts only on the same target.
    pressed: Option<(pages::Rect, pages::Action)>,
    /// A slider held and dragged (the song's place, the volume): it follows the pointer until let go.
    slide: Option<Slide>,
    /// The output the sound slider held was pressed on.
    slide_on: Option<String>,
    /// The island pressed where it can be dragged by, and dragged since.
    grab: Option<Grab>,
    /// What a click on the notification area's last message does (with the island off).
    tray_does: Option<Action>,
    /// A copy of the island on each other display (Settings → Display → All displays), and whether the island was
    /// brought to a copy's display (it goes back once used).
    copies: Vec<copies::Copy>,
    pointed: bool,
    /// The island opened from the keyboard (a page's shortcut) holds the keys: Esc closes it (`island_key`).
    keys_open: bool,
    /// Where the pointer was (on the screen) on the island last, or as a tab was clicked: the island getting smaller
    /// away from it (the list cleared, a group folded) does not close it until the pointer moves.
    still_at: Option<(i32, i32)>,
    /// Esc is Isle's hot key while the island is open (`follow_escape`).
    escape_held: bool,
    /// The session locked (the lock screen up): what only the user at the desktop would see waits.
    session_locked: bool,
    /// The top of the island's display kept for it (Settings' "Its own space").
    space: space::Space,
    /// Isle's own shortcuts let go while Settings records a new one (so pressing one of them reaches it).
    shortcuts_paused: bool,
    settings: Settings,
    settings_path: PathBuf,
    /// Whether the settings may be saved: not over a file there that couldn't be read (`Settings::load`).
    settings_writable: bool,
    graphics: Graphics,
    island: Island,
    tray: Tray,
    fullscreen: fullscreen::Fullscreen,
    media: media::Media,
    timer: Timer,
    timer_path: PathBuf,
    notifications: notifications::Service,
    reminders: reminders::Service,
    shelf: shelf::Service,
    calendar: calendar::Service,
    phonecall: phonecall::Service,
    sync: sync::Service,
    apps: apps::Service,
    devices: devices::Service,
    usage: usage::Service,
    lyrics: lyrics::Service,
    /// The volume and brightness, the network, and Caps Lock as they change.
    osd: osd::Service,
    online: connectivity::Service,
    caps_lock: capslock::CapsLock,
    /// The music heard for the seekbar's wave.
    wave: wave::Wave,
    call: call::Service,
    agents: agents::Agents,
    assistant: assistant::Service,
    /// The first half of a character typed in two (outside Unicode's first plane).
    high_surrogate: Option<u16>,
    /// The song last told of (its title and artist), so a new one is alerted once.
    told_song: Option<(String, String)>,
    /// Since when the new song's alert has waited for its cover (`media::song_lead`).
    song_waiting: Option<std::time::Instant>,
    /// The tab the pointer rests on (`hover-tabs`), and when the island last opened.
    hover_tab: Option<pages::Kind>,
    /// Where the pointer was over the open island, and the page on then; and where it was as the page turned, until it
    /// goes from there.
    hover_at: Option<(pages::Kind, i32, i32)>,
    hover_rest: Option<(i32, i32)>,
    opened_at: Option<std::time::Instant>,
    /// Out over a full-screen app for its alerts (`alerts-over-fullscreen`): it hides again once they are done.
    surfaced: bool,
    /// Hidden by a full-screen app but waiting for a push up against the top of the screen (`reveal-in-fullscreen`,
    /// `push`): its window hidden, up in the edge (`Island::edge`); and brought out by the push, over the app.
    lurking: bool,
    revealed: bool,
    push: crate::push::Push,
    updates: updates::Updates,
    /// The version the tray last told of, so it says so once.
    told_update: Option<String>,
    /// Settings' window, while it is open.
    settings_window: Option<SettingsWindow>,
    /// The Tasks window, while open.
    tasks_window: Option<TasksWindow>,
    /// Welcome and the steps after it, while open.
    welcome_window: Option<WelcomeWindow>,
    /// Ondaero's window, which Tasks and Settings share.
    shell: Option<Shell>,
    /// The hub's tasks as the Tasks window shows them, kept here while it is closed (the window has them while open).
    planner: Option<crate::planner::Board>,
    /// This computer's own tasks as last written to `tasks-local.json` (none: no file), and whether moving them to
    /// the hub was asked for and waits for the hub's lists.
    local_saved: Option<crate::local_tasks::LocalFile>,
    /// Whether each of the two files may be written: not one that is there and couldn't be read as the app started.
    local_writable: bool,
    unsent_writable: bool,
    /// What the file of changes the hub hasn't taken yet holds now.
    unsent_saved: Option<crate::unsent::Unsent>,
    /// A finger dragging Ondaero's page.
    finger: touch::Finger,
    /// What the file of drafts holds.
    drafts_saved: crate::drafts::Drafts,
    local_move: bool,
    /// Sent to every window when Explorer starts again, its taskbar new and empty.
    taskbar_created: u32,
    /// Whether the pointer is being watched for leaving (it must be asked for again each time it comes back).
    tracking: bool,
    /// The pointer is on the island's own shape (hover opens it as it comes onto that).
    over: bool,
    /// The pointer is on the small tab, waiting out TAB_REST_MS before it opens the island.
    tab_waiting: bool,
    /// Which field on the island has the keyboard, while one has.
    typing: field::Typing,
    /// Settings changed and not yet written (`SAVE_TIMER`).
    unsaved: bool,
    /// Auto-hide's wait under way (`TUCK_TIMER`).
    tuck_waiting: bool,
    /// Listening to Windows' energy saver (its token, to stop).
    saver: Option<i64>,
    _queue: DispatcherQueueController,
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(token) = self.saver.take() {
            let _ = windows::System::Power::PowerManager::RemoveEnergySaverStatusChanged(token);
        }
    }
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// `f` with the app, unless there is none yet (still being made) or it is busy (a message sent to the window while
/// it handles another: Windows asks those of the default handling, which is right for every one Isle gets so).
fn with_app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|app| {
        app.try_borrow_mut()
            .ok()
            .and_then(|mut app| app.as_mut().map(f))
    })
}

pub fn run() {
    // Ondaero was Isle: its folders become Ondaero's before anything reads them.
    paths::move_from_isle();
    let dir = settings_path()
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_default();
    // A test build's: one of the assistant's desktop actions done, and nothing else.
    #[cfg(feature = "probe")]
    if desk::probe::asked() {
        return;
    }
    // The uninstaller's: Isle's identity package taken away before its folder goes.
    if std::env::args()
        .skip(1)
        .any(|arg| arg == "--forget-identity")
    {
        identity::forget(&dir);
        return;
    }
    // Windows 10 (2004) and 11: on an older Windows, said once, plainly, and nothing started.
    let build = windows_build();
    if build != 0 && build < WINDOWS_10 {
        unsafe {
            MessageBoxW(
                None,
                w!(
                    "Ondaero needs Windows 10 or 11.\n\nOndaero runs on Windows 11, and on Windows 10 from version 2004. On this computer, Windows is older."
                ),
                w!("Ondaero"),
                MB_OK | MB_ICONINFORMATION,
            );
        }
        return;
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // One Ondaero at a time: a second start asks the first to open Tasks, and goes.
        let guard = CreateMutexW(None, true, w!("Local\\Ondaero.app"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(first) = FindWindowW(w!("OndaeroIsland"), PCWSTR::null()) {
                let mut process = 0u32;
                GetWindowThreadProcessId(first, Some(&raw mut process));
                // This start was the user's: the first may come to the front.
                let _ = AllowSetForegroundWindow(process);
                match task_asked() {
                    Some(task) => hand_task(first, &task),
                    None => {
                        let _ = PostMessageW(Some(first), AGAIN_MESSAGE, WPARAM(0), LPARAM(0));
                    }
                }
            }
            return;
        }
        if let Err(error) = RoInitialize(RO_INIT_SINGLETHREADED) {
            cannot_start(&error);
            return;
        }
        // Its identity just registered: Isle starts again to have it, letting go of its place first.
        if identity::settle(&dir) == identity::Start::Again {
            if let Ok(guard) = guard {
                let _ = windows::Win32::Foundation::CloseHandle(guard);
            }
            if identity::start_again() {
                return;
            }
            // It didn't start: this one goes on, holding its place again.
            let _ = CreateMutexW(None, true, w!("Local\\Ondaero.app"));
        }
        report::keep_last_error();
        // OLE on this same single-threaded apartment (it joins the one just made): the island's window takes
        // files dropped on it, and the clipboard and drags out use it. Without it Isle runs on, without drops.
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        let app = match start() {
            Ok(app) => app,
            Err(error) => {
                cannot_start(&error);
                return;
            }
        };
        APP.with(|slot| *slot.borrow_mut() = Some(app));
        with_app(|app| app.tick_clock());
        with_app(App::welcome_first_run);
        if let Some(task) = task_asked() {
            with_app(|app| app.open_linked(&task));
        } else if tasks_asked() {
            with_app(App::started_by_hand);
        }
        run_loop();
        // Quit (the tray's Quit, or the window gone): what is unsaved written, then all let go (the icon, the hot
        // keys, the hooks, the app bar: each by its own Drop).
        with_app(App::finish);
        // The bot's drawings too: let go by Windows as the process ends, Direct2D asks DXGI for a new factory then, and
        // that ends Ondaero with an error (0x87a).
        bot::forget_device();
        APP.with(|slot| slot.borrow_mut().take());
    }
}

/// Isle couldn't make its island (Windows' compositor, the graphics device or the window refused): said plainly,
/// with Windows' own words, rather than gone without a trace.
fn cannot_start(error: &windows::core::Error) {
    let words = format!(
        "Ondaero couldn\u{2019}t start.\n\nWindows said: {} (0x{:08X})\n\nRestarting the computer, or updating its graphics driver, usually helps.",
        error.message().trim(),
        error.code().0 as u32,
    );
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(words),
            w!("Ondaero"),
            MB_OK | MB_ICONWARNING,
        );
    }
}

/// The build of Windows running, as Windows itself says (RtlGetVersion: GetVersionEx answers only what the
/// program's manifest names); 0 if unknown.
fn windows_build() -> u32 {
    windows_core::link!("ntdll.dll" "system" fn RtlGetVersion(info: *mut OSVERSIONINFOW) -> i32);
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    if unsafe { RtlGetVersion(&mut info) } == 0 {
        info.dwBuildNumber
    } else {
        0
    }
}

/// Makes everything: the compositor on this thread, the window, the island, the tray icon.
unsafe fn start() -> windows::core::Result<App> {
    let queue = unsafe {
        CreateDispatcherQueueController(DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        })?
    };
    let graphics = Graphics::new(Compositor::new()?)?;
    // The AIs are looked for on the PATH as Windows has it now, not only as it was when Isle started.
    crate::ai::path_also_from(paths::path_now);
    theme::menus_follow_windows();
    let settings_path = settings_path();
    let (settings, settings_writable) = Settings::load(&settings_path);
    ru::choose(settings.language);
    nav::set_dark(window_dark(&settings));
    // Windows' own looks, the island's from its first frame: the accent (the user's, or the one chosen in Settings),
    // and menus dark with Windows.
    nav::set_color(settings.window_color);
    frame::set_zoom(settings.window_zoom);
    theme::follow_looks();
    if !settings_writable {
        crate::report::trouble(
            "The settings couldn\u{2019}t be read; they are not saved until Ondaero starts again",
        );
    }
    let hwnd = unsafe { window()? };
    theme::watch_text_size(hwnd);
    let hours = hours(&settings);
    let mut island = Island::new(hwnd, &graphics, &settings, now(hours), hours)?;
    let timer_path = settings_path.with_file_name("timer.json");
    let (timer, whole) = Timer::load(&timer_path);
    if !whole {
        crate::report::trouble(
            "The timer couldn\u{2019}t be read; it starts from its first lengths",
        );
    }
    let _ = island.set_timer(
        &graphics,
        timer.view(now_ms()),
        timer.config().clone(),
        &settings,
    );
    let tray = Tray::new(hwnd);
    // Energy saver takes Windows' blur behind glass away (and gives it back): told on any thread, answered on
    // this one.
    let window = hwnd.0 as isize;
    let saver = windows::System::Power::PowerManager::EnergySaverStatusChanged(
        &windows::Foundation::EventHandler::new(move |_, _| {
            let hwnd = HWND(window as *mut _);
            unsafe {
                let _ = PostMessageW(Some(hwnd), EFFECTS_MESSAGE, WPARAM(0), LPARAM(0));
            }
            Ok(())
        }),
    )
    .ok();
    // The compositor's own device replaced (its process restarted, or Isle's device made anew): what it shows
    // is empty until drawn again.
    let _ = graphics
        .device
        .RenderingDeviceReplaced(&windows::Foundation::TypedEventHandler::new(move |_, _| {
            let hwnd = HWND(window as *mut _);
            unsafe {
                let _ = PostMessageW(Some(hwnd), REDRAW_MESSAGE, WPARAM(0), LPARAM(0));
            }
            Ok(())
        }));
    let fullscreen = fullscreen::Fullscreen::new(hwnd);
    let media = media::Media::start(hwnd);
    let updates = updates::Updates::start(hwnd, settings_path.with_file_name("updates-looked"));
    let dir = settings_path
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_default();
    let notifications = notifications::Service::start(hwnd, &dir, settings.notifications_direct);
    let reminders = reminders::Service::start(hwnd, &dir);
    let shelf = shelf::Service::start(hwnd, &dir);
    let calendar = calendar::Service::start(hwnd, &dir);
    let phonecall = phonecall::Service::start(hwnd);
    let sync = sync::Service::start(hwnd, &dir);
    // This computer's own tasks (with no hub, at least an empty list to write in), and what its file holds now.
    let (planner, local_saved, unsent_saved, drafts_saved, local_writable, unsent_writable) = {
        let today = tasks_hub::today();
        let mut board = crate::planner::Board::empty();
        let local = crate::local_tasks::load(&dir);
        let local_writable = local.is_ok();
        board.take_local(
            local.unwrap_or_default().as_ref(),
            crate::line::Hub::load(&dir).is_none(),
            today,
        );
        let saved = board.local_file(today);
        let unsent = crate::unsent::load(&dir);
        // With a hub that can't be read, what is unsent stays in its file until it can.
        let unsent_writable = unsent.is_ok()
            && (!dir.join("hub.json").exists() || crate::line::Hub::load(&dir).is_some());
        let unsent = unsent.unwrap_or_default();
        if crate::line::Hub::load(&dir).is_some() {
            board.keep_unsent(unsent.clone());
        }
        let drafts = crate::drafts::load(&dir).ok().flatten().unwrap_or_default();
        // Without a hub nothing typed for one can go back in its place.
        board.take_drafts(if dir.join("hub.json").exists() {
            drafts.clone()
        } else {
            drafts.clone().own()
        });
        (
            board,
            saved,
            unsent,
            drafts,
            local_writable,
            unsent_writable,
        )
    };
    let apps = apps::Service::start(hwnd, &dir);
    let devices = devices::Service::start(hwnd, &dir);
    let usage = usage::Service::start(hwnd, &dir);
    let lyrics = lyrics::Service::start(hwnd);
    let osd = osd::Service::start(hwnd);
    let online = connectivity::Service::start(hwnd);
    let call = call::Service::start(hwnd, settings.call_activity);
    let agents = agents::Agents::start(hwnd);
    let assistant = assistant::Service::start(hwnd, &dir);
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    let mut app = App {
        settings,
        settings_path,
        settings_writable,
        graphics,
        island,
        tray,
        fullscreen,
        media,
        timer,
        timer_path,
        notifications,
        reminders,
        shelf,
        calendar,
        phonecall,
        sync,
        apps,
        devices,
        usage,
        lyrics,
        osd,
        online,
        caps_lock: capslock::CapsLock::default(),
        wave: wave::Wave::new(hwnd),
        call,
        agents,
        assistant,
        high_surrogate: None,
        told_song: None,
        song_waiting: None,
        hover_tab: None,
        hover_at: None,
        hover_rest: None,
        opened_at: None,
        surfaced: false,
        lurking: false,
        revealed: false,
        push: crate::push::Push::default(),
        updates,
        told_update: None,
        settings_window: None,
        tasks_window: None,
        welcome_window: None,
        shell: None,
        planner: Some(planner),
        local_saved,
        unsent_saved,
        drafts_saved,
        finger: touch::Finger::default(),
        local_writable,
        unsent_writable,
        local_move: false,
        shortcuts_paused: false,
        session_locked: false,
        keys_open: false,
        still_at: None,
        escape_held: false,
        copies: Vec::new(),
        pointed: false,
        pressed: None,
        grab: None,
        tray_does: None,
        slide: None,
        slide_on: None,
        logos_found: std::sync::Arc::default(),
        alert_said: None,
        logos_asked: Vec::new(),
        space: space::Space::new(),
        taskbar_created,
        tracking: false,
        over: false,
        tab_waiting: false,
        typing: field::Typing::default(),
        unsaved: false,
        tuck_waiting: false,
        saver,
        _queue: queue,
    };
    app.island.shelf.transfers = app.sync.transfers.list.clone();
    app.sync_timer_begins();
    app.follow_fullscreen();
    app.follow_monitor();
    app.follow_top();
    app.follow_space();
    app.follow_copies();
    app.hang();
    app.capture_settings();
    app.island.notifications.muted = app.settings.notifications_muted;
    app.page_shortcuts();
    app.apps_settings();
    app.devices_settings();
    app.usage_settings();
    app.lyrics_settings();
    app.assistant_shortcut();
    app.routine_starts();
    // The assistant as it looks in Settings, beside an alert that asks too.
    decision::set_bot_look(&app.settings);
    // A phase that ran out while Isle was off ends now; one still running ends on time.
    app.tick_timer();
    unsafe {
        SetTimer(Some(hwnd), UPDATE_TIMER, UPDATE_FIRST_MS, None);
        // What starting up drew with is given back too, as after any motion: before, it was kept until the island
        // first moved.
        SetTimer(Some(hwnd), TRIM_TIMER, TRIM_MS, None);
    }
    if !app.island.hidden {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
    }
    Ok(app)
}

/// The island's window: no frame, on top, never taking the keyboard, out of the taskbar and Alt+Tab, drawn only by
/// the compositor.
unsafe fn window() -> windows::core::Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = w!("OndaeroIsland");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class,
            w!("Ondaero"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
}

/// Which view Ondaero's window shows: Tasks, Settings, or Welcome and the steps after it (no navigation).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Tasks,
    Settings,
    Welcome,
}

/// Ondaero's one window: Tasks, Settings and Welcome draw under its root, each in a visual of its own, one shown at a
/// time. Tasks and Settings switch to the other from its menu (Settings at the foot of Tasks', Tasks above Settings'
/// sections).
struct Shell {
    hwnd: HWND,
    _target: windows::UI::Composition::Desktop::DesktopWindowTarget,
    /// Where the pages are, under the frame's buttons.
    root: windows::UI::Composition::ContainerVisual,
    frame: frame::Frame,
    mode: Mode,
}

/// Ondaero's window: Tasks and Settings in one, one of them shown at a time (`Shell`).
unsafe extern "system" fn main_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // A screen reader asks at any time; its answer is ready without the app.
    if message == WM_GETOBJECT
        && let Some(answer) = spoken::answer(hwnd, wparam, lparam)
    {
        return answer;
    }
    if message == WM_DESTROY {
        spoken::forget(hwnd);
    }
    // The frame is asked of while the app is busy (the window made, moved, maximized) too.
    if message == WM_NCCALCSIZE && wparam.0 != 0 {
        return frame::calc(hwnd, wparam, lparam);
    }
    if message == WM_NCHITTEST {
        return frame::hit(hwnd, wparam, lparam, |x, y| {
            with_app(|app| app.frame_at(x, y)).unwrap_or(false)
        });
    }
    let handled = with_app(|app| {
        // While the window is still being made, it isn't the app's yet.
        let answer = if app.shell.as_ref().is_some_and(|shell| shell.hwnd == hwnd) {
            app.main_message(message, wparam, lparam)
        } else {
            (None, None)
        };
        app.sync_recording();
        app.sync_copies();
        app.recover_graphics();
        answer
    });
    match handled {
        Some((result, Some(later))) => {
            settings_later(later);
            result.unwrap_or(LRESULT(0))
        }
        Some((Some(result), None)) => result,
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

/// What Settings asked for that runs its own loop of messages (a menu) or leaves Isle (a link), with the app free.
fn settings_later(asked: Asked) {
    match asked {
        Asked::Choose {
            key,
            names,
            now,
            at,
        } => {
            let Some(owner) =
                with_app(|app| app.settings_window.as_ref().map(|w| w.hwnd)).flatten()
            else {
                return;
            };
            let chosen = nested(|| settings_window::choose(owner, names, now, at));
            if let Some(chosen) = chosen.filter(|&i| !crate::panel::asks_colour(key, i)) {
                with_app(|app| {
                    let next = crate::panel::choose(&app.settings, key, names, chosen);
                    app.adopt(next);
                    // A choice on the Devices page changes no setting: drawn anew all the same.
                    app.draw_settings();
                });
            } else if chosen.is_some() {
                settings_asks::press(key);
            }
        }
        Asked::Open(link) => unsafe {
            let _ = ShellExecuteW(
                None,
                w!("open"),
                &windows::core::HSTRING::from(link),
                None,
                None,
                SW_SHOWNORMAL,
            );
        },
        // Asked in its row first (settings_window.rs): pressed here, it was answered.
        Asked::Press(crate::panel::Key::ResetSettings) => {
            with_app(|app| {
                // Every option back to its default; what Isle keeps for itself (which AIs it told are
                // connected) stays, as do the user's reminders, events, clipboard and files.
                let next = crate::settings::Settings {
                    agents_announced: app.settings.agents_announced.clone(),
                    onboarding_done: app.settings.onboarding_done,
                    hub_skipped: app.settings.hub_skipped,
                    ..crate::settings::Settings::default()
                };
                app.adopt(next);
                // The timer's lengths too, kept in its own file (as GNOME's reset asks isled for its
                // defaults); a session under way goes on.
                if app.timer.reset_lengths() {
                    app.timer_changed();
                }
            });
        }
        Asked::Press(crate::panel::Key::ClearAppUsage) => {
            with_app(|app| app.apps_clear());
        }
        Asked::Press(key) => settings_asks::press(key),
        Asked::Pick(pick) => {
            let Some(owner) = with_app(|app| app.tasks_window.as_ref().map(|w| w.hwnd)).flatten()
            else {
                return;
            };
            if let Some(path) = nested(|| pick.ask(owner)) {
                with_app(|app| {
                    if let Some(window) = &mut app.tasks_window {
                        window.picked(pick, path);
                    }
                    app.tasks_tell();
                    app.draw_tasks();
                });
            }
        }
        _ => {}
    }
}

/// Messages as they come; while the island moves, a frame each time the screen is composed. At rest it sleeps until
/// a message comes, or the graphics device goes (then it is made anew and everything drawn again).
fn run_loop() {
    let mut msg = MSG::default();
    let mut was_moving = false;
    loop {
        let (moving, removed) = with_app(|app| {
            (
                app.island.moving() || app.island.animating() || app.copies_moving(),
                app.graphics.removed(),
            )
        })
        .unwrap_or((false, None));
        // Come to rest: a while later, what drawing kept is given back.
        if was_moving && !moving {
            with_app(|app| unsafe {
                SetTimer(Some(app.island.hwnd), TRIM_TIMER, TRIM_MS, None);
            });
        }
        was_moving = moving;
        unsafe {
            if !moving {
                let mut buf = [HANDLE::default(); 1];
                let handles = match removed {
                    Some(h) => {
                        buf[0] = h;
                        &buf[..1]
                    }
                    None => &buf[..0],
                };
                let woke = MsgWaitForMultipleObjectsEx(
                    (!handles.is_empty()).then_some(handles),
                    INFINITE,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
                if !handles.is_empty() && woke == WAIT_OBJECT_0 {
                    with_app(App::recover_graphics);
                    continue;
                }
            }
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if moving {
                with_app(|app| {
                    app.frame_all();
                    app.recover_graphics();
                });
                // Until the compositor's next frame: as smooth as the display, and no faster. With nothing composed
                // (the session locked, the display asleep) it can't wait: a frame's time instead, woken by messages.
                if DwmFlush().is_err() {
                    MsgWaitForMultipleObjectsEx(None, 16, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                }
            }
        }
    }
}

/// Runs `run`, which runs a loop of messages of its own (a menu, a question, a drag), with the app free: the frame
/// loop waits for it, so the island's frames come on a timer meanwhile.
fn nested<T>(run: impl FnOnce() -> T) -> T {
    let hwnd = with_app(|app| {
        if app.island.moving() || app.island.animating() || app.copies_moving() {
            unsafe {
                SetTimer(Some(app.island.hwnd), FRAME_TIMER, FRAME_MS, None);
            }
        }
        app.island.hwnd
    });
    let result = run();
    if let Some(hwnd) = hwnd {
        unsafe {
            let _ = KillTimer(Some(hwnd), FRAME_TIMER);
        }
    }
    result
}

/// What a message leaves to do once the app is free again: a menu (at the screen's point the tray gave, if it gave
/// one), or a file dragged out of the Shelf (each runs its own loop of messages).
enum Then {
    Nothing,
    Menu(Option<POINT>),
    Drag,
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // A screen reader asks at any time; its answer is ready without the app.
    if message == WM_GETOBJECT
        && let Some(answer) = spoken::answer(hwnd, wparam, lparam)
    {
        return answer;
    }
    if message == WM_DESTROY {
        spoken::forget(hwnd);
    }
    // A test's pointer is somewhere: this computer's own, lying over the island, says nothing.
    #[cfg(test)]
    if not_pretended(hwnd, message, lparam) {
        return LRESULT(0);
    }
    let handled = with_app(|app| {
        let handled = app.handle(message, wparam, lparam);
        app.settle();
        app.follow_escape();
        app.sync_copies();
        // The island closed, or came back from behind a full-screen app: the alerts that waited, in turn.
        app.agents_resume();
        app.alert_tell();
        app.recover_graphics();
        handled
    });
    match handled {
        Some((Some(result), Then::Nothing)) => result,
        Some((result, Then::Menu(at))) => {
            nested(|| show_menu(at));
            result.unwrap_or(LRESULT(0))
        }
        Some((result, Then::Drag)) => {
            nested(shelf::drag_out);
            result.unwrap_or(LRESULT(0))
        }
        _ => {
            if message == WM_DESTROY {
                unsafe { PostQuitMessage(0) };
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
    }
}

/// The tray's menu (at `at`, else at the pointer), with the app free meanwhile; then what was picked, done.
fn show_menu(at: Option<POINT>) {
    // The menu needs only these; the app stays free for the messages that come while it is open.
    let Some((owner, settings, starts, update)) = with_app(|app| {
        // Offered only while Settings looks for new versions: turned off, the offer goes with it.
        let update = match app.updates.status() {
            updates::Status::Out(version) | updates::Status::Failed(version)
                if app.settings.check_updates =>
            {
                Some(version)
            }
            _ => None,
        };
        (
            app.tray.menu_owner(),
            app.settings.clone(),
            tray::starts_with_windows(),
            update,
        )
    }) else {
        return;
    };
    // The menu needs the island's window in front (Windows' rule for these menus); the window that was in front
    // gets the keyboard back after, unless a choice brought another (Settings).
    let before = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    let choice = tray::menu(owner, &settings, starts, update.as_deref(), at);
    if let Some(choice) = choice {
        with_app(|app| app.choose(choice));
    }
    let typing = with_app(|app| app.typing.held()).unwrap_or(false);
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindow};
        if !typing
            && before != owner
            && !before.is_invalid()
            && IsWindow(Some(before)).as_bool()
            && GetForegroundWindow() == owner
        {
            let _ = SetForegroundWindow(before);
        }
    }
}

/// How far the pointer goes with the island pressed before it is a drag, not a click (CSS px).
const GRAB_AFTER: f64 = 8.0;

#[cfg(test)]
thread_local! {
    /// Where a test says the pointer is: the person's own is never moved.
    static PRETEND: std::cell::Cell<Option<(i32, i32)>> = const { std::cell::Cell::new(None) };
}

/// Whether a move is of this computer's own pointer while a test has one of its own.
#[cfg(test)]
fn not_pretended(hwnd: HWND, message: u32, lparam: LPARAM) -> bool {
    let Some((x, y)) = PRETEND.get().filter(|_| message == WM_MOUSEMOVE) else {
        return false;
    };
    let mut at = POINT {
        x: i32::from(lparam.0 as i16),
        y: i32::from((lparam.0 >> 16) as i16),
    };
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut at);
    }
    (at.x - x).abs() > 2 || (at.y - y).abs() > 2
}

/// The island held by the pointer: where on the screen it was pressed, and whether it is being dragged.
struct Grab {
    from: (i32, i32),
    moving: bool,
}

/// Dragging the island to another edge of its display.
impl App {
    fn grab_start(&mut self) {
        let Some(from) = Self::cursor() else { return };
        self.grab = Some(Grab {
            from,
            moving: false,
        });
        unsafe {
            let _ = KillTimer(Some(self.island.hwnd), OPEN_TIMER);
            SetCapture(self.island.hwnd);
        }
    }

    fn grab_moved(&mut self) {
        let Some(at) = Self::cursor() else { return };
        let after = GRAB_AFTER * self.scale();
        let Some(grab) = &mut self.grab else { return };
        if !grab.moving {
            let gone = f64::from(at.0 - grab.from.0).hypot(f64::from(at.1 - grab.from.1));
            if gone < after {
                return;
            }
            grab.moving = true;
            self.pressed = None;
            if self.island.state != State::Closed {
                self.island
                    .go(&self.graphics, State::Closed, &self.settings);
                self.follow_ticks();
            }
        }
        self.island.carry(&self.graphics, Some(at), &self.settings);
    }

    /// Let go: at the edge nearest the pointer, kept there from now on (`keep`), or back where it was.
    fn grab_end(&mut self, keep: bool) {
        let Some(grab) = self.grab.take() else { return };
        if !grab.moving {
            return;
        }
        unsafe {
            let _ = ReleaseCapture();
        }
        let display = self.island.display;
        if keep && let Some(at) = Self::cursor() {
            let edge = crate::settings::Edge::nearest(
                at,
                [display.left, display.top, display.right, display.bottom],
            );
            if edge != self.settings.island_edge {
                self.settings.island_edge = edge;
                self.save_soon();
                self.draw_settings();
            }
        }
        self.island.carry(&self.graphics, None, &self.settings);
        self.replace();
        self.follow_top();
        self.tracking = false;
        self.over = false;
        self.still_at = Self::cursor();
        self.pointer_gone();
    }
}

impl App {
    fn handle(&mut self, message: u32, wparam: WPARAM, lparam: LPARAM) -> (Option<LRESULT>, Then) {
        let done = (Some(LRESULT(0)), Then::Nothing);
        // The window's point as the island counts, whichever edge it is at.
        let lparam = match message {
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
                let (x, y) = self.island.inner(point(lparam));
                LPARAM((((y as u32 & 0xFFFF) << 16) | (x as u32 & 0xFFFF)) as isize)
            }
            _ => lparam,
        };
        // Typing on the island (`field`): keys, presses in a field, the keyboard taken and given back.
        if let Some(result) = self.field_message(message, wparam, lparam) {
            return (Some(result), Then::Nothing);
        }
        match message {
            spoken::MESSAGE => {
                self.alert_asked();
                done
            }
            WM_MOUSEMOVE if self.grab.is_some() => {
                self.grab_moved();
                done
            }
            WM_CAPTURECHANGED if self.grab.is_some() => {
                // Taken away mid-drag (the screen locked): back where it was.
                self.grab_end(false);
                done
            }
            WM_LBUTTONUP if self.grab.as_ref().is_some_and(|grab| grab.moving) => {
                self.grab_end(true);
                done
            }
            // Closed meanwhile (Esc, a shortcut): what was held is let go of.
            WM_MOUSEMOVE if self.slide.is_some() && self.island.state != State::Open => {
                self.slide = None;
                self.island.music.scrub = None;
                unsafe {
                    let _ = ReleaseCapture();
                }
                done
            }
            WM_MOUSEMOVE if self.slide.is_some() => {
                self.slide_to(point(lparam).0, false);
                done
            }
            WM_CAPTURECHANGED if self.island.voice.picking() => {
                self.island.voice.release_words();
                self.redraw();
                done
            }
            WM_CAPTURECHANGED if self.slide.is_some() => {
                // Taken away mid-drag (the screen locked): the song stays where it was.
                self.slide_lost();
                done
            }
            // Picking the assistant's words: the end of what is picked follows the pointer.
            WM_MOUSEMOVE if self.island.voice.picking() => {
                let (x, y) = point(lparam);
                if self.island.voice.drag_words(f64::from(x), f64::from(y)) {
                    self.redraw();
                }
                done
            }
            WM_MOUSEMOVE => {
                let (x, y) = point(lparam);
                if self.shelf_drags(x, y) {
                    return (Some(LRESULT(0)), Then::Drag);
                }
                // Asked for on every move: a leave Windows dropped (the window hidden under the pointer) is asked for again.
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: self.island.hwnd,
                    dwHoverTime: 0,
                };
                // (A test's pointer is not this computer's: it leaves when the test says.)
                #[cfg(test)]
                let pretended = PRETEND.get().is_some();
                #[cfg(not(test))]
                let pretended = false;
                if !pretended {
                    unsafe {
                        let _ = TrackMouseEvent(&mut track);
                    }
                }
                if !self.tracking {
                    self.tracking = true;
                    island::frames::event("pointer came");
                }
                // Onto the island itself, not the wider window it moves in: a pointer that came in beside the
                // closing island and then reached it opens it too.
                let over = self.island.contains(x, y);
                if over != std::mem::replace(&mut self.over, over) {
                    unsafe {
                        if over && self.settings.open_on_hover && self.island.state == State::Closed
                        {
                            SetTimer(
                                Some(self.island.hwnd),
                                OPEN_TIMER,
                                self.settings.hover_delay_ms.max(1),
                                None,
                            );
                        } else if !over {
                            let _ = KillTimer(Some(self.island.hwnd), OPEN_TIMER);
                            let _ = KillTimer(Some(self.island.hwnd), TAB_TIMER);
                            self.tab_waiting = false;
                        }
                    }
                }
                unsafe {
                    let _ = KillTimer(Some(self.island.hwnd), LEAVE_TIMER);
                }
                // Where it was on the island last. Windows sends a move as the shape changes round a pointer at rest:
                // beside the island then, only a real move counts.
                if over {
                    self.still_at = Self::cursor();
                } else if self.still_at != Self::cursor() {
                    self.still_at = None;
                }
                if self.island.point(Some(point(lparam))) && !self.island.moving() {
                    let _ = self.island.draw(&self.graphics);
                }
                // Resting as the small tab, the pointer on it opens it in one move, never by way of the closed
                // island, once it stays TAB_REST_MS (GNOME's too): the tab stays a tab meanwhile.
                if self.on_tab(over) {
                    if !std::mem::replace(&mut self.tab_waiting, true) {
                        unsafe {
                            SetTimer(Some(self.island.hwnd), TAB_TIMER, TAB_REST_MS, None);
                        }
                    }
                } else {
                    self.pointer_came();
                }
                self.hover_tab(x, y);
                done
            }
            WM_TIMER if wparam.0 == TAB_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(self.island.hwnd), TAB_TIMER);
                }
                self.tab_waiting = false;
                if self.on_tab(self.pointer_on_island()) {
                    self.island.from_tab = true;
                    unsafe {
                        let _ = KillTimer(Some(self.island.hwnd), OPEN_TIMER);
                    }
                    island::frames::event("opens from the tab");
                    self.pointer_came();
                    self.open_closed();
                    // Not opened (the assistant at work with no AI left to show it): the closed island draws its
                    // clock again.
                    if self.island.state == State::Closed {
                        self.island.from_tab = false;
                    }
                }
                done
            }
            WM_TIMER if wparam.0 == CAPTURE_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(self.island.hwnd), CAPTURE_TIMER);
                }
                self.open_capture();
                done
            }
            WM_TIMER if wparam.0 == OPEN_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(self.island.hwnd), OPEN_TIMER);
                }
                let on = self.pointer_on_island();
                // The closing island may have shrunk away from a still pointer: off it now, so the next move onto
                // it counts as arriving.
                self.over = on;
                island::frames::event(&format!("hover delay over, on the island {on}"));
                if self.settings.open_on_hover
                    && self.island.state == State::Closed
                    && on
                    && !self.lurking
                {
                    self.open_closed();
                }
                done
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                self.over = false;
                self.tab_waiting = false;
                unsafe {
                    let _ = KillTimer(Some(self.island.hwnd), TAB_TIMER);
                }
                if self.slide.is_some() {
                    return done;
                }
                island::frames::event("pointer left");
                unsafe {
                    let _ = KillTimer(Some(self.island.hwnd), OPEN_TIMER);
                }
                if self.island.point(None) && !self.island.moving() {
                    let _ = self.island.draw(&self.graphics);
                }
                unsafe {
                    SetTimer(Some(self.island.hwnd), LEAVE_TIMER, LEAVE_MS, None);
                    let _ = KillTimer(Some(self.island.hwnd), behaviour::HOVER_TAB_TIMER);
                }
                self.hover_tab = None;
                self.pointer_gone();
                done
            }
            WM_LBUTTONDOWN => {
                let (x, y) = point(lparam);
                // On the assistant's words (a message, the answer): picking them starts, held off the island too.
                if self.island.state == State::Voice
                    && self.island.voice.press_words(f64::from(x), f64::from(y))
                {
                    unsafe {
                        SetCapture(self.island.hwnd);
                    }
                    self.redraw();
                }
                self.shelf_press(x, y);
                // A click is a press and its release on the same target, as Windows' own buttons have it.
                self.pressed = self.island.target_at(x, y);
                // Closed, or open by the empty part of its header, it can be dragged to another edge.
                if self.pressed.is_none()
                    && !self.island.voice.picking()
                    && (self.island.state == State::Closed
                        || (self.island.state == State::Open
                            && self.island.over_header(f64::from(x), f64::from(y))))
                {
                    self.grab_start();
                }
                let held = match &self.pressed {
                    Some((_, Action::Seek(_))) => Some(Slide::Seek),
                    Some((_, Action::Music(pages::music::Ask::Level(_)))) => Some(Slide::Level),
                    Some((_, Action::Music(pages::music::Ask::AppLevel(key, _)))) => {
                        Some(Slide::App(key.clone()))
                    }
                    Some((_, Action::Mixer(pages::mixer::Ask::Level(who, _)))) => {
                        Some(Slide::Mixer(who.clone()))
                    }
                    _ => None,
                };
                if self.island.state == State::Open
                    && let Some(held) = held
                {
                    // Held: it follows the pointer from here, off the slider and off the island too.
                    self.slide = Some(held);
                    self.slide_on = audio::output_id();
                    unsafe {
                        SetCapture(self.island.hwnd);
                    }
                    self.slide_to(x, false);
                }
                done
            }
            WM_LBUTTONUP if self.slide.is_some() => {
                self.slide_to(point(lparam).0, true);
                self.slide = None;
                self.pressed = None;
                unsafe {
                    let _ = ReleaseCapture();
                    // Let go off the island: it closes after the usual wait, unless the pointer comes back.
                    if !self.pointer_on_island() {
                        self.tracking = false;
                        self.over = false;
                        SetTimer(Some(self.island.hwnd), LEAVE_TIMER, LEAVE_MS, None);
                    }
                }
                done
            }
            WM_LBUTTONUP => {
                if self.island.voice.picking() {
                    // Taken before the capture goes (its going would end the picking first).
                    let picked = self.island.voice.release_words();
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    if picked {
                        // The press was for the words, not for what is under them.
                        self.pressed = None;
                        self.redraw();
                        return done;
                    }
                }
                self.shelf_release();
                if self.grab.take().is_some() {
                    // Let go where it was pressed: a click.
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
                let (x, y) = point(lparam);
                let pressed = self.pressed.take();
                if self.island.state == State::Closed {
                    self.open_closed();
                    return done;
                }
                // The tabs move aside as a name opens: let go where a tab was pressed, it is that one, not its
                // neighbour come there since.
                if let Some((rect, Action::Tab(kind))) = pressed
                    && rect.contains(f64::from(x), f64::from(y))
                    && self.island.state == State::Open
                    && self.island.over_header(f64::from(x), f64::from(y))
                {
                    self.act(Action::Tab(kind));
                    return done;
                }
                if let (Some((rect, was)), Some((_, action))) =
                    (pressed, self.island.target_at(x, y))
                    && rect.contains(f64::from(x), f64::from(y))
                    && std::mem::discriminant(&was) == std::mem::discriminant(&action)
                    && (matches!(
                        action,
                        Action::Seek(_)
                            | Action::Music(pages::music::Ask::Level(_))
                            | Action::Music(pages::music::Ask::AppLevel(..))
                            | Action::Mixer(pages::mixer::Ask::Level(..))
                    ) || was == action)
                {
                    self.act(action);
                }
                done
            }
            // A slider held: the wheel turns no tab and no other slider under it.
            WM_MOUSEWHEEL if self.slide.is_some() => done,
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                // The wheel's point is on the screen.
                let mut at = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                at = self.island.screen_to_inner(at);
                if self.alert_wheel(delta) {
                    return done;
                }
                let page = self.island.page();
                // On the volume slider ("Volume and output"): 5% a notch, as GNOME's slider's step.
                if self.island.shows(pages::Kind::Music)
                    && self
                        .island
                        .music
                        .over_volume(f64::from(at.x), f64::from(at.y))
                {
                    let level = self.island.music.volume.map_or(0.0, |v| v.level);
                    audio::set_level(level + if delta > 0 { 0.05 } else { -0.05 });
                    self.audio_read();
                    let _ = self.island.draw(&self.graphics);
                    return done;
                }
                if self.mixer_wheel(delta, f64::from(at.x), f64::from(at.y)) {
                    return done;
                }
                // On an app's slider in the mixer: 5% a notch too.
                if self.island.shows(pages::Kind::Music)
                    && let Some(key) = self.island.music.app_over(f64::from(at.x), f64::from(at.y))
                {
                    let level = self
                        .island
                        .music
                        .apps
                        .iter()
                        .find(|a| a.key == key)
                        .map_or(0.0, |a| if a.muted { 0.0 } else { a.level });
                    audio::set_app_level(
                        &key,
                        (level + if delta > 0 { 0.05 } else { -0.05 }).clamp(0.0, 1.0),
                    );
                    self.audio_read();
                    let _ = self.island.draw(&self.graphics);
                    return done;
                }
                if self.island.wheel(delta, at.x, at.y) {
                    // The tabs turned (they move on their own), or a page's list scrolled.
                    if self.island.page() != page {
                        // Another page: wider or narrower (the lyrics), and the Usage page's numbers.
                        self.island
                            .go(&self.graphics, self.island.state, &self.settings);
                        self.usage_opened();
                    } else if !self.island.moving() {
                        let _ = self.island.draw(&self.graphics);
                    }
                    self.follow_ticks();
                } else {
                    self.shelf_wheel(delta, at.x, at.y);
                }
                done
            }
            windows::Win32::UI::WindowsAndMessaging::WM_MOUSEHWHEEL => {
                // Tilted or swiped sideways: the Shelf's cards move the same way.
                let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                let mut at = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                at = self.island.screen_to_inner(at);
                self.shelf_wheel(-delta, at.x, at.y);
                done
            }
            windows::Win32::UI::WindowsAndMessaging::WM_CLIPBOARDUPDATE => {
                self.shelf_clipboard();
                done
            }
            media::MEDIA_MESSAGE => {
                self.sync_song();
                self.playing_changed();
                done
            }
            sync::MESSAGE => {
                self.sync_message();
                done
            }
            lyrics::MESSAGE => {
                self.lyrics_message();
                done
            }
            notifications::MESSAGE => {
                self.notifications_message(wparam, lparam);
                done
            }
            reminders::MESSAGE => {
                self.reminders_message(wparam, lparam);
                done
            }
            shelf::MESSAGE => {
                self.shelf_message(wparam, lparam);
                done
            }
            calendar::MESSAGE => {
                self.calendar_message(wparam, lparam);
                done
            }
            apps::MESSAGE => {
                self.apps_message(wparam, lparam);
                done
            }
            devices::MESSAGE => {
                self.devices_message(wparam, lparam);
                done
            }
            call::MESSAGE => {
                self.call_message(wparam, lparam);
                done
            }
            phonecall::MESSAGE => {
                self.phonecall_message();
                done
            }
            usage::MESSAGE => {
                self.usage_message(wparam, lparam);
                done
            }
            agents::MESSAGE => {
                self.agents_message();
                done
            }
            osd::MESSAGE => {
                self.osd_message();
                done
            }
            connectivity::MESSAGE => {
                self.online_message();
                done
            }
            wave::MESSAGE => {
                self.wave_message();
                done
            }
            WM_TIMER if wparam.0 == capslock::TIMER => {
                self.caps_lock_timer();
                done
            }
            assistant::MESSAGE => {
                self.assistant_message(wparam.0);
                done
            }
            assistant::models::MESSAGE => {
                self.models_message();
                done
            }
            WM_TIMER if assistant::TIMERS.contains(&wparam.0) => {
                self.assistant_timer(wparam.0);
                done
            }
            WM_HOTKEY
                if (shortcuts::HOTKEY_BASE..shortcuts::HOTKEY_BASE + shortcuts::PAGES.len())
                    .contains(&wparam.0) =>
            {
                self.page_shortcut(wparam.0);
                done
            }
            WM_HOTKEY if wparam.0 == shortcuts::ESCAPE_HOTKEY => {
                self.escape_pressed();
                done
            }
            WM_HOTKEY if wparam.0 == assistant::HOTKEY => {
                self.assistant_hotkey();
                done
            }
            WM_KEYDOWN | WM_CHAR => {
                if (message == WM_KEYDOWN
                    && self.island_key(wparam.0 as u16, lparam.0 & 1 << 30 != 0))
                    || self.assistant_key(message, wparam)
                {
                    done
                } else {
                    (None, Then::Nothing)
                }
            }
            WM_ACTIVATE => {
                // WA_INACTIVE: another window took the keys.
                if wparam.0 & 0xFFFF == 0 {
                    self.assistant_inactive();
                    self.keys_inactive();
                }
                (None, Then::Nothing)
            }
            WM_TIMER if wparam.0 == tasks_hub::MARKS_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(self.island.hwnd), tasks_hub::MARKS_TIMER);
                }
                self.tasks_tell();
                done
            }
            WM_TIMER if wparam.0 == tasks_hub::TIME_TIMER => {
                self.time_minute();
                done
            }
            WM_TIMER if notifications::TIMERS.contains(&wparam.0) => {
                self.notifications_timer(wparam.0);
                done
            }
            WM_TIMER if reminders::TIMERS.contains(&wparam.0) => {
                self.reminders_timer(wparam.0);
                done
            }
            WM_TIMER if shelf::TIMERS.contains(&wparam.0) => {
                self.shelf_timer(wparam.0);
                done
            }
            WM_TIMER if calendar::TIMERS.contains(&wparam.0) => {
                self.calendar_timer(wparam.0);
                done
            }
            WM_TIMER if wparam.0 == mixer::TIMER => {
                self.mixer_timer();
                done
            }
            WM_TIMER if apps::TIMERS.contains(&wparam.0) => {
                self.apps_timer(wparam.0);
                done
            }
            WM_TIMER if devices::TIMERS.contains(&wparam.0) => {
                self.devices_timer(wparam.0);
                done
            }
            WM_TIMER if agents::TIMERS.contains(&wparam.0) => {
                self.agents_timer(wparam.0);
                done
            }
            WM_TIMER if wparam.0 == SONG_TIMER => {
                // Waited long enough: the song's cover if it came meanwhile, else its player's logo.
                unsafe {
                    let _ = KillTimer(Some(self.island.hwnd), SONG_TIMER);
                }
                match self.media.now() {
                    Some(playing) => self.song_cover_came(&playing, true),
                    None => self.song_waiting = None,
                }
                done
            }
            WM_TIMER if wparam.0 == PHASE_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(self.island.hwnd), PHASE_TIMER);
                }
                self.tick_timer();
                done
            }
            WM_TIMER if wparam.0 == ALERT_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(self.island.hwnd), ALERT_TIMER);
                }
                // A reminder's waits while no one is there (`reminders`).
                if let Some(millis) = self.reminder_waits() {
                    unsafe {
                        SetTimer(Some(self.island.hwnd), ALERT_TIMER, millis, None);
                    }
                    return done;
                }
                // Not while the pointer rests on it: it goes once the pointer leaves.
                if self.island.state == State::Alert && self.pointer_on_island() {
                    unsafe {
                        SetTimer(Some(self.island.hwnd), ALERT_TIMER, LEAVE_MS * 3, None);
                    }
                    return done;
                }
                self.alert_done();
                done
            }
            WM_TIMER if wparam.0 == UPDATE_TIMER => {
                unsafe {
                    SetTimer(Some(self.island.hwnd), UPDATE_TIMER, UPDATE_EVERY_MS, None);
                }
                if self.settings.check_updates {
                    self.updates.look();
                }
                done
            }
            // Only what Settings says of it changed (a look began or ended): drawn there.
            updates::UPDATE_MESSAGE if wparam.0 == updates::NOTE => {
                self.draw_settings();
                done
            }
            updates::UPDATE_MESSAGE => {
                match self.updates.status() {
                    updates::Status::Out(version)
                        if self.told_update.as_ref() != Some(&version) =>
                    {
                        // On the island, as GNOME's (alerts.js's `update`); hidden behind a full-screen app, from
                        // the icon in the notification area instead.
                        if self.island.hidden && !self.settings.alerts_over_fullscreen {
                            tray::note(
                                self.tray.menu_owner(),
                                &format!("Ondaero {version} is out"),
                                "Update from Ondaero's icon in the notification area, or in Settings.",
                            );
                        } else {
                            self.post(Alert {
                                key: "update",
                                motion: Some(crate::motion::IconMotion::Bounce),
                                lead: Lead::Icon("isle-update-symbolic"),
                                title: format!("Ondaero {version} is out"),
                                subtitle: "Update in a click; your things stay".into(),
                                tone: Some(crate::look::GREEN),
                                action: Some(("Update", Action::Update)),
                                millis: 8000,
                                ..Default::default()
                            });
                        }
                        self.told_update = Some(version);
                    }
                    updates::Status::Failed(version) => {
                        // Why, as Settings says it; Update is offered again there and from the icon.
                        let why = match self.updates.note().updating {
                            crate::updating::Updating::Failed(_, why) => why.words(),
                            _ => "Try again from Ondaero\u{2019}s icon in a moment",
                        };
                        tray::note(
                            self.tray.menu_owner(),
                            &format!("Ondaero {version} didn\u{2019}t install"),
                            &format!("{}.", ru::tr(why)),
                        );
                    }
                    _ => {}
                }
                self.draw_settings();
                done
            }
            WM_TIMER if wparam.0 == TICK_TIMER => {
                if !self.island.moving() {
                    let _ = self.island.tick(&self.graphics);
                }
                self.tick_copies();
                self.follow_ticks();
                done
            }
            WM_RBUTTONUP => (Some(LRESULT(0)), Then::Menu(None)),
            WM_TIMER if wparam.0 == FRAME_TIMER => {
                // A menu, a question or a drag runs its own loop: the island's frames from here meanwhile.
                if self.island.moving() || self.island.animating() || self.copies_moving() {
                    self.frame_all();
                } else {
                    unsafe {
                        let _ = KillTimer(Some(self.island.hwnd), FRAME_TIMER);
                    }
                }
                done
            }
            WM_TIMER if wparam.0 == GRAPHICS_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(self.island.hwnd), GRAPHICS_TIMER);
                }
                self.recover_graphics();
                done
            }
            WM_TIMER if wparam.0 == SAVE_TIMER => {
                self.flush();
                done
            }
            WM_TIMER if wparam.0 == TRIM_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(self.island.hwnd), TRIM_TIMER);
                }
                if !self.island.moving() && !self.island.animating() {
                    if self.island.state == State::Closed && self.settings_window.is_none() {
                        self.island.trim_idle();
                    }
                    self.graphics.trim();
                    if self.island.state == State::Closed && self.settings_window.is_none() {
                        unsafe {
                            let _ = windows::Win32::System::Memory::SetProcessWorkingSetSizeEx(
                                windows::Win32::System::Threading::GetCurrentProcess(),
                                usize::MAX,
                                usize::MAX,
                                windows::Win32::System::Memory::SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
                            );
                        }
                    }
                }
                done
            }
            WM_COPYDATA => {
                if let Some(task) = handed_task(lparam) {
                    self.open_linked(&task);
                }
                (Some(LRESULT(1)), Then::Nothing)
            }
            LINK_MESSAGE => {
                let link = PRESSED_LINK.lock().ok().and_then(|mut link| link.take());
                if let Some(link) = link {
                    let here = crate::task_link::task_of(&link)
                        .filter(|task| self.planner_mut().task_by_hub(task).is_some());
                    match here {
                        Some(task) => self.open_task_window(Some(&task)),
                        None => remote::browse(&link),
                    }
                }
                done
            }
            AGAIN_MESSAGE => {
                self.started_by_hand();
                done
            }
            REDRAW_MESSAGE => {
                self.island.forget_device(&self.graphics);
                self.replace();
                self.draw_settings();
                done
            }
            EFFECTS_MESSAGE => {
                self.island
                    .set_backdrop(&self.graphics, island::backdrop_on());
                done
            }
            WM_TIMECHANGE => {
                // The clock set, or the time zone changed: the time shown, the timer's end, the calendar's alerts and
                // what reminders are due, again.
                self.tick_clock();
                self.tick_timer();
                self.calendar_plan();
                self.reminders_tick();
                done
            }
            WM_TIMER if wparam.0 == CLOCK_TIMER => {
                self.tick_clock();
                done
            }
            WM_TIMER if wparam.0 == LEAVE_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(self.island.hwnd), LEAVE_TIMER);
                }
                self.assistant_yields();
                // Only the open island closes as the pointer leaves (an alert keeps its own time); not while a field
                // has the keyboard (typing goes on with the pointer away), nor while the lyrics are pinned.
                if !self.pointer_on_island()
                    && self.island.state == State::Open
                    && !self.typing.held()
                    && !self.keys_open
                    && self.slide.is_none()
                    && !self.island.held()
                    && !self.shelf_holds_open()
                {
                    // Left only as the island got smaller round a pointer at rest: looked at again until it moves.
                    if self.still_at.is_some() && self.still_at == Self::cursor() {
                        unsafe {
                            SetTimer(Some(self.island.hwnd), LEAVE_TIMER, LEAVE_MS, None);
                        }
                        return done;
                    }
                    self.still_at = None;
                    island::frames::event("closes");
                    self.island
                        .go(&self.graphics, State::Closed, &self.settings);
                    self.follow_ticks();
                    self.agents_resume();
                }
                done
            }
            TRAY_MESSAGE => {
                // Version 4: the event in the low word of lParam.
                let event = (lparam.0 & 0xFFFF) as u32;
                match event {
                    windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONUP => {
                        if self.island.state == State::Open {
                            self.island
                                .go(&self.graphics, State::Closed, &self.settings);
                            self.follow_ticks();
                            self.agents_resume();
                        } else {
                            self.open();
                        }
                        done
                    }
                    // Version 4: the menu's anchor (the pointer, or the icon for the keyboard's Shift+F10) in
                    // wParam, on the screen.
                    tray::MESSAGE_CLICKED => {
                        match self.tray_does.take() {
                            Some(action) => self.act(action),
                            None => self.open_tasks(),
                        }
                        done
                    }
                    windows::Win32::UI::WindowsAndMessaging::WM_CONTEXTMENU => {
                        let at = POINT {
                            x: (wparam.0 & 0xFFFF) as i16 as i32,
                            y: ((wparam.0 >> 16) & 0xFFFF) as i16 as i32,
                        };
                        (Some(LRESULT(0)), Then::Menu(Some(at)))
                    }
                    _ => done,
                }
            }
            WM_TIMER if wparam.0 == behaviour::HOVER_TAB_TIMER => {
                self.hover_tab_timer();
                done
            }
            // Only while waiting over a full-screen app (`listen_for_push`); Windows' own handling follows.
            WM_INPUT => {
                self.raw_motion(HRAWINPUT(lparam.0 as *mut _));
                (None, Then::Nothing)
            }
            WM_TIMER if wparam.0 == behaviour::UNREVEAL_TIMER => {
                self.unreveal_timer();
                done
            }
            WM_TIMER if wparam.0 == behaviour::TUCK_TIMER => {
                self.tuck_timer();
                done
            }
            // The window in front moved or changed size: it may have left full screen (or gone into it) without
            // another coming to the front.
            fullscreen::MOVED_MESSAGE => {
                self.follow_fullscreen();
                self.follow_top();
                done
            }
            WM_TIMER if wparam.0 == FULLSCREEN_TIMER => {
                unsafe {
                    let _ = KillTimer(Some(self.island.hwnd), FULLSCREEN_TIMER);
                }
                self.follow_fullscreen();
                self.follow_top();
                done
            }
            fullscreen::APPBAR_MESSAGE | fullscreen::FOREGROUND_MESSAGE => {
                // To the display in use first, so whether something is full screen is asked of that display.
                self.follow_monitor();
                self.follow_fullscreen();
                self.follow_top();
                unsafe {
                    SetTimer(
                        Some(self.island.hwnd),
                        FULLSCREEN_TIMER,
                        FULLSCREEN_AGAIN_MS,
                        None,
                    );
                }
                if message == fullscreen::FOREGROUND_MESSAGE {
                    self.apps_foreground();
                }
                done
            }
            // Power (the charger, the battery, sleep), the screen locked, the session ending: Windows' own answer
            // given too.
            WM_POWERBROADCAST | WM_WTSSESSION_CHANGE | WM_ENDSESSION => {
                // Unlocked: a reminder that came due meanwhile shows now (WTS_SESSION_UNLOCK).
                if message == WM_WTSSESSION_CHANGE && wparam.0 == 8 {
                    self.reminders_tick();
                    self.device_tasks(false);
                }
                // Locked (WTS_SESSION_LOCK) or unlocked: Caps Lock looked at only at the desktop.
                if message == WM_WTSSESSION_CHANGE && (1..=4).contains(&wparam.0) {
                    let backdrop = island::backdrop_on();
                    let copies = self.copies.iter_mut().map(|copy| &mut copy.island);
                    for island in std::iter::once(&mut self.island).chain(copies) {
                        island.set_backdrop(&self.graphics, backdrop);
                    }
                }
                if message == WM_WTSSESSION_CHANGE && matches!(wparam.0, 7 | 8) {
                    self.session_locked = wparam.0 == 7;
                    self.follow_caps_lock();
                }
                self.devices_system(message, wparam, lparam);
                self.apps_system(message, wparam);
                // The screen locked, or sleep: phone sharing ends.
                if message != WM_ENDSESSION {
                    self.phone_power(message, wparam);
                }
                // Back from sleep: the minute's tick and the timer's end set again (the time moved on unseen), the
                // displays as they are now, and the graphics device if it went meanwhile.
                if message == WM_POWERBROADCAST
                    && (wparam.0 as u32 == PBT_APMRESUMEAUTOMATIC
                        || wparam.0 as u32 == PBT_APMRESUMESUSPEND)
                {
                    self.tick_clock();
                    self.tick_timer();
                    self.replace();
                }
                // Woken by the person, not by a job of its own.
                if message == WM_POWERBROADCAST && wparam.0 as u32 == PBT_APMRESUMESUSPEND {
                    self.routine_signal(crate::my_routine::Signal::Resume);
                }
                // Signing out or shutting down: Windows ends Isle once this returns, so what is unsaved is
                // written now.
                if message == WM_ENDSESSION && wparam.0 != 0 {
                    self.finish();
                    self.routine_ends(lparam.0 as u32);
                    // Asked to close for an update or an uninstall (Restart Manager, ENDSESSION_CLOSEAPP): Isle
                    // ends itself, its icon and the rest let go.
                    if lparam.0 as u32 & 0x1 != 0 {
                        unsafe { PostQuitMessage(0) };
                    }
                }
                (None, Then::Nothing)
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                self.replace();
                self.tray.refresh();
                // A game changing the display's mode, or a display gone: full screen and the top asked again.
                self.follow_fullscreen();
                self.follow_top();
                done
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
                // An installer may have changed the PATH: the AIs are looked for again before they are next used.
                crate::ai::lookup::stale();
                // The taskbar turned light or dark, the main display's scale, the clock's format, transparency or
                // animation effects, the accent colour, a contrast theme, or the work area.
                self.tray.refresh();
                theme::menus_again();
                let restyle = theme::follow_looks();
                if theme::text_size_changed() {
                    self.replace();
                }
                self.tick_clock();
                // The island and its copies on other displays alike.
                let (backdrop, animations) = (island::backdrop_on(), island::animations_on());
                let copies = self.copies.iter_mut().map(|copy| &mut copy.island);
                for island in std::iter::once(&mut self.island).chain(copies) {
                    if restyle {
                        island.restyle(&self.graphics);
                    }
                    island.set_backdrop(&self.graphics, backdrop);
                    island.animations = animations;
                }
                // The work area: a toolbar at the top came, went or changed size.
                self.hang();
                self.follow_top();
                (None, Then::Nothing)
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                done
            }
            m if m == self.taskbar_created && m != 0 => {
                // Explorer started again: the icon back in its new taskbar (drawn for it), and the app bar
                // registered again.
                self.tray.refresh();
                self.tray.add();
                self.fullscreen.again();
                self.space.again();
                done
            }
            _ => (None, Then::Nothing),
        }
    }

    /// Opens the island on the page it lands on (`crate::home::landing`): a call's, the Notifications page with some
    /// unseen, else Home; with Home turned off, the page last shown.
    fn open(&mut self) {
        use crate::home::Landing;
        // With the island off, Tasks is what Ondaero opens.
        if !self.settings.island_on {
            self.open_tasks();
            return;
        }
        let pages = self.island.available();
        let unseen = self.island.notifications.list.borrow().unseen()
            && pages.contains(&pages::Kind::Notifications);
        let page = match crate::home::landing(
            pages.contains(&pages::Kind::Home),
            pages.contains(&pages::Kind::Call),
            unseen,
        ) {
            Landing::Call => Some(pages::Kind::Call),
            Landing::Notifications => Some(pages::Kind::Notifications),
            Landing::Home => Some(pages::Kind::Home),
            Landing::Kept => None,
        };
        if let Some(page) = page {
            self.island.show_page(page);
        }
        self.open_here();
    }

    /// Opens the island on the page it has, its times kept moving while they show.
    fn open_here(&mut self) {
        island::frames::event("opens");
        self.assistant_covered();
        self.island.alerts.clear();
        unsafe {
            let _ = KillTimer(Some(self.island.hwnd), ALERT_TIMER);
        }
        self.island.go(&self.graphics, State::Open, &self.settings);
        self.opened();
        self.usage_opened();
        // The assistant on in Settings with no AI found: looked for again, so one installed since has its ✦ the
        // next time the island opens (`assistant_presence`).
        if self.settings.voice_assistant && !self.assistant_usable() {
            crate::ai::lookup::stale();
            let _ = crate::ai::found_here();
        }
        self.follow_ticks();
        self.notifications_opened();
    }

    /// Opens the island on `kind`'s page.
    fn open_on(&mut self, kind: pages::Kind) {
        self.island.show_page(kind);
        self.open_here();
    }

    /// What shows counts the seconds (a song's times, the timer's): drawn again when they change; else no timer.
    fn follow_ticks(&mut self) {
        self.follow_keys();
        self.follow_system();
        self.follow_wave();
        self.shelf_follow();
        self.assistant_return();
        unsafe {
            match self.island.ticking() {
                Some(next) => {
                    SetTimer(
                        Some(self.island.hwnd),
                        TICK_TIMER,
                        (next.as_millis() as u32).max(10),
                        None,
                    );
                }
                None => {
                    let _ = KillTimer(Some(self.island.hwnd), TICK_TIMER);
                }
            }
        }
    }

    /// What a click on the island asked for.
    fn act(&mut self, action: Action) {
        match action {
            Action::Tab(kind) => {
                self.island.show_page(kind);
                // Wider or narrower (the lyrics, Home), and the Usage page's numbers fresh.
                self.island
                    .go(&self.graphics, self.island.state, &self.settings);
                self.usage_opened();
                self.follow_ticks();
                // Narrower (from Home's wide row to a page), the island may leave the pointer outside it: it stays
                // open until the pointer moves.
                self.still_at = Self::cursor();
            }
            Action::Music(ask) => self.music_ask(ask),
            Action::Settings => self.open_settings(),
            Action::PeopleText(at) => {
                self.alert_done();
                self.take_text(at);
            }
            Action::PeopleFiles => {
                self.alert_done();
                self.open_people_files();
            }
            Action::Invites => {
                self.alert_done();
                self.open_invites();
            }
            Action::MyTime(what) => self.time_ask(what),
            Action::Approvals => {
                self.alert_done();
                self.open_approvals();
            }
            Action::Capture => {
                self.escape_pressed();
                if unsafe { SetTimer(Some(self.island.hwnd), CAPTURE_TIMER, 450, None) } == 0 {
                    self.open_capture();
                }
            }
            Action::Update => {
                self.update();
                if self.island.state == State::Alert {
                    self.alert_done();
                }
            }
            Action::OpenAlert => {
                // A notification's opens its app, as GNOME's banner did.
                if self.notifications_alert_clicked() {
                    return;
                }
                // The assistant's answer, come while it was closed: the assistant, on its conversation.
                let assistant = self.island.alerts.shown.as_ref().map(|a| a.key)
                    == Some(assistant::ASSISTANT_ALERT);
                if assistant {
                    self.assistant_open();
                    return;
                }
                // About a task: that task, as its button does.
                let task = self.island.alerts.shown.as_ref().and_then(|a| {
                    let action = a.action.as_ref().map(|(_, action)| action);
                    action.filter(|what| matches!(what, Action::DeviceTask(..)))
                });
                if let Some(task) = task.cloned() {
                    self.act(task);
                    return;
                }
                let page = self.island.alerts.shown.as_ref().and_then(|a| a.page);
                match page {
                    Some(kind) => self.open_on(kind),
                    None => self.open(),
                }
            }
            Action::Media(command) => match self.sync.shown.clone() {
                Some(device) => self.remote_media(&device, &command),
                None => self.media.ask(command),
            },
            Action::Seek(fraction) => {
                if let Some(length) = self.media.now().map(|p| p.length_ms) {
                    self.media.ask(media::Command::Seek(fraction * length));
                }
            }
            Action::Notifications(ask) => self.notifications_ask(ask),
            Action::Reminders(ask) => self.reminders_ask(ask),
            Action::TaskDone(hub, id, done) => self.reminder_done(&hub, id, done),
            Action::TaskLater(hub, id) => self.reminder_later(hub, id),
            Action::DeviceTask(hub, id) => {
                if hub.is_empty() {
                    self.open_tasks();
                    if let Some(window) = &mut self.tasks_window {
                        window.show_task_id(id);
                    }
                    self.draw_tasks();
                } else {
                    self.open_task_window(Some(&hub));
                }
                if self.island.state == State::Alert {
                    self.alert_done();
                }
            }
            Action::Shelf(ask) => self.shelf_ask(ask),
            Action::Calendar(ask) => self.calendar_ask(ask),
            Action::Apps(ask) => self.apps_ask(ask),
            Action::Devices(ask) => self.devices_ask(ask),
            Action::Mixer(ask) => self.mixer_ask(ask),
            Action::Usage(ask) => self.usage_ask(ask),
            Action::Call(ask) => self.call_ask(ask),
            Action::PhoneReject => self.devices.reject_call(),
            Action::PhoneAnswer => Self::ask_phone("answer", serde_json::json!({})),
            Action::PhoneSilence => Self::ask_phone("silence", serde_json::json!({})),
            Action::PhoneReply(key, who, said) => self.reply_open(key, who, said),
            Action::Reply(ask) => self.reply_ask(ask),
            Action::Decide(index) => self.decide(index),
            Action::Agents(ask) => self.agents_ask(ask),
            Action::Assistant(ask) => self.assistant_ask(ask),
            Action::Timer(ask) => {
                let now = now_ms();
                let changed = match ask {
                    Ask::Toggle => {
                        self.timer.toggle(now);
                        true
                    }
                    Ask::Begin => self.timer.begin(now),
                    Ask::Reset => {
                        self.timer.reset();
                        true
                    }
                    Ask::Step(length, by) => self.timer.step(length, by),
                    Ask::Auto(auto, on) => self.timer.set_auto(auto, on),
                    Ask::More(more) => {
                        self.island.timer.more = more;
                        self.redraw();
                        false
                    }
                    // Typed in (field.rs), not clicked.
                    Ask::Field(_) => false,
                };
                if changed {
                    self.timer_changed();
                }
                // An alert's "Start break" or "Start focus" is done once pressed.
                if self.island.state == State::Alert {
                    self.alert_done();
                }
            }
        }
    }

    /// The alert on show is done: the next one, with its own time, or the island closes.
    fn alert_done(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.island.hwnd), ALERT_TIMER);
        }
        if let Some(millis) = self.island.alert_done(&self.graphics, &self.settings) {
            unsafe {
                SetTimer(Some(self.island.hwnd), ALERT_TIMER, millis, None);
            }
        } else {
            // Done: back into hiding behind a full-screen app, and tucked away after a while off it.
            self.resurface();
            self.pointer_gone();
            self.assistant_return();
        }
    }

    /// What plays changed, here or on another device: the island shows the song playing here, else one another
    /// device plays (Isle Sync), else the one paused here.
    pub(super) fn playing_changed(&mut self) {
        // The players for the switch, and their icons (for the switch and the cover's badge).
        self.island.music.running = self.media.players();
        self.player_logos();
        let here = self.media.now();
        let there = self.remote_playing();
        let (playing, shown) = match (here, there) {
            (Some(here), _) if here.playing => (Some(here), None),
            (here, Some((device, there))) if there.playing || here.is_none() => {
                (Some(there), Some(device))
            }
            (here, _) => (here, None),
        };
        self.sync.shown = shown;
        let held = self.island.held();
        // The island has the new song (its cover) before its alert shows.
        let _ = self
            .island
            .set_playing(&self.graphics, playing.clone(), &self.settings);
        self.tell_song(playing.as_ref());
        self.lyrics_track(held);
        self.follow_ticks();
    }

    /// The timer changed: saved, shown, and its phase's end awaited.
    fn timer_changed(&mut self) {
        if self.timer.save(&self.timer_path).is_err() {
            crate::report::trouble("The timer couldn\u{2019}t be saved");
        }
        let _ = self.island.set_timer(
            &self.graphics,
            self.timer.view(now_ms()),
            self.timer.config().clone(),
            &self.settings,
        );
        unsafe {
            match self.timer.deadline() {
                Some(deadline) => {
                    // Windows' timers wait at most about 24 days; a longer wait is awaited again then.
                    let wait = (deadline - now_ms()).clamp(10, 0x7FFF_FFFF) as u32;
                    SetTimer(Some(self.island.hwnd), PHASE_TIMER, wait, None);
                }
                None => {
                    let _ = KillTimer(Some(self.island.hwnd), PHASE_TIMER);
                }
            }
        }
        self.follow_ticks();
        self.focus_hint();
        self.sync_timer();
    }

    /// What one of the Timer page's fields said (a length's number, typed in): Enter and a press elsewhere keep what
    /// was typed, within the length's limits (as leaving an edit box does on Windows; nothing for a field left empty).
    pub(super) fn timer_field(&mut self, which: u8, said: field::Said) -> bool {
        let page = &self.island.timer;
        let kept = match said {
            field::Said::Escape => None,
            field::Said::Enter | field::Said::Left => page.length_of(which).and_then(|length| {
                Some((length, crate::timer::typed(page.typed(length), length)?))
            }),
        };
        if let Some((length, value)) = kept
            && self.timer.set(length, value)
        {
            self.timer_changed();
        }
        // Its number as the timer has it now (what was typed, within its limits; or as it was).
        self.island.timer.put_back(which);
        false
    }

    /// Ends the running phase if its time is up, and says so.
    fn tick_timer(&mut self) {
        let now = now_ms();
        let transition = self.timer.tick(now);
        self.timer_changed();
        let Some(transition) = transition else {
            return;
        };
        let view = self.timer.view(now);
        let (title, subtitle, button) = crate::timer::finished(transition, &view);
        let focus = transition.finished == ondaero_core::pomodoro::Phase::Focus;
        self.chime();
        self.post(Alert {
            key: "pomodoro",
            motion: Some(crate::motion::IconMotion::Bounce),
            lead: Lead::Icon("isle-timer-symbolic"),
            title,
            subtitle,
            // "good" after focus, "focus" (white) after a break (alerts.js).
            tone: Some(if focus {
                crate::look::GREEN
            } else {
                [1.0, 1.0, 1.0]
            }),
            action: button.map(|word| (word, Action::Timer(Ask::Begin))),
            millis: TIMER_ALERT_MS,
            page: Some(pages::Kind::Timer),
            ..Alert::default()
        });
    }

    /// A new song, when Settings asks for it: its cover, title and artist, for a moment (alerts.js's `track`).
    fn tell_song(&mut self, playing: Option<&crate::media::Playing>) {
        let Some(playing) = playing else {
            return;
        };
        let song = (playing.song.title.clone(), playing.song.artist.clone());
        if song.0.is_empty() || self.told_song.as_ref() == Some(&song) {
            // The same song, its cover perhaps in now: its alert if it waits for it, or faded in over the logo of
            // the one showing without it.
            self.song_cover_came(playing, false);
            self.song_cover_late(playing);
            return;
        }
        let first = self.told_song.is_none();
        self.told_song = Some(song);
        // Another song: what the one before waited for is over.
        self.song_waiting = None;
        // Not for the song already playing as Isle starts, nor one only paused, nor during a focus session; nor
        // over the lyrics pinned open: they show the new song already.
        if first
            || !playing.playing
            || !self.settings.new_song_alert
            || self.island.held()
            || self.quiet()
        {
            return;
        }
        self.song_waiting = Some(std::time::Instant::now());
        self.song_cover_came(playing, false);
    }

    /// The song's alert showing its player's logo for want of a cover: the cover, now in, fades in over it.
    fn song_cover_late(&mut self, playing: &crate::media::Playing) {
        if playing.song.cover.is_none() {
            return;
        }
        let Some(shown) = self.island.alerts.shown.as_mut() else {
            return;
        };
        if let Lead::Song { art, .. } = &mut shown.lead
            && *art == SongArt::Logo
            && shown.title == playing.song.title
        {
            *art = SongArt::Coming(std::time::Instant::now());
            self.island.animate_for(alert::SONG_FADE);
            let _ = self.island.draw(&self.graphics);
        }
    }

    /// The new song's alert, once it has its own cover or has waited long enough for one (`timed_out`,
    /// `media::song_lead`); else it waits a moment more.
    fn song_cover_came(&mut self, playing: &crate::media::Playing, timed_out: bool) {
        let Some(since) = self.song_waiting else {
            return;
        };
        let waited = if timed_out {
            crate::media::COVER_WAIT
        } else {
            since.elapsed()
        };
        let lead = match crate::media::song_lead(playing.song.cover.is_some(), waited) {
            crate::media::SongLead::Wait => {
                unsafe {
                    SetTimer(
                        Some(self.island.hwnd),
                        SONG_TIMER,
                        crate::media::COVER_WAIT.as_millis() as u32,
                        None,
                    );
                }
                return;
            }
            crate::media::SongLead::Cover => Lead::Song {
                app: playing.song.app.clone(),
                art: SongArt::Cover,
            },
            crate::media::SongLead::Logo => Lead::Song {
                app: playing.song.app.clone(),
                art: SongArt::Logo,
            },
        };
        self.song_waiting = None;
        unsafe {
            let _ = KillTimer(Some(self.island.hwnd), SONG_TIMER);
        }
        self.post(Alert {
            key: "track",
            lead,
            title: playing.song.title.clone(),
            subtitle: playing.subtitle(),
            tone: None,
            action: None,
            millis: SONG_ALERT_MS,
            page: Some(pages::Kind::Music),
            ..Alert::default()
        });
    }

    /// Shows `alert` (or lets it wait its turn), and its time.
    fn post(&mut self, alert: Alert) {
        let millis = alert.millis;
        // Without the island, what matters is said by Windows' own notification.
        if !self.settings.island_on {
            if !alert.passing() && alert.decision.is_none() {
                self.tray
                    .say(&ru::tr(&alert.title), &ru::tr(&alert.subtitle));
                self.tray_does = alert.action.map(|(_, action)| action);
            }
            return;
        }
        // Hidden by a full-screen app: out for it only if Settings asks (`alerts-over-fullscreen`); else it waits
        // until the app is gone, unless it only passes (controller.js's `_post`).
        if !self.surface() {
            if !alert.passing() {
                self.island.alerts.wait(alert);
            }
            return;
        }
        // The lyrics pinned open with no one at them: an alert must not wait behind them for as long as the pin may
        // last. They close (unpinned) and the alert shows (controller.js's `_post`).
        if self.island.held() && !self.pointer_on_island() && !alert.passing() {
            self.island
                .go(&self.graphics, State::Closed, &self.settings);
        }
        // Nor behind the pinned assistant left open while another window is used: it steps aside, and comes back.
        if self.assistant_left() && !alert.passing() {
            self.assistant_aside();
        }
        if self.island.alert(&self.graphics, alert, &self.settings) {
            unsafe {
                SetTimer(Some(self.island.hwnd), ALERT_TIMER, millis, None);
            }
        }
    }

    /// The island's scale: Windows' for its display, fitted to the display's size (`layout::fit`).
    fn scale(&self) -> f64 {
        self.island.scale()
    }

    /// The time now, and the tick for the next minute (the next second while the clock shows seconds: only then is
    /// the island drawn each second).
    fn tick_clock(&mut self) {
        self.update_recovery();
        let hours = hours(&self.settings);
        self.island.voice.twelve = hours.twelve;
        let _ = self
            .island
            .set_time(&self.graphics, now(hours), hours, &self.settings);
        let time = unsafe { GetLocalTime() };
        let left = crate::clock::next_tick_ms(
            hours.seconds,
            u32::from(time.wSecond),
            u32::from(time.wMilliseconds),
        );
        unsafe {
            SetTimer(Some(self.island.hwnd), CLOCK_TIMER, left, None);
        }
    }

    /// Hidden while an app or a game is full screen on the island's display (unless that is turned off).
    fn follow_fullscreen(&mut self) {
        // Each copy on its own display, as the island on its.
        self.copies_fullscreen();
        self.hang();
        let full = self.settings.hide_in_fullscreen && self.fullscreen.now();
        // Out for alerts over the app: it stays out until they are done (`resurface`).
        if full && self.surfaced && self.settings.island_on {
            return;
        }
        // Brought out by a push (`raw_motion`): it stays until the pointer has left it (`unreveal_timer`).
        self.revealed &= full;
        let off = !self.settings.island_on;
        let hide = off || (full && !self.revealed);
        // Hidden, it waits for a push up against the top of the screen where Settings asks, unless the app has the
        // display to itself.
        let lurk =
            !off && hide && self.settings.reveal_in_fullscreen && !self.fullscreen.exclusive();
        if (hide, lurk) != (self.island.hidden, self.lurking) {
            island::frames::event(&format!(
                "full screen: hidden {hide}, waiting at the edge {lurk}"
            ));
            let lurked = self.lurking;
            if hide {
                self.assistant_covered();
            }
            self.island.hidden = hide;
            self.lurking = lurk;
            self.island.edge = lurk;
            if lurk != lurked {
                self.listen_for_push(lurk);
            }
            // Caps Lock isn't looked at, nor the wave heard, while hidden.
            self.follow_ticks();
            unsafe {
                let _ = ShowWindow(
                    self.island.hwnd,
                    if hide { SW_HIDE } else { SW_SHOWNOACTIVATE },
                );
            }
            if hide && self.island.state == State::Alert {
                // The alert on show waits to show again once the app is gone (unless it only passed).
                unsafe {
                    let _ = KillTimer(Some(self.island.hwnd), ALERT_TIMER);
                }
                self.island.alerts.shelve_unless(alert::Alert::passing);
            }
            if lurk {
                // Closed and up into the screen's edge at once (hidden, nothing on it moves: frames don't run
                // unseen), so a push brings it down from there as auto-hide does.
                let animations = std::mem::replace(&mut self.island.animations, false);
                self.island
                    .go(&self.graphics, State::Closed, &self.settings);
                self.island.animations = animations;
                let _ = self.island.draw(&self.graphics);
            } else if hide && self.island.state != State::Closed {
                // Back closed, at once: it comes back as it rests.
                self.island
                    .go(&self.graphics, State::Closed, &self.settings);
            } else if lurked {
                // Back down from the edge, and left to auto-hide again.
                self.island
                    .go(&self.graphics, self.island.state, &self.settings);
            }
            if lurked && !hide {
                self.sync_tuck();
            }
            if !hide {
                self.assistant_return();
            }
        }
        // An agent's ask goes back to its terminal: the island hid, or the agent's own window came to the front.
        self.agents_follow();
    }

    /// Placed again: another display arrangement, scale, or size or shape.
    fn replace(&mut self) {
        let _ = self.island.place(&self.graphics, &self.settings);
        self.island
            .go(&self.graphics, self.island.state, &self.settings);
        let _ = self.island.draw(&self.graphics);
        self.follow_space();
        self.follow_copies();
        self.hang();
    }

    /// The island, and each copy, hung below the toolbars other apps keep at the top of its display (as a window
    /// maximised there starts below them), or a closed pill in their middle (`Island::hang`).
    fn hang(&mut self) {
        let own = self.space.top(self.island.display);
        self.island.hang(self.fullscreen.now(), own);
        for copy in &mut self.copies {
            copy.island
                .hang(self.fullscreen.over(copy.island.hwnd), None);
        }
    }

    /// A frame for the island while it moves, and for each copy that moves.
    fn frame_all(&mut self) {
        if self.island.moving() || self.island.animating() {
            let _ = self.island.frame(&self.graphics);
        }
        self.frame_copies();
    }

    /// The top of the island's display kept for it while Settings asks, as tall as the closed island at its scale;
    /// let go otherwise.
    fn follow_space(&mut self) {
        let display = self.island.display;
        let keeps = self.settings.reserve_top
            && self.settings.island_on
            && self.settings.island_edge == crate::settings::Edge::Top;
        let want = (keeps && display.right > display.left).then(|| {
            let height = crate::layout::space_height(&self.settings) * self.island.scale();
            (display, height.round() as i32)
        });
        self.space.set(want);
        self.space.shade(self.settings.top_bar_opacity);
    }

    /// The pointer's place on the screen, if Windows says.
    fn cursor() -> Option<(i32, i32)> {
        #[cfg(test)]
        if let Some(at) = PRETEND.get() {
            return Some(at);
        }
        let mut at = POINT::default();
        unsafe { GetCursorPos(&mut at) }.ok().map(|()| (at.x, at.y))
    }

    /// The held slider is let go of where it is.
    fn slide_lost(&mut self) {
        self.slide = None;
        self.pressed = None;
        self.island.music.scrub = None;
        self.redraw();
        // No leave is told of for a pointer that went while it was held: the island closes as it would then.
        if !self.pointer_on_island() {
            self.tracking = false;
            self.over = false;
            unsafe {
                SetTimer(Some(self.island.hwnd), LEAVE_TIMER, LEAVE_MS, None);
            }
        }
    }

    /// The held slider follows the pointer to `x` (the window's pixels): the volume changes as it goes, the song's
    /// place shows under the pointer and is asked for once, when let go (`released`), as GNOME's sliders do.
    fn slide_to(&mut self, x: i32, released: bool) {
        // Another output meanwhile (headphones plugged in): what was set for the one before is not put on it.
        if self
            .slide
            .as_ref()
            .is_some_and(|slide| *slide != Slide::Seek)
            && self.slide_on != audio::output_id()
        {
            self.slide_lost();
            unsafe {
                let _ = ReleaseCapture();
            }
            return;
        }
        match self.slide.clone() {
            Some(Slide::Mixer(who)) => {
                let level = self.island.mixer.level_at(&who, f64::from(x));
                self.mixer_level(&who, level);
            }
            Some(Slide::App(key)) => {
                let level = self.island.music.app_level_at(&key, f64::from(x));
                if level.is_finite() {
                    audio::set_app_level(&key, level);
                    self.audio_read();
                }
            }
            Some(Slide::Seek) => {
                let fraction = self.island.music.seek_at(f64::from(x));
                self.island.music.scrub = (!released).then_some(fraction);
                if released {
                    // Shown there at once, not back where it was until the player answers.
                    if let Some(playing) = self.island.music.playing.as_mut() {
                        playing.position_ms = fraction * playing.length_ms;
                        playing.at = std::time::Instant::now();
                    }
                    self.act(Action::Seek(fraction));
                }
            }
            Some(Slide::Level) => {
                let level = self.island.music.level_at(f64::from(x));
                audio::set_level(level);
                self.audio_read();
            }
            None => return,
        }
        if !self.island.moving() {
            let _ = self.island.draw(&self.graphics);
        }
    }

    /// Whether the pointer (`over` the island's shape) is on the small tab that hover opens.
    fn on_tab(&self, over: bool) -> bool {
        over && self.island.tucked
            && self.settings.small_tab
            && self.settings.open_on_hover
            && self.island.state == State::Closed
            && !self.lurking
    }

    fn pointer_on_island(&self) -> bool {
        Self::cursor().is_some_and(|(x, y)| {
            let at = self.island.screen_to_inner(POINT { x, y });
            self.island.contains(at.x, at.y)
        })
    }

    fn choose(&mut self, choice: Choice) {
        let before = self.settings.clone();
        match choice {
            Choice::Open => self.open(),
            Choice::Settings => self.open_settings(),
            Choice::Tasks => self.open_tasks(),
            Choice::Update => self.update(),
            Choice::Look(look) => self.settings.look = look,
            Choice::Shape(shape) => self.settings.shape = shape,
            Choice::OpenOnHover => self.settings.open_on_hover = !self.settings.open_on_hover,
            Choice::HideInFullscreen => {
                self.settings.hide_in_fullscreen = !self.settings.hide_in_fullscreen
            }
            Choice::IslandOn => self.settings.island_on = !self.settings.island_on,
            Choice::StartWithWindows => tray::set_starts_with_windows(!tray::starts_with_windows()),
            Choice::SendToPhone => self.send_clipboard_to_phone(),
            Choice::Quit => {
                // Ondaero's window closed as itself (where it was kept), what is unsaved written; then the
                // island's window goes, and with it the loop (`run` lets the rest go).
                self.close_main();
                self.flush();
                unsafe {
                    let _ = DestroyWindow(self.island.hwnd);
                }
                return;
            }
        }
        if self.settings != before {
            let next = std::mem::replace(&mut self.settings, before);
            self.adopt(next);
        }
    }

    /// New settings: saved, shown on the island at once, and in Settings if it is open.
    fn adopt(&mut self, next: Settings) {
        if next == self.settings {
            return;
        }
        // A new language: every line drawn again in it at once (the island, both halves of the window, the tray's
        // menu as it next opens), laid out anew for its words' lengths, without a restart.
        let language = next.language != self.settings.language;
        if language {
            ru::choose(next.language);
            self.island.texts.trim();
            if let Some(window) = &self.settings_window {
                window.forget_texts();
            }
        }
        // What the island takes when it is placed (`Island::place`): its look and shape, and what the closed island
        // shows (the day, the clock, the song's title), the notch's depth, and the top kept for it.
        let placed = |s: &Settings| {
            (
                (
                    s.look,
                    s.shape,
                    s.glass_tint,
                    s.voice_assistant,
                    s.tall_notifications,
                    s.tall_notifications_fit,
                    s.split_pills,
                ),
                (
                    s.show_date,
                    s.island_clock,
                    s.song_title,
                    // The cities beside the clock.
                    (s.world_clocks && s.island_cities).then(|| s.cities.clone()),
                ),
                (s.reserve_top, s.island_monitor, s.island_edge, s.island_on),
                // The pages and Home's cards: the window is as wide as Home can grow with them (`home::window`).
                (s.hidden_pages.clone(), s.home_cards.clone()),
            )
        };
        let reshaped = placed(&next) != placed(&self.settings) || language;
        let bot = (
            &next.bot_shape,
            &next.bot_color,
            &next.bot_glow,
            &next.voice_shortcut,
        ) != (
            &self.settings.bot_shape,
            &self.settings.bot_color,
            &self.settings.bot_glow,
            &self.settings.voice_shortcut,
        );
        let shortcut = (&next.voice_shortcut, next.voice_assistant)
            != (&self.settings.voice_shortcut, self.settings.voice_assistant);
        // The window's theme and the Tasks page: both halves of the window take them at once.
        let tasks =
            (next.window_theme, next.tasks) != (self.settings.window_theme, self.settings.tasks);
        let recolored = next.window_color != self.settings.window_color;
        let zoomed = next.window_zoom != self.settings.window_zoom;
        let before = std::mem::replace(&mut self.settings, next);
        if recolored {
            nav::set_color(self.settings.window_color);
            if theme::follow_looks() {
                let copies = self.copies.iter_mut().map(|copy| &mut copy.island);
                for island in std::iter::once(&mut self.island).chain(copies) {
                    island.restyle(&self.graphics);
                }
            }
        }
        self.island.notifications.muted = self.settings.notifications_muted;
        if tasks || recolored {
            nav::set_dark(window_dark(&self.settings));
            let prefs = tasks_prefs(&self.settings);
            if let Some(window) = &mut self.tasks_window {
                window.set_prefs(prefs);
            }
            if let Some(window) = &mut self.settings_window {
                window.theme();
            }
            self.draw_frame();
        }
        if zoomed {
            frame::set_zoom(self.settings.window_zoom);
            if let Some(hwnd) = self.shell.as_ref().map(|shell| shell.hwnd) {
                frame::make_room(hwnd, least_window());
            }
            self.resize_views();
            self.draw_frame();
        }
        if bot {
            self.island.voice.set_look(&self.settings);
            decision::set_bot_look(&self.settings);
        }
        if shortcut {
            self.assistant_shortcut();
        }
        self.save_soon();
        self.shelf_settings();
        self.notifications_settings();
        if reshaped {
            self.replace();
        } else {
            self.tick_clock();
            self.island
                .go(&self.graphics, self.island.state, &self.settings);
            // The top bar's shade moves nothing: only its window's alpha changes.
            self.space.shade(self.settings.top_bar_opacity);
        }
        self.calendar_settings();
        self.page_shortcuts();
        self.follow_monitor();
        self.follow_top();
        self.follow_fullscreen();
        self.apps_settings();
        self.devices_settings();
        self.usage_settings();
        self.lyrics_settings();
        self.call_adopted();
        self.follow_ticks();
        self.draw_settings();
        if language || tasks || zoomed {
            self.draw_tasks();
        }
        self.agents_adopted(&before);
    }

    /// Downloads, checks and runs the newer version's setup (it closes this Isle and starts the new one).
    fn update(&mut self) {
        if let updates::Status::Out(version) | updates::Status::Failed(version) =
            self.updates.status()
        {
            self.updates.install(version);
        }
    }

    /// Ondaero's window showing Settings: opened where it was last, or brought to the front as it is (maximized
    /// stays so; minimized comes back).
    fn open_settings(&mut self) {
        // Shortcuts another app had may be free by now, and their rows say how it is.
        self.page_shortcuts();
        self.assistant_shortcut();
        self.open_main(Mode::Settings);
    }

    /// Ondaero's window showing `mode`, made if it isn't there.
    fn open_main(&mut self, mode: Mode) {
        self.open_main_at(mode, None);
    }

    fn open_main_at(&mut self, mode: Mode, task: Option<&str>) {
        let made = self.shell.is_none();
        if made && self.make_shell().is_none() {
            return;
        }
        if !self.show_mode_at(mode, task) {
            if made {
                self.close_main();
            }
            return;
        }
        let Some(hwnd) = self.shell.as_ref().map(|shell| shell.hwnd) else {
            return;
        };
        unsafe {
            if made {
                settings_window::show(hwnd, &self.main_window_path());
            } else if windows::Win32::UI::WindowsAndMessaging::IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, windows::Win32::UI::WindowsAndMessaging::SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        // WM_SIZE can arrive during ShowWindow while with_app is already borrowed.
        self.resize_views();
        self.draw_current_view();
        unsafe {
            let _ = PostMessageW(Some(hwnd), REDRAW_MESSAGE, WPARAM(0), LPARAM(0));
        }
    }

    /// The frame's buttons as the window's size, scale and theme have them now.
    fn draw_frame(&mut self) {
        if let Some(shell) = &mut self.shell {
            let _ = shell.frame.update(&self.graphics);
        }
    }

    /// Whether nothing of the page is at (`x`, `y`) of the window's top: the window is moved by it.
    fn frame_at(&self, x: f64, y: f64) -> bool {
        let Some(shell) = &self.shell else {
            return false;
        };
        match (shell.mode, &self.tasks_window) {
            (Mode::Tasks, Some(window)) => window.free_at(x, y),
            (Mode::Settings, _) if self.settings_window.is_some() => self
                .settings_window
                .as_ref()
                .is_some_and(|window| window.free_at(x, y)),
            (Mode::Welcome, _) if self.welcome_window.is_some() => self
                .welcome_window
                .as_ref()
                .is_some_and(|window| window.free_at(x, y)),
            _ => y < frame::BUTTON.1 * frame::scale(shell.hwnd),
        }
    }

    fn draw_current_view(&mut self) {
        self.draw_frame();
        match self.shell.as_ref().map(|s| s.mode) {
            Some(Mode::Tasks) => self.draw_tasks(),
            Some(Mode::Settings) => self.draw_settings(),
            Some(Mode::Welcome) => self.draw_welcome(),
            None => {}
        }
    }

    /// The window itself, hidden, with the composition root both halves draw under.
    fn make_shell(&mut self) -> Option<HWND> {
        use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
        use windows::core::Interface;
        let hwnd = unsafe { main_window_handle() }.ok()?;
        let made = (|| -> windows::core::Result<Shell> {
            let interop: ICompositorDesktopInterop = self.graphics.compositor.cast()?;
            let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false)? };
            let whole = self.graphics.compositor.CreateContainerVisual()?;
            target.SetRoot(&whole)?;
            let root = self.graphics.compositor.CreateContainerVisual()?;
            whole.Children()?.InsertAtTop(&root)?;
            let frame = frame::Frame::new(hwnd, &self.graphics, &whole)?;
            Ok(Shell {
                hwnd,
                _target: target,
                root,
                frame,
                mode: Mode::Tasks,
            })
        })();
        match made {
            Ok(shell) => {
                // Files dropped on it go onto a task. It works without, if Windows refuses.
                let target: windows::Win32::System::Ole::IDropTarget =
                    tasks_window::drag_view::Target::new(hwnd).into();
                unsafe {
                    let _ = windows::Win32::System::Ole::RegisterDragDrop(hwnd, &target);
                }
                self.shell = Some(shell);
                Some(hwnd)
            }
            Err(_) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                None
            }
        }
    }

    /// The window shows `mode`, made the first time it is asked for; whether it could be.
    fn show_mode(&mut self, mode: Mode) -> bool {
        self.show_mode_at(mode, None)
    }

    fn show_mode_at(&mut self, mode: Mode, task: Option<&str>) -> bool {
        let Some((hwnd, root)) = self.shell.as_ref().map(|s| (s.hwnd, s.root.clone())) else {
            return false;
        };
        match mode {
            Mode::Settings if self.settings_window.is_none() => {
                // Its Assistant page shows the AIs as they are now.
                crate::ai::lookup::stale();
                match SettingsWindow::new(hwnd, &self.graphics, &root) {
                    Ok(window) => self.settings_window = Some(window),
                    Err(_) => return false,
                }
            }
            Mode::Welcome if self.welcome_window.is_none() => {
                match WelcomeWindow::new(hwnd, &self.graphics, &root) {
                    Ok(window) => self.welcome_window = Some(window),
                    Err(_) => return false,
                }
            }
            Mode::Tasks if self.tasks_window.is_none() => {
                let mut board = self
                    .planner
                    .take()
                    .unwrap_or_else(crate::planner::Board::empty);
                board.prefs = tasks_prefs(&self.settings);
                board.day_of_ms = tasks_window::day_of_ms;
                let spare = board.clone();
                match TasksWindow::new(hwnd, &self.graphics, board, &root) {
                    Ok(mut window) => {
                        window.arm_holder_timer();
                        // A link pressed before the sign-in, which Welcome had in its window since.
                        if window.board().online {
                            window.show_wanted();
                        }
                        self.tasks_window = Some(window);
                    }
                    Err(_) => {
                        self.planner = Some(spare);
                        return false;
                    }
                }
            }
            _ => {}
        }
        if let Some(shell) = &mut self.shell {
            shell.mode = mode;
        }
        // One navigation for both halves: the one shown collapsed as the other was.
        let panels = self.settings.window_panels;
        match mode {
            Mode::Settings => {
                if let Some(window) = &mut self.settings_window {
                    window.set_collapsed(panels.folded);
                }
            }
            Mode::Tasks => {
                if let Some(window) = &mut self.tasks_window {
                    window.set_panels(panels);
                    window.groupings.clone_from(&self.settings.window_groups);
                    window.saved.clone_from(&self.settings.window_views);
                    window.set_period(self.settings.window_days);
                }
            }
            Mode::Welcome => {}
        }
        if let Some(window) = &self.settings_window {
            window.set_shown(mode == Mode::Settings);
        }
        if let Some(window) = &self.tasks_window {
            window.set_shown(mode == Mode::Tasks);
        }
        if let Some(window) = &self.welcome_window {
            window.set_shown(mode == Mode::Welcome);
        }
        self.resize_views();
        match mode {
            Mode::Settings => self.draw_settings(),
            Mode::Tasks => {
                if let (Some(hub), Some(window)) = (task, &mut self.tasks_window) {
                    window.show_hub_task(hub);
                }
                self.tasks_tell();
                self.draw_tasks();
            }
            Mode::Welcome => self.draw_welcome(),
        }
        true
    }

    /// Every view at the window's size (the hidden ones too, so each shows at once when switched to).
    fn resize_views(&mut self) {
        if let Some(window) = &mut self.settings_window {
            let _ = window.resize(&self.graphics);
        }
        if let Some(window) = &mut self.tasks_window {
            let _ = window.resize(&self.graphics);
        }
        if let Some(window) = &mut self.welcome_window {
            let _ = window.resize(&self.graphics);
        }
    }

    /// Welcome drawn as the onboarding now is, if it is open.
    fn draw_welcome(&mut self) {
        if let Some(window) = &mut self.welcome_window {
            let _ = window.draw(&self.graphics);
        }
    }

    /// The window that shows Welcome: whether it shows it now.
    fn welcome_shown(&self) -> bool {
        self.shell
            .as_ref()
            .is_some_and(|shell| shell.mode == Mode::Welcome)
    }

    /// Where Ondaero's window is kept between openings.
    fn main_window_path(&self) -> PathBuf {
        self.settings_path.with_file_name("ondaero-window")
    }

    /// Ondaero's window closed: where it was kept, the tasks given back to the island, then gone.
    fn close_main(&mut self) {
        // Welcome closed: answered for good, as "Only on this device" (C1); a hub can still be connected from
        // Settings → Devices.
        if self.welcome_shown() {
            self.welcome_closed();
        }
        let Some(shell) = self.shell.take() else {
            return;
        };
        settings_window::remember(shell.hwnd, &self.main_window_path());
        if let Some(mut window) = self.tasks_window.take() {
            self.planner = Some(window.take_board());
            // What was still being typed, and deletes past their Undo now.
            self.tasks_tell();
        }
        self.settings_window = None;
        self.welcome_window = None;
        unsafe {
            let _ = DestroyWindow(shell.hwnd);
        }
    }

    /// A message to Ondaero's window: the window's own (its size, closing) here, the rest to the half shown.
    fn main_message(
        &mut self,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> (Option<LRESULT>, Option<Asked>) {
        let Some(mode) = self.shell.as_ref().map(|shell| shell.mode) else {
            return (None, None);
        };
        let done = Some(LRESULT(0));
        if let Some(shell) = &mut self.shell
            && let Some(answer) = shell.frame.message(&self.graphics, message, wparam)
        {
            return (Some(answer), None);
        }
        match message {
            spoken::MESSAGE => {
                let hwnd = self
                    .shell
                    .as_ref()
                    .map_or_else(HWND::default, |shell| shell.hwnd);
                let mut later = None;
                for ask in spoken::asked(hwnd) {
                    match mode {
                        Mode::Tasks => {
                            if let Some(window) = &mut self.tasks_window {
                                window.obey(ask);
                            }
                            self.tasks_tell();
                        }
                        Mode::Settings => {
                            let starts = tray::starts_with_windows();
                            let asked = self
                                .settings_window
                                .as_mut()
                                .map(|window| window.obey(ask, &self.settings, starts));
                            if let Some(asked) = asked {
                                later = self.settings_asked(asked);
                            }
                        }
                        Mode::Welcome => {}
                    }
                }
                self.draw_current_view();
                return (done, later);
            }
            WM_SIZE | REDRAW_MESSAGE => {
                self.resize_views();
                self.draw_current_view();
                return (done, None);
            }
            WM_GETMINMAXINFO => {
                let hwnd = self
                    .shell
                    .as_ref()
                    .map_or_else(HWND::default, |shell| shell.hwnd);
                let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
                info.ptMinTrackSize = frame::least(hwnd, least_window());
                return (done, None);
            }
            WM_CLOSE => {
                // Gone at once (its WM_DESTROY comes while Ondaero is busy here, so it isn't waited for).
                self.close_main();
                return (done, None);
            }
            WM_DESTROY => {
                if let Some(shell) = &self.shell {
                    unsafe {
                        let _ = windows::Win32::System::Ole::RevokeDragDrop(shell.hwnd);
                    }
                }
                if let Some(mut window) = self.tasks_window.take() {
                    self.planner = Some(window.take_board());
                }
                self.settings_window = None;
                self.welcome_window = None;
                self.shell = None;
                return (done, None);
            }
            // A workspace request's wait is over, whichever half shows.
            // A delete's Undo is over, whichever half shows: it goes to the hub.
            WM_TIMER if wparam.0 == tasks_window::COLUMN_TIMER => {
                if self.tasks_window.as_mut().is_some_and(|w| w.column_tick()) {
                    self.draw_tasks();
                }
                return (done, None);
            }
            WM_TIMER if wparam.0 == tasks_window::REST_TIMER => {
                if let Some(window) = self.tasks_window.as_mut()
                    && window.rest()
                {
                    self.draw_tasks();
                }
            }
            WM_TIMER if wparam.0 == tasks_window::UNDO_TIMER => {
                if let Some(window) = &mut self.tasks_window
                    && window.undo_expired()
                {
                    self.tasks_tell();
                    self.draw_tasks();
                }
                return (done, None);
            }
            WM_TIMER if wparam.0 == tasks_window::NOTE_TIMER => {
                if let Some(window) = &mut self.tasks_window {
                    window.keep_note();
                    self.tasks_tell();
                }
                return (done, None);
            }
            WM_TIMER if wparam.0 == tasks_window::CUT_TIMER => {
                // Drawn, it is timed anew: what is due is said, and nothing more is waited for.
                self.draw_tasks();
                return (done, None);
            }
            WM_TIMER if wparam.0 == tasks_window::HOLDER_TIMER => {
                if let Some(window) = &self.tasks_window {
                    window.arm_holder_timer();
                }
                self.draw_tasks();
                return (done, None);
            }
            WM_TIMER if wparam.0 == tasks_window::TEAM_TIMER => {
                if let Some(window) = &mut self.tasks_window
                    && window.team_expired()
                {
                    self.draw_tasks();
                }
                return (done, None);
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
                // Light or dark, the accent, contrast: both halves follow, the hidden one too.
                let _ = self.settings_message(message, wparam, lparam);
                let _ = self.tasks_message(message, wparam, lparam);
                if let Some(window) = &mut self.welcome_window {
                    window.theme();
                }
                self.draw_welcome();
                self.draw_frame();
                return (None, None);
            }
            _ => {}
        }
        // Ctrl with + and − (the digits' side too) and 0: larger, smaller, as it was; as in a browser.
        if message == WM_KEYDOWN
            && field::key_down(windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL)
            && !field::key_down(windows::Win32::UI::Input::KeyboardAndMouse::VK_MENU)
            && let Some(step) = match wparam.0 as u16 {
                0xBB | 0x6B => Some(1),
                0xBD | 0x6D => Some(-1),
                0x30 | 0x60 => Some(0),
                _ => None,
            }
        {
            let mut next = self.settings.clone();
            next.window_zoom = crate::panel::zoom_step(next.window_zoom, step);
            if next != self.settings {
                self.adopt(next);
            }
            return (done, None);
        }
        if let Some((ahead, keyboard)) = travel_asked(message, wparam) {
            match mode {
                Mode::Tasks => {
                    if let Some(window) = &mut self.tasks_window {
                        window.travel(ahead, keyboard);
                    }
                    self.tasks_tell();
                    self.draw_tasks();
                    return (done, None);
                }
                // From Settings, Back is to the tasks, unless the keys are being set as a shortcut.
                Mode::Settings
                    if self
                        .settings_window
                        .as_ref()
                        .is_some_and(|w| w.recording.is_none()) =>
                {
                    return (done, (!ahead).then_some(Asked::Tasks));
                }
                _ => {}
            }
        }
        let answer = match mode {
            Mode::Settings => self.settings_message(message, wparam, lparam),
            Mode::Tasks => (self.tasks_message(message, wparam, lparam), None),
            Mode::Welcome => self.welcome_message(message, wparam, lparam),
        };
        self.keep_panels(mode);
        if message == WM_DPICHANGED {
            // The half shown placed the window at the new scale; the other follows.
            self.resize_views();
            self.draw_frame();
        }
        // Settings asked for from Tasks' menu.
        let asked = self.tasks_window.as_mut().map(|window| {
            (
                std::mem::take(&mut window.wants_settings),
                std::mem::take(&mut window.wants_devices),
                (window.wants_start.take(), window.wants_theme.take()),
            )
        });
        // What its page's menu set, kept as Settings' Tasks page keeps it.
        if let Some((_, _, (start, theme))) = asked
            && (start.is_some() || theme.is_some())
        {
            use crate::planner::{Theme, View};
            use crate::settings::{TasksOpens, WindowTheme};
            let mut next = self.settings.clone();
            match start {
                Some(View::MyDay) => next.tasks.opens = TasksOpens::MyDay,
                Some(View::Next7) => next.tasks.opens = TasksOpens::Next7,
                Some(View::All) => next.tasks.opens = TasksOpens::All,
                _ => {}
            }
            match theme {
                Some(Theme::Auto) => next.window_theme = WindowTheme::System,
                Some(Theme::Light) => next.window_theme = WindowTheme::Light,
                Some(Theme::Dark) => next.window_theme = WindowTheme::Dark,
                None => {}
            }
            self.adopt(next);
            self.draw_tasks();
        }
        if let Some(pick) = self
            .tasks_window
            .as_mut()
            .and_then(|window| window.wants_pick.take())
        {
            return (answer.0, Some(Asked::Pick(pick)));
        }
        if let Some((true, devices, _)) = asked {
            self.show_mode(Mode::Settings);
            if devices && let Some(window) = &mut self.settings_window {
                window.show_section(crate::panel::Section::Devices);
                self.draw_settings();
            }
        }
        answer
    }

    /// The menu folded, or an edge moved: so again the next time, on this computer.
    fn keep_panels(&mut self, mode: Mode) {
        let mut panels = self.settings.window_panels;
        match (mode, &self.tasks_window, &self.settings_window) {
            (Mode::Tasks, Some(window), _) if !window.widening() => panels = window.panels(),
            (Mode::Settings, _, Some(window)) => panels.folded = window.collapsed(),
            _ => {}
        }
        if panels != self.settings.window_panels {
            self.settings.window_panels = panels;
            self.save_soon();
        }
        if let (Mode::Tasks, Some(window)) = (mode, &self.tasks_window)
            && window.groupings != self.settings.window_groups
        {
            self.settings.window_groups.clone_from(&window.groupings);
            self.save_soon();
        }
        if let (Mode::Tasks, Some(window)) = (mode, &self.tasks_window)
            && window.saved != self.settings.window_views
        {
            let saved = window.saved.clone();
            self.views_changed(saved);
        }
        if let (Mode::Tasks, Some(window)) = (mode, &self.tasks_window)
            && window.period() != self.settings.window_days
        {
            self.settings.window_days = window.period();
            self.save_soon();
        }
    }

    /// The settings written a moment from now: many changes close together (a slider dragged) write once.
    pub(super) fn save_soon(&mut self) {
        self.unsaved = true;
        unsafe {
            SetTimer(Some(self.island.hwnd), SAVE_TIMER, SAVE_MS, None);
        }
    }

    /// The settings, if changed, written now (the moment come, or Isle ending).
    fn flush(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.island.hwnd), SAVE_TIMER);
        }
        if std::mem::take(&mut self.unsaved)
            && self.settings_writable
            && self.settings.save(&self.settings_path).is_err()
        {
            // Not written (the file held a moment by a scan or a reader, say): tried again until it is.
            crate::report::trouble("The settings couldn\u{2019}t be saved; trying again");
            self.unsaved = true;
            unsafe {
                SetTimer(Some(self.island.hwnd), SAVE_TIMER, SAVE_RETRY_MS, None);
            }
        }
    }

    /// Isle ending (quit, signing out, its setup): the settings written, and where Settings' window is kept.
    fn finish(&mut self) {
        self.flush();
        if let Some(window) = &mut self.tasks_window {
            window.settle();
            self.tasks_tell();
        }
        if let Some(shell) = &self.shell {
            settings_window::remember(shell.hwnd, &self.main_window_path());
        }
    }

    /// The graphics device lost (a driver updated or reset, the card gone, sleep): made anew, what was kept on the
    /// old one dropped, everything drawn again. If it can't be made yet, tried again in a moment.
    fn recover_graphics(&mut self) {
        if !self.graphics.lost() {
            return;
        }
        if self.graphics.recover().is_err() {
            unsafe {
                SetTimer(
                    Some(self.island.hwnd),
                    GRAPHICS_TIMER,
                    GRAPHICS_RETRY_MS,
                    None,
                );
            }
            return;
        }
        self.island.forget_device(&self.graphics);
        self.replace();
        self.draw_settings();
        if let Some(window) = &self.tasks_window {
            window.forget();
        }
        if let Some(window) = &self.welcome_window {
            window.forget();
        }
        self.draw_tasks();
        self.draw_frame();
    }

    /// Settings drawn as it now is, and Welcome with it: both show what the hub says (`sync::refresh`).
    fn draw_settings(&mut self) {
        self.draw_welcome();
        if self.settings_window.is_none() {
            return;
        }
        self.settings_notes();
        if let Some((hwnd, section)) = self.settings_window.as_ref().map(|w| (w.hwnd, w.section()))
        {
            self.models_shown(hwnd, section == crate::panel::Section::Assistant);
            if section == crate::panel::Section::Devices {
                account::load_keys(false);
            }
        }
        let board = self.tasks_window.as_ref().map(TasksWindow::board);
        if let Some(board) = board.or(self.planner.as_ref()) {
            tasks_window::tell_island(board);
        }
        let starts = tray::starts_with_windows();
        crate::panel::ON_DESKTOP.store(desktop_link::there(), std::sync::atomic::Ordering::Relaxed);
        if let Some(window) = &mut self.settings_window {
            let _ = window.draw(&self.graphics, &self.settings, starts);
        }
    }

    /// A message to Settings' window; what is left to do once the app is free (a menu, a link).
    fn settings_message(
        &mut self,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> (Option<LRESULT>, Option<Asked>) {
        let Some(window) = &mut self.settings_window else {
            return (None, None);
        };
        let done = Some(LRESULT(0));
        match message {
            WM_SIZE => {
                let _ = window.resize(&self.graphics);
                self.draw_settings();
                (done, None)
            }
            WM_MOUSEMOVE => {
                let (x, y) = point(lparam);
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: window.hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut track);
                }
                match window.pointer(x, y, &self.settings) {
                    Some(Asked::Settings(next)) => self.adopt(next),
                    Some(_) => self.draw_settings(),
                    None => {}
                }
                (done, None)
            }
            WM_MOUSELEAVE => {
                if window.leave() {
                    self.draw_settings();
                }
                (done, None)
            }
            WM_LBUTTONDOWN => {
                unsafe {
                    SetCapture(window.hwnd);
                }
                let (x, y) = point(lparam);
                let asked = window.press(x, y, &self.settings);
                if let Some(Asked::Settings(next)) = asked {
                    self.adopt(next);
                } else {
                    // The focus moved to what was pressed (its ring hidden): drawn so.
                    self.draw_settings();
                }
                (done, None)
            }
            WM_LBUTTONUP => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                let (x, y) = point(lparam);
                let asked = window.click(x, y, &self.settings, tray::starts_with_windows());
                (done, self.settings_asked(asked))
            }
            // A letter for the field being typed in (the Devices page's code or address).
            WM_CHAR if window.typing() => {
                if let Some(c) = char::from_u32(wparam.0 as u32) {
                    window.typed(c);
                }
                self.draw_settings();
                (done, None)
            }
            // Alt held, a key comes as a system key: while a shortcut is set, it is one of its keys.
            WM_SYSKEYDOWN if window.recording.is_none() => (None, None),
            // Alt and a letter: no menu here to find it in (no beep).
            WM_SYSCHAR if wparam.0 != usize::from(b' ') => (done, None),
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let shift = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0;
                match window.key(
                    wparam.0 as u16,
                    shift,
                    &self.settings,
                    tray::starts_with_windows(),
                ) {
                    Some(asked) => (done, self.settings_asked(asked)),
                    None => (None, None),
                }
            }
            WM_KILLFOCUS => {
                if window.blur() {
                    self.draw_settings();
                }
                (None, None)
            }
            // Over a link inside the window (HTCLIENT): the hand, as Windows' links show.
            windows::Win32::UI::WindowsAndMessaging::WM_SETCURSOR
                if lparam.0 & 0xFFFF == 1 && window.over_link() =>
            {
                unsafe {
                    use windows::Win32::UI::WindowsAndMessaging::{IDC_HAND, SetCursor};
                    let _ = SetCursor(LoadCursorW(None, IDC_HAND).ok());
                }
                (Some(LRESULT(1)), None)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_GESTURENOTIFY => {
                let (x, y) = touch::down(window.hwnd, lparam);
                touch::pans(window.hwnd, window.finger_pans(x, y, &self.settings));
                (None, None)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_GESTURE => {
                let Some(pan) = self.finger.gesture(window.hwnd, lparam) else {
                    return (None, None);
                };
                if window.scroll_by(f64::from(pan.by.1), &self.settings) {
                    self.draw_settings();
                }
                (done, None)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                if window.wheel(delta, &self.settings) {
                    // What is under the pointer now, lit.
                    let mut at = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut at);
                        let _ = ScreenToClient(window.hwnd, &mut at);
                    }
                    let _ = window.pointer(at.x, at.y, &self.settings);
                    self.draw_settings();
                }
                (done, None)
            }
            WM_DPICHANGED => {
                // Windows' suggested place and size at the new scale. Its WM_SIZE comes while Isle is busy here,
                // so the surface follows from here too.
                let suggested = unsafe { &*(lparam.0 as *const RECT) };
                unsafe {
                    let _ = SetWindowPos(
                        window.hwnd,
                        None,
                        suggested.left,
                        suggested.top,
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                let _ = window.resize(&self.graphics);
                self.draw_settings();
                (done, None)
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
                // Light or dark mode, the accent, high contrast or transparency changed: the title bar and the
                // backdrop as they now are, and the page.
                window.theme();
                self.draw_settings();
                (None, None)
            }
            WM_GETMINMAXINFO => {
                let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
                info.ptMinTrackSize = frame::least(window.hwnd, settings_window::LEAST);
                (done, None)
            }
            WM_CLOSE => {
                // Gone at once (its WM_DESTROY comes while Isle is busy here, so it isn't waited for).
                self.close_main();
                (done, None)
            }
            WM_DESTROY => {
                self.settings_window = None;
                (done, None)
            }
            _ => (None, None),
        }
    }

    /// What a click or a key on Settings asked: done now, or (a menu, a link, a question) left to `settings_later`.
    /// Isle's own shortcuts let go while Settings records one, and registered again after.
    fn sync_recording(&mut self) {
        let recording = self
            .settings_window
            .as_ref()
            .is_some_and(|w| w.recording.is_some());
        if recording == self.shortcuts_paused {
            return;
        }
        self.shortcuts_paused = recording;
        if recording {
            for index in 0..shortcuts::PAGES.len() {
                unsafe {
                    let _ = UnregisterHotKey(
                        Some(self.island.hwnd),
                        (shortcuts::HOTKEY_BASE + index) as i32,
                    );
                }
            }
            self.assistant_shortcut_away();
        } else {
            self.page_shortcuts();
            self.assistant_shortcut();
        }
    }

    fn settings_asked(&mut self, asked: Asked) -> Option<Asked> {
        match asked {
            // Drawn even when nothing changed (the focus moved); `adopt` draws what did.
            Asked::Settings(next) if next == self.settings => self.draw_settings(),
            Asked::Settings(next) => self.adopt(next),
            Asked::StartWithWindows(on) => {
                tray::set_starts_with_windows(on);
                self.draw_settings();
            }
            Asked::DesktopShortcut(on) => {
                if !desktop_link::set(on) {
                    self.tray.say(
                        "Ondaero",
                        &ru::tr(if on {
                            "The shortcut could not be put on the desktop"
                        } else {
                            "The shortcut could not be taken off the desktop"
                        }),
                    );
                }
                self.draw_settings();
            }
            Asked::Nothing => self.draw_settings(),
            Asked::Tasks => {
                self.show_mode(Mode::Tasks);
            }
            // A place of the island pressed in Settings: Tasks opens there.
            Asked::Go(go) => {
                self.show_mode(Mode::Tasks);
                if let Some(window) = &mut self.tasks_window {
                    window.go_to(go);
                }
                self.draw_tasks();
            }
            later => return Some(later),
        }
        None
    }
}

/// A calendar's event as Tasks' black panel has it: when it starts and ends within `day`.
fn agenda_event(
    event: &crate::calendar::Listed,
    day: crate::calendar::Day,
) -> tasks_window::page_view::Event {
    const MINUTE: i64 = 60_000;
    let begin = day.start();
    let minute = |at: i64| ((at - begin) / MINUTE).clamp(0, 24 * 60) as u32;
    // Begun before the day: it goes on from its first minute.
    let start = (!event.all_day).then(|| minute(event.start).min(24 * 60 - 1));
    tasks_window::page_view::Event {
        start,
        end: start.and(event.end).map(minute),
        title: event.title.to_owned(),
    }
}

/// The window's point a mouse message is at.
fn point(lparam: LPARAM) -> (i32, i32) {
    (
        (lparam.0 & 0xFFFF) as i16 as i32,
        ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
    )
}

/// The time now, as the clock with `hours` needs it: its seconds only where it shows them.
fn now(hours: Hours) -> Moment {
    let time = unsafe { GetLocalTime() };
    Moment {
        hour: u32::from(time.wHour),
        minute: u32::from(time.wMinute),
        second: if hours.seconds {
            u32::from(time.wSecond)
        } else {
            0
        },
        weekday: u32::from(time.wDayOfWeek),
        day: u32::from(time.wDay),
        month: u32::from(time.wMonth),
    }
}

/// The island's clock: as Isle's setting says, else as Windows' own short time (the taskbar's): 12-hour where it has
/// no "H", AM or PM where it has a "t".
fn hours(settings: &Settings) -> Hours {
    let mut hours = match settings.clock_format {
        ClockFormat::TwentyFour => Hours {
            twelve: false,
            meridiem: false,
            seconds: false,
        },
        ClockFormat::Twelve => Hours {
            twelve: true,
            meridiem: settings.show_am_pm,
            seconds: false,
        },
        ClockFormat::Windows => {
            let mut format = [0u16; 80];
            let length =
                unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_SSHORTTIME, Some(&mut format)) };
            Hours::of_format(&String::from_utf16_lossy(
                &format[..(length.max(1) as usize - 1).min(format.len())],
            ))
        }
    };
    hours.seconds = settings.clock_seconds.shown(taskbar_seconds());
    hours
}

/// Whether the taskbar's clock shows seconds (Windows' Settings → Personalization → Taskbar → "Show seconds in
/// system tray clock"): read with each tick of the clock, so a change shows by the next minute at the latest.
fn taskbar_seconds() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let mut on = 0u32;
    let mut size = size_of::<u32>() as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"),
            w!("ShowSecondsInSystemClock"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut on).cast()),
            Some(&mut size),
        )
    };
    read == windows::Win32::Foundation::ERROR_SUCCESS && on == 1
}

/// A 12-hour clock, for times in lists (they keep their AM or PM).
fn twelve_hour(settings: &Settings) -> bool {
    hours(settings).twelve
}

/// %APPDATA%\Isle\settings.json.
fn settings_path() -> PathBuf {
    paths::roaming().join("settings.json")
}

/// What the shortcuts start Ondaero with: signing in to Windows starts it without, and opens no window.
const TASKS_ARGUMENT: &str = "--tasks";

/// The link last pressed in this program, for `LINK_MESSAGE`.
static PRESSED_LINK: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// A link pressed somewhere in this program: whether it is to a task, and the island was asked to open it.
pub(crate) fn ask_for_task(link: &str) -> bool {
    if crate::task_link::task_of(link).is_none() {
        return false;
    }
    let Some(island) = (unsafe { FindWindowW(w!("OndaeroIsland"), PCWSTR::null()) }).ok() else {
        return false;
    };
    if let Ok(mut pressed) = PRESSED_LINK.lock() {
        *pressed = Some(link.to_owned());
    }
    unsafe { PostMessageW(Some(island), LINK_MESSAGE, WPARAM(0), LPARAM(0)) }.is_ok()
}

/// The task this start was asked for (`ondaero.exe ondaero://task/<id>`, as Windows opens such a link).
fn task_asked() -> Option<String> {
    std::env::args()
        .skip(1)
        .find_map(|arg| crate::task_link::task_of(&arg))
}

/// Gives a task to open to the Ondaero that runs already.
fn hand_task(first: HWND, task: &str) {
    let data = COPYDATASTRUCT {
        dwData: HANDED_TASK,
        cbData: task.len() as u32,
        lpData: task.as_ptr().cast_mut().cast(),
    };
    unsafe {
        let _ = SendMessageTimeoutW(
            first,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&raw const data as isize),
            SMTO_ABORTIFHUNG,
            5000,
            None,
        );
    }
}

/// What was handed over; any program may send such a message, so only a task's id is taken from it.
fn handed_task(lparam: LPARAM) -> Option<String> {
    let data = unsafe { (lparam.0 as *const COPYDATASTRUCT).as_ref() }?;
    if data.dwData != HANDED_TASK || data.lpData.is_null() || data.cbData > 64 {
        return None;
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) };
    let id = std::str::from_utf8(bytes).ok()?;
    crate::task_link::task_of(&format!("ondaero://task/{id}"))
}

/// Whether this start asked for the Tasks window (`ondaero.exe --tasks`).
fn tasks_asked() -> bool {
    std::env::args().skip(1).any(|arg| arg == TASKS_ARGUMENT)
}

/// The least the window may be, at scale 1: both its halves fit.
fn least_window() -> (f64, f64) {
    (
        settings_window::LEAST.0.max(tasks_window::LEAST.0),
        settings_window::LEAST.1.max(tasks_window::LEAST.1),
    )
}

/// Ondaero's window, for Tasks and Settings: an ordinary one, with Windows' title bar and Mica, Ondaero's icon, in the
/// taskbar and Alt+Tab while open; made hidden.
unsafe fn main_window_handle() -> windows::core::Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = w!("OndaeroMain");
        let icon_name = PCWSTR(std::ptr::without_provenance(1));
        let small = LoadImageW(
            Some(instance.into()),
            icon_name,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR | LR_SHARED,
        )
        .map(|handle| HICON(handle.0))
        .unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(main_proc),
            hInstance: instance.into(),
            hIcon: LoadIconW(Some(instance.into()), icon_name).unwrap_or_default(),
            hIconSm: small,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let (x, y, width, height) = tasks_window::first_place();
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            class,
            w!("Ondaero"),
            WS_OVERLAPPEDWINDOW,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        frame::apply(hwnd);
        Ok(hwnd)
    }
}

impl App {
    /// Ondaero's window showing Tasks: opened where it was last, or brought to the front.
    /// Started by the person: Tasks, or Welcome while it is still to be answered.
    fn started_by_hand(&mut self) {
        self.open_main(if self.welcome_shown() {
            Mode::Welcome
        } else {
            Mode::Tasks
        });
    }

    /// A task asked for from outside the program: Welcome comes first while it is still to be answered.
    fn open_linked(&mut self, task: &str) {
        if self.welcome_shown() {
            self.planner_mut().wanted_task = Some(task.to_owned());
            self.open_main(Mode::Welcome);
        } else {
            self.open_task_window(Some(task));
        }
    }

    fn open_tasks(&mut self) {
        self.open_main(Mode::Tasks);
    }

    /// Ondaero's window showing Tasks, opened from the island; with `hub`, that task open in it (in its list).
    pub(super) fn open_task_window(&mut self, hub: Option<&str>) {
        self.open_main_at(Mode::Tasks, hub);
    }

    /// Ondaero's window showing Tasks with its Files open (an offer's alert).
    fn open_people_files(&mut self) {
        self.open_main(Mode::Tasks);
        if let Some(window) = &mut self.tasks_window {
            window.open_files();
        }
        self.tasks_tell();
        self.draw_tasks();
    }

    /// Files held over the window at a point of it (`None`: gone from it); whether a task there takes them.
    fn tasks_files_over(&mut self, at: Option<(f64, f64)>) -> bool {
        let shown = self.shell.as_ref().is_some_and(|s| s.mode == Mode::Tasks);
        let Some(window) = self.tasks_window.as_mut() else {
            return false;
        };
        let changed = window.files_over(at.filter(|_| shown));
        let takes = window.files_taken();
        if changed {
            self.draw_tasks();
        }
        takes
    }

    fn tasks_files_drop(&mut self, paths: Vec<String>, at: (f64, f64)) -> bool {
        self.tasks_files_over(Some(at));
        let taken = self
            .tasks_window
            .as_mut()
            .is_some_and(|window| window.files_drop(paths));
        self.tasks_tell();
        self.draw_tasks();
        taken
    }

    fn draw_tasks(&mut self) {
        let twelve = twelve_hour(&self.settings);
        if let Some(window) = &mut self.tasks_window {
            let page = &self.island.calendar;
            let days = window
                .agenda_days()
                .into_iter()
                .map(|day| {
                    let events = crate::calendar::events_on(day, &page.system, page.own.events());
                    (day, events.iter().map(|e| agenda_event(e, day)).collect())
                })
                .collect();
            window.set_agenda(days);
            let _ = window.draw(&self.graphics, twelve);
            // The caret out of sight, or a part shorter than it was scrolled: known only once it is drawn.
            if window.settle_sight() {
                let _ = window.draw(&self.graphics, twelve);
            }
            for (id, name) in window.pictures_wanted() {
                tasks_hub::files(crate::planner::Ask::Picture { id, name });
            }
        }
    }

    /// A message to the Tasks window; its answer, if it was the window's to take.
    fn tasks_message(&mut self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        use windows::Win32::UI::WindowsAndMessaging::{
            IDC_IBEAM, SetCursor, WM_GESTURE, WM_GESTURENOTIFY, WM_MOUSEHWHEEL, WM_RBUTTONDOWN,
        };
        let window = self.tasks_window.as_mut()?;
        let done = Some(LRESULT(0));
        let redraw = match message {
            WM_SIZE => {
                let _ = window.resize(&self.graphics);
                true
            }
            WM_MOUSEMOVE => {
                let (x, y) = point(lparam);
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: window.hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut track);
                }
                window.pointer(x, y, wparam.0 & 1 != 0)
            }
            0x02A3 => window.leave(),
            WM_LBUTTONDOWN => {
                unsafe {
                    SetCapture(window.hwnd);
                }
                let (x, y) = point(lparam);
                window.press(x, y);
                true
            }
            WM_LBUTTONUP => {
                let (x, y) = point(lparam);
                window.release(x, y);
                unsafe {
                    let _ = ReleaseCapture();
                }
                true
            }
            WM_CAPTURECHANGED => window.cancel_drag(),
            windows::Win32::UI::WindowsAndMessaging::WM_SETCURSOR
                if lparam.0 & 0xFFFF == 1 && window.column_cursor() =>
            {
                unsafe {
                    let _ = SetCursor(
                        LoadCursorW(None, windows::Win32::UI::WindowsAndMessaging::IDC_SIZEWE).ok(),
                    );
                }
                return Some(LRESULT(1));
            }
            WM_RBUTTONDOWN => return done,
            WM_RBUTTONUP => {
                let (x, y) = point(lparam);
                window.context(x, y)
            }
            // Windows draws what is being composed: where the caret is, not in the window's corner.
            windows::Win32::UI::WindowsAndMessaging::WM_IME_STARTCOMPOSITION
            | windows::Win32::UI::WindowsAndMessaging::WM_IME_COMPOSITION => {
                if let Some(area) = window.caret_area() {
                    field::ime_at(window.hwnd, area);
                }
                return None;
            }
            WM_CHAR => {
                if window.swallow() {
                    return done;
                }
                if window.typing() {
                    window.typed_unit(wparam.0 as u16);
                } else if !char::from_u32(wparam.0 as u32).is_some_and(|c| window.menu_letter(c)) {
                    return done;
                }
                true
            }
            WM_KEYDOWN => {
                let shift = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0;
                let control = unsafe { GetKeyState(0x11) } < 0;
                if !window.key(wparam.0 as u16, shift, control) {
                    return None;
                }
                true
            }
            WM_GESTURENOTIFY => {
                let (x, y) = touch::down(window.hwnd, lparam);
                touch::pans(window.hwnd, window.finger_pans(x, y));
                return None;
            }
            WM_GESTURE => {
                let pan = self.finger.gesture(window.hwnd, lparam)?;
                window.finger(pan)
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                let shift = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0;
                window.wheel(delta, message == WM_MOUSEHWHEEL, shift)
            }
            windows::Win32::UI::WindowsAndMessaging::WM_SETCURSOR
                if lparam.0 & 0xFFFF == 1 && window.wants_text_cursor() =>
            {
                unsafe {
                    let _ = SetCursor(LoadCursorW(None, IDC_IBEAM).ok());
                }
                return Some(LRESULT(1));
            }
            WM_DPICHANGED => {
                let suggested = unsafe { &*(lparam.0 as *const RECT) };
                unsafe {
                    let _ = SetWindowPos(
                        window.hwnd,
                        None,
                        suggested.left,
                        suggested.top,
                        suggested.right - suggested.left,
                        suggested.bottom - suggested.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                let _ = window.resize(&self.graphics);
                true
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
                window.theme();
                self.draw_tasks();
                return None;
            }
            WM_GETMINMAXINFO => {
                let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
                info.ptMinTrackSize = frame::least(window.hwnd, tasks_window::LEAST);
                return done;
            }
            WM_CLOSE => {
                self.close_main();
                return done;
            }
            WM_DESTROY => {
                if let Some(mut window) = self.tasks_window.take() {
                    self.planner = Some(window.take_board());
                }
                return done;
            }
            _ => return None,
        };
        // What was changed told to the hub (and files fetched or put), then drawn.
        self.tasks_tell();
        if redraw {
            self.draw_tasks();
        }
        done
    }
}

/// Back (`false`) or Forward (`true`) asked as in a browser, and whether with the keys: Alt with an arrow, the
/// keyboard's own two keys, the mouse's side buttons.
fn travel_asked(message: u32, wparam: WPARAM) -> Option<(bool, bool)> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_SHIFT};
    use windows::Win32::UI::WindowsAndMessaging::WM_XBUTTONUP;
    match (message, wparam.0) {
        (WM_SYSKEYDOWN, key @ (0x25 | 0x27))
            if !field::key_down(VK_CONTROL) && !field::key_down(VK_SHIFT) =>
        {
            Some((key == 0x27, true))
        }
        (WM_KEYDOWN, key @ (0xA6 | 0xA7)) => Some((key == 0xA7, true)),
        (WM_XBUTTONUP, buttons) => match (buttons >> 16) & 0xFFFF {
            1 => Some((false, false)),
            2 => Some((true, false)),
            _ => None,
        },
        _ => None,
    }
}

/// The window light or dark as Settings has it: `None` as Windows' app mode.
fn window_dark(settings: &Settings) -> Option<bool> {
    match settings.window_theme {
        crate::settings::WindowTheme::System => None,
        crate::settings::WindowTheme::Light => Some(false),
        crate::settings::WindowTheme::Dark => Some(true),
    }
}

/// Tasks' preferences as Settings keeps them (its Theme and its Tasks page).
fn tasks_prefs(settings: &Settings) -> crate::planner::Prefs {
    use crate::planner::{Theme, View};
    use crate::settings::{TasksOpens, WindowTheme};
    let tasks = settings.tasks;
    crate::planner::Prefs {
        theme: match settings.window_theme {
            WindowTheme::System => Theme::Auto,
            WindowTheme::Light => Theme::Light,
            WindowTheme::Dark => Theme::Dark,
        },
        week_start: calendar::first_weekday(),
        start_view: match tasks.opens {
            TasksOpens::MyDay => View::MyDay,
            TasksOpens::Next7 => View::Next7,
            TasksOpens::All => View::All,
        },
        show_done: tasks.show_completed,
    }
}
