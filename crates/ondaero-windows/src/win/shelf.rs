// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

pub mod clipboard;
pub mod history;
pub mod os;
pub mod phone;
pub mod previews;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ondaero_core::shelf::{Shelf, ShelfItem};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::Ole::{
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, RegisterDragDrop,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetDoubleClickTime, ReleaseCapture, SetCapture, VK_LBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, KillTimer, PostMessageW, SM_CXDRAG, SM_CYDRAG, SetTimer, WM_APP,
};

use self::history::History;
use self::os::{Carried, Picture, Saved};
use self::previews::{Previews, What};
use super::App;
use super::alert::{Alert, Lead};
use super::pages::shelf::{Ask, Peer, Sending, Tab, To};
use super::pages::{Action, Kind};
use super::with_app;
use crate::layout::State;
use crate::report::OnPanic;
use crate::shelf::{self as rules, file_name, is_copy, path_from_uri, uri_from_path};

/// What its work off the island's thread sends the island's window; its wParam says what is ready.
pub const MESSAGE: u32 = WM_APP + 8;
const STARTED: usize = 0;
const PREVIEWS: usize = 1;
const PRUNED: usize = 2;
const SAVED: usize = 3;
const PICTURE: usize = 4;
const CLIPS: usize = 5;
const SHELVED: usize = 6;
const PHONE: usize = 7;
const COPIED: usize = 8;
/// Its timers' ids on the island's window: 14 wakes the page when something on it changes by itself (a "Copied" fades,
/// the hint forgets a file added, a landing gives up waiting for the file's colour).
pub const TIMERS: [usize; 3] = [14, 15, 24];
const WAKE: usize = TIMERS[0];
const WATCH: usize = TIMERS[1];
/// A clipboard card removed goes from the history once it has shrunk away.
pub(super) const REMOVE_TIMER: usize = TIMERS[2];
/// A drag that left the island is looked at this often while its button is held: Windows tells a window nothing of
/// a drag elsewhere.
const WATCH_MS: u32 = 100;
/// A drag that opened the shelf and goes this far off closes it again (DRAG_AWAY, CSS px).
const DRAG_AWAY: f64 = 260.0;
/// A dragged file's colour is read within this long or not at all (COLOR_LATE_MS); the flare waits this long for a
/// new file's colour, then lights in the shelf's own (COLOR_WAIT_MS).
const COLOR_LATE: Duration = Duration::from_millis(1500);
const COLOR_WAIT: Duration = Duration::from_millis(400);
/// A tile's preview and a file's own icon (files.js's PREVIEW_SIZE, ICON_SIZE), pictures cut at twice the tile's
/// size at least, sharp on a display at 200% (thumbnails.js's PIXELS).
const PREVIEW: f64 = 52.0;
const ICON: f64 = 46.0;
/// What became of sending a file is said this long in the hint.
const SAID_MS: u64 = 6000;
/// A drag that opens the island meets names under it at once: they take a file only after this long, so one thrown
/// at the island lands on the shelf. Held over "More", the names turn this often.
const AIM_AFTER: Duration = Duration::from_millis(500);
const TURN_EVERY: Duration = Duration::from_millis(900);
/// The save alerts show this long (NOTIFICATION_DURATION).
const ALERT_MS: u32 = 4000;

pub struct Service {
    path: PathBuf,
    /// Whether the shelf may be saved: not over a file there but unreadable (`rules::load`).
    writable: bool,
    own_dir: PathBuf,
    shelf: Shelf,
    previews: Previews,
    pruning: Arc<AtomicBool>,
    pruned: Arc<Mutex<Vec<String>>>,
    saved: Arc<Mutex<Vec<(String, Saved)>>>,
    /// Files clicked, and whether each is on the clipboard.
    copied: Arc<Mutex<Vec<(String, bool)>>>,
    /// Files being saved into Downloads: a second ↓ on one is let be.
    saving: HashSet<String>,
    picture: Picture,
    /// The clipboard's history.
    history: History,
    /// Sharing with a phone.
    phone: phone::Phone,
    /// A press on a tile, where, which may become a drag out.
    press: Option<(String, i32, i32)>,
    /// The file to drag out once the app is free, and whether a file is being dragged out now.
    drag_path: Option<String>,
    dragging_out: bool,
    /// When a drag came in (its files' colours are waited on for a while).
    drag_since: Option<Instant>,
    /// When the drag came over "More" (or last turned the names there).
    turn_since: Option<Instant>,
    /// The last click on a tile, for a double click.
    last_click: Option<(String, Instant)>,
    /// A file that just landed, waiting a moment for its colour.
    landing: Option<(String, Instant)>,
    /// Whether the Shelf page is on screen (open on it), as last looked.
    active: bool,
    /// Alerts that came while the island was open, shown once it closes (as GNOME queues them).
    waiting: Vec<Alert>,
    /// The island's window takes drops (it may not, if Windows refused it).
    _target: Option<IDropTarget>,
}

impl Service {
    /// Starts it for the island's window `hwnd`, its files in `dir` (beside Settings).
    pub fn start(hwnd: HWND, dir: &Path) -> Self {
        let path = dir.join("shelf.json");
        let own_dir = dir.join("shelf");
        let (shelf, writable, tidy) = rules::load(&path);
        if tidy {
            remove_unlisted_copies(&shelf, &own_dir);
        }
        // OLE is set up on this thread before the window is made (`run`).
        let target: IDropTarget = os::Target::new(hwnd).into();
        let target = unsafe { RegisterDragDrop(hwnd, &target) }
            .is_ok()
            .then_some(target);
        unsafe {
            let _ = PostMessageW(Some(hwnd), MESSAGE, WPARAM(STARTED), LPARAM(0));
        }
        Self {
            path,
            writable,
            own_dir,
            shelf,
            previews: Previews::new(hwnd, MESSAGE, PREVIEWS),
            pruning: Arc::default(),
            pruned: Arc::default(),
            saved: Arc::default(),
            copied: Arc::default(),
            saving: HashSet::new(),
            picture: Arc::default(),
            history: History::start(hwnd, dir, MESSAGE, CLIPS),
            phone: phone::Phone::new(hwnd),
            press: None,
            drag_path: None,
            dragging_out: false,
            drag_since: None,
            turn_since: None,
            last_click: None,
            landing: None,
            active: false,
            waiting: Vec::new(),
            _target: target,
        }
    }

    fn own_dir(&self) -> String {
        self.own_dir.to_string_lossy().into_owned()
    }

    /// Takes `uri` off the shelf, deleting it only if it is the Shelf's own copy; whether it was there.
    fn remove(&mut self, uri: &str) -> bool {
        if !self.shelf.remove(uri) {
            return false;
        }
        if let Some(path) = path_from_uri(uri)
            && is_copy(&path, &self.own_dir())
        {
            let _ = std::fs::remove_file(path);
        }
        true
    }

    fn save(&self) {
        if self.writable {
            let _ = rules::save(&self.shelf, &self.path);
        }
    }

    /// The clipboard's number after Isle put something there itself: not a copy to keep.
    fn set_own(&mut self, own: Option<u32>) {
        self.history.set_own(own);
    }
}

/// Deletes copies in the Shelf's folder no longer on the shelf (taken off while Isle was not running), on a thread
/// of its own.
fn remove_unlisted_copies(shelf: &Shelf, dir: &Path) {
    let listed: Vec<String> = shelf
        .items()
        .iter()
        .filter_map(|item| path_from_uri(&item.uri))
        .map(|path| path.to_lowercase())
        .collect();
    let dir = dir.to_path_buf();
    let _ = std::thread::Builder::new()
        .name("isle-shelf-tidy".into())
        .spawn(move || {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                return;
            };
            for path in entries.flatten().map(|entry| entry.path()) {
                let name = path.to_string_lossy().to_lowercase();
                if path.is_file() && !listed.contains(&name) {
                    let _ = std::fs::remove_file(&path);
                }
            }
        });
}

/// Drags the file pressed on out of the island, with the app free meanwhile (Windows runs the drag's own loop of
/// messages); the island stays open while it goes.
pub fn drag_out() {
    let Some((hwnd, path)) = with_app(|app| {
        let path = app.shelf.drag_path.take()?;
        app.shelf.dragging_out = true;
        Some((app.island.hwnd, path))
    })
    .flatten() else {
        return;
    };
    let there = os::drag_out(hwnd, &path);
    with_app(|app| {
        if !there {
            app.shelf_say(OUT_OF_REACH);
        }
        app.shelf.dragging_out = false;
        // Closes after the usual wait unless the pointer is back on it (GNOME's drag-end).
        app.tracking = false;
        app.leave_later();
    });
}

impl App {
    /// Another tab: typing in the Clipboard's search stops as its controls go (its words kept for its return).
    fn shelf_tab(&mut self, tab: Tab) {
        if tab != Tab::Clipboard && self.island.shelf.clips.searching {
            self.stop_typing(true);
        }
        self.island.shelf.show_tab(tab);
    }

    /// A click on its page.
    pub(super) fn shelf_ask(&mut self, ask: Ask) {
        match ask {
            Ask::Tab(tab) => {
                self.shelf_tab(tab);
                self.shelf_redraw();
            }
            Ask::Copy(uri) => self.shelf_copy(uri),
            Ask::Remove(uri) => {
                if self.shelf.remove(&uri) {
                    self.shelf.save();
                    self.shelf_sync();
                }
            }
            Ask::Save(uri) => self.shelf_save(uri),
            Ask::StopSaving(uri) => self.island.shelf.stop_saving(&uri),
            Ask::Send(uri) => {
                let name = self
                    .shelf
                    .shelf
                    .items()
                    .iter()
                    .find(|item| item.uri == uri)
                    .map_or_else(|| file_name(&uri).to_owned(), |item| item.name.clone());
                let peers = self.shelf_peers();
                self.island.shelf.send(Some(Sending {
                    uri,
                    text: None,
                    name,
                    peers,
                }));
                self.shelf_redraw();
            }
            Ask::SendTo(to) => {
                if let Some(sending) = self.island.shelf.sending.take() {
                    if let Some(text) = sending.text {
                        self.shelf_send_text(text, &to);
                        return;
                    }
                    self.shelf_send(path_from_uri(&sending.uri).into_iter().collect(), &to);
                }
                self.shelf_redraw();
            }
            Ask::SendMore => {
                self.island.shelf.more_names();
                self.shelf_redraw();
            }
            Ask::SendCancel => {
                self.island.shelf.send(None);
                self.shelf_redraw();
            }
            Ask::ClearTransfers => self.clear_transfers(),
            Ask::Clip(ask) => self.clips_ask(ask),
            Ask::Phone(ask) => self.phone_ask(ask),
            Ask::Show(path) => {
                os::show_in_folder(&path);
                if self.island.state == State::Alert {
                    self.alert_done();
                }
            }
        }
    }

    /// Who a file can be sent to now: the person's devices online, then the people they share a space or a board with.
    fn shelf_peers(&self) -> Vec<Peer> {
        let mut peers: Vec<Peer> = self
            .sync_peers()
            .into_iter()
            .map(|(id, name, icon)| Peer {
                to: To::Device(id),
                name,
                icon,
            })
            .collect();
        if let Some(board) = self.planner_now()
            && board.online
            && board.files.ready
        {
            peers.extend(board.file_people().into_iter().map(|(id, name)| Peer {
                to: To::Person(id),
                name,
                icon: "isle-people",
            }));
        }
        peers
    }

    /// The files at `paths` sent to `to`: to a device at once, to a person as offers they answer. Whether they went
    /// on their way; if not, the hint says why.
    fn shelf_send(&mut self, paths: Vec<String>, to: &To) -> bool {
        let peer = self.shelf_peers().into_iter().find(|peer| peer.to == *to);
        let most = matches!(to, To::Person(_)).then_some(crate::people_files::MOST);
        let why = match &peer {
            _ if paths.is_empty() => Some("The file is no longer there"),
            None => Some("Not there any more: try again"),
            Some(_) => rules::unsendable(&paths, most),
        };
        if let Some(why) = why {
            self.shelf_say(why);
            return false;
        }
        let name = peer.map(|peer| peer.name).unwrap_or_default();
        match to {
            To::Device(id) => {
                for path in &paths {
                    self.sync_send_file(&uri_from_path(path), id);
                }
            }
            To::Person(id) => {
                for path in paths {
                    self.planner_mut()
                        .offer_file(id.clone(), name.clone(), path.into(), true);
                }
                self.tasks_tell();
                self.draw_tasks();
                let words = super::ru::tr("Sending to {name}\u{2026}").replace("{name}", &name);
                self.shelf_say(&words);
            }
        }
        true
    }

    /// Copied words sent to `to`: onto the clipboard of one's own device, or offered to a person.
    fn shelf_send_text(&mut self, text: String, to: &To) {
        let Some(peer) = self.shelf_peers().into_iter().find(|peer| peer.to == *to) else {
            self.shelf_say("Not there any more: try again");
            return;
        };
        let words = match to {
            To::Device(id) => {
                super::sync::send_text(id, &text);
                "Text sent to {name}"
            }
            To::Person(id) => {
                self.planner_mut()
                    .offer_text(id.clone(), peer.name.clone(), text, true);
                self.tasks_tell();
                self.draw_tasks();
                "Sending to {name}\u{2026}"
            }
        };
        self.shelf_say(&super::ru::tr(words).replace("{name}", &peer.name));
    }

    /// How an offer made from the Shelf went: in its hint while it is on show, else on the island.
    pub(super) fn shelf_offered(&mut self, file: &str, person: &str, why: Option<&'static str>) {
        let title = match why {
            None => super::ru::tr("Offered to {name}: waiting for a yes"),
            Some(_) => super::ru::tr("Not sent to {name}"),
        }
        .replace("{name}", person);
        if self.shelf.active {
            let words = why.map_or_else(
                || title.clone(),
                |why| format!("{title}. {}", super::ru::tr(why)),
            );
            self.shelf_say(&words);
            if why.is_none() {
                return;
            }
        }
        self.shelf_tell(Alert {
            key: "people-file-sent",
            id: format!("{person}/{file}"),
            lead: Lead::Icon(if why.is_none() {
                "isle-send-symbolic"
            } else {
                "isle-warning-symbolic"
            }),
            title,
            subtitle: why.map_or_else(
                || {
                    if file == crate::people_files::TEXT_NAME {
                        super::ru::tr("Text").into_owned()
                    } else {
                        file.to_owned()
                    }
                },
                |why| super::ru::tr(why).into_owned(),
            ),
            tone: Some(if why.is_none() {
                crate::look::GREEN
            } else {
                crate::look::RED
            }),
            action: Some(("Show", Action::PeopleFiles)),
            millis: 6000,
            ..Default::default()
        });
    }

    /// `words` in the Files tab's hint for a few seconds.
    fn shelf_say(&mut self, words: &str) {
        self.island
            .shelf
            .set_share_error(Some(words.to_owned()), SAID_MS);
        self.shelf_redraw();
    }

    /// Its MESSAGE came: work done off the island's thread.
    pub(super) fn shelf_message(&mut self, wparam: WPARAM, _lparam: LPARAM) {
        match wparam.0 {
            STARTED => {
                self.shelf_settings();
                self.shelf_sync();
                self.clips_sync();
            }
            CLIPS => self.clips_reads(),
            PHONE => self.phone_message(_lparam.0 == 1),
            SHELVED => self.clips_shelved(),
            PREVIEWS => self.shelf_previews(),
            PRUNED => {
                let gone = self
                    .shelf
                    .pruned
                    .lock()
                    .map(|mut gone| std::mem::take(&mut *gone))
                    .unwrap_or_default();
                let mut changed = false;
                for uri in gone {
                    changed |= self.shelf.remove(&uri);
                }
                if changed {
                    self.shelf.save();
                    self.shelf_sync();
                }
            }
            SAVED => {
                let saved = self
                    .shelf
                    .saved
                    .lock()
                    .map(|mut saved| std::mem::take(&mut *saved))
                    .unwrap_or_default();
                for (uri, result) in saved {
                    self.shelf.saving.remove(&uri);
                    self.island.shelf.set_saving(&uri, None);
                    if result.is_ok() {
                        self.island.shelf.flash_copied(&uri);
                    }
                    if result.as_ref().is_err_and(|why| why == os::STOPPED) {
                        continue;
                    }
                    self.shelf_tell(saved_alert(result));
                }
                self.shelf_redraw();
            }
            COPIED => {
                let copied = self
                    .shelf
                    .copied
                    .lock()
                    .map(|mut copied| std::mem::take(&mut *copied))
                    .unwrap_or_default();
                for (uri, done) in copied {
                    if done {
                        self.island.shelf.flash_copied(&uri);
                        self.shelf_redraw();
                    } else {
                        self.shelf_say(OUT_OF_REACH);
                    }
                }
            }
            PICTURE => {
                let picture = self.shelf.picture.lock().ok().and_then(|mut p| p.take());
                if let Some((picture, own)) = picture {
                    self.clips_picture(picture, own);
                }
            }
            _ => {}
        }
    }

    /// One of its TIMERS fired.
    pub(super) fn shelf_timer(&mut self, id: usize) {
        unsafe {
            let _ = KillTimer(Some(self.island.hwnd), id);
        }
        match id {
            REMOVE_TIMER => self.clips_removed(),
            WAKE => {
                if let Some((_, until)) = &self.shelf.landing
                    && *until <= Instant::now()
                {
                    self.shelf.landing = None;
                    self.shelf_land(None);
                }
                self.shelf_redraw();
            }
            WATCH => self.shelf_watch(),
            _ => {}
        }
    }

    /// Settings changed: the Shelf's tab shows unless it is left out (`hidden-pages`).
    pub(super) fn shelf_settings(&mut self) {
        let shown = !self
            .settings
            .hidden_pages
            .iter()
            .any(|page| page == "shelf");
        if shown != self.island.shelf.shown {
            self.island.shelf.shown = shown;
            self.island.changed(&self.graphics, &self.settings);
        }
        // History on or off (or the Shelf left out): the cards say so.
        self.clips_sync();
    }

    /// The island moved on (opened, closed, another page): the Shelf page comes on screen or goes (its
    /// `onActivate`, `onDeactivate`); alerts held while it was open show once it closes.
    pub(super) fn shelf_follow(&mut self) {
        let active = self.island.state == State::Open && self.island.page() == Kind::Shelf;
        if active != self.shelf.active {
            self.shelf.active = active;
            if active {
                self.shelf_prune();
                self.clips_activate();
            } else {
                self.island.shelf.deactivate();
                self.clips_deactivate();
            }
        }
        if self.island.state == State::Closed && !self.shelf.waiting.is_empty() {
            for alert in std::mem::take(&mut self.shelf.waiting) {
                self.post(alert);
            }
        }
    }

    /// Whether the island stays open whatever the pointer does: a file is dragged out of it, or into it.
    pub(super) fn shelf_holds_open(&self) -> bool {
        self.shelf.dragging_out || self.island.shelf.dropping()
    }

    /// Closes the island after the usual wait (COLLAPSE_DELAY_MS) unless the pointer is on it by then.
    fn leave_later(&self) {
        unsafe {
            SetTimer(
                Some(self.island.hwnd),
                super::LEAVE_TIMER,
                super::LEAVE_MS,
                None,
            );
        }
    }

    /// The shelf changed: the page shows it, its previews are made, and a file that just landed flares the light.
    fn shelf_sync(&mut self) {
        let items: Vec<ShelfItem> = self.shelf.shelf.items().to_vec();
        let own_dir = self.shelf.own_dir();
        let landed = self.island.shelf.set_items(items.clone(), &own_dir);
        self.shelf.phone.shelf_changed(&items);
        let dragged: Vec<String> = self.island.shelf.dragged().unwrap_or_default().to_vec();
        let wanted = |uri: &str| {
            items.iter().any(|item| item.uri == uri) || dragged.iter().any(|d| d == uri)
        };
        self.island.shelf.keep_previews(wanted);
        self.shelf.previews.keep_only(wanted);
        for item in &items {
            self.shelf_preview(&item.uri);
        }
        if let Some(uri) = landed
            && self.shelf.active
            && self.island.shelf.tab() == Tab::Files
        {
            match self.island.shelf.preview_color(&uri) {
                Some(color) => self.shelf_land(Some(color)),
                None => self.shelf.landing = Some((uri, Instant::now() + COLOR_WAIT)),
            }
        }
        self.island.changed(&self.graphics, &self.settings);
        self.shelf_wake();
    }

    /// Asks for `uri`'s preview unless it is made.
    fn shelf_preview(&mut self, uri: &str) {
        if self.island.shelf.preview_color(uri).is_some() {
            return;
        }
        let Some(path) = path_from_uri(uri) else {
            return;
        };
        let scale = self.scale().max(1.0);
        let picture = (PREVIEW * scale).ceil().max(2.0 * PREVIEW) as u32;
        let icon = (ICON * scale).ceil() as u32;
        self.shelf
            .previews
            .ask(uri, &path, What::Preview { picture, icon });
    }

    /// Previews came: on their tiles; a dragged file's colour into the light; a landed file's into its flare.
    fn shelf_previews(&mut self) {
        let made = self.shelf.previews.take();
        if made.is_empty() {
            return;
        }
        let landing = self.shelf.landing.clone();
        for preview in made {
            if ["app:", "type:", "thumb:"]
                .iter()
                .any(|prefix| preview.uri.starts_with(prefix))
            {
                self.island.shelf.clips.set_image(preview);
                continue;
            }
            if let Some((uri, _)) = &landing
                && *uri == preview.uri
            {
                self.shelf.landing = None;
                let color = preview.color;
                self.island.shelf.set_preview(preview);
                self.shelf_land(Some(color));
                continue;
            }
            self.island.shelf.set_preview(preview);
        }
        self.shelf_drag_colors();
        self.shelf_redraw();
    }

    /// The light takes the dragged files' colours, at most three, those read in time.
    fn shelf_drag_colors(&mut self) {
        if !self
            .shelf
            .drag_since
            .is_some_and(|since| since.elapsed() < COLOR_LATE)
        {
            return;
        }
        let Some(dragged) = self.island.shelf.dragged() else {
            return;
        };
        let colors: Vec<[f64; 3]> = dragged
            .iter()
            .take(3)
            .filter_map(|uri| self.island.shelf.preview_color(uri))
            .collect();
        let (mut light, _) = self.island.shelf.light();
        light.set_file_colors(&colors);
    }

    /// A file landed: the light flares in its colour, and the hint says so for a moment.
    fn shelf_land(&mut self, color: Option<[f64; 3]>) {
        {
            let (mut light, now) = self.island.shelf.light();
            light.land(color, now);
        }
        self.island.shelf.set_added(true);
        self.shelf_redraw();
    }

    /// Draws the island again unless frames are on their way anyway, and sets the page's wake.
    pub(super) fn shelf_redraw(&mut self) {
        if !self.island.moving() {
            let _ = self.island.draw(&self.graphics);
        }
        self.shelf_wake();
    }

    /// The timer for the next change the page makes by itself, if any.
    fn shelf_wake(&mut self) {
        let landing = self
            .shelf
            .landing
            .as_ref()
            .map(|(_, until)| until.saturating_duration_since(Instant::now()));
        let next = match (self.island.shelf.wake_in(), landing) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        unsafe {
            match next {
                Some(wait) => {
                    SetTimer(
                        Some(self.island.hwnd),
                        WAKE,
                        (wait.as_millis() as u32).max(10),
                        None,
                    );
                }
                None => {
                    let _ = KillTimer(Some(self.island.hwnd), WAKE);
                }
            }
        }
    }

    /// Drops files gone since (moved or deleted, maybe while Isle was off), checked on a thread of their own: one on
    /// a share that went away can hang, and holds up nothing else.
    fn shelf_prune(&mut self) {
        if self.shelf.pruning.swap(true, Ordering::AcqRel) {
            return;
        }
        let files: Vec<(String, String)> = self
            .shelf
            .shelf
            .items()
            .iter()
            .filter_map(|item| path_from_uri(&item.uri).map(|path| (item.uri.clone(), path)))
            .collect();
        let (pruning, pruned, window) = (
            self.shelf.pruning.clone(),
            self.shelf.pruned.clone(),
            self.island.hwnd.0 as usize,
        );
        let started = std::thread::Builder::new()
            .name("isle-shelf-check".into())
            .spawn(move || {
                let _gone = OnPanic(|| pruning.store(false, Ordering::Release));
                let gone: Vec<String> = files
                    .into_iter()
                    .filter(|(_, path)| is_gone(Path::new(path)))
                    .map(|(uri, _)| uri)
                    .collect();
                if !gone.is_empty()
                    && let Ok(mut pruned) = pruned.lock()
                {
                    pruned.extend(gone);
                }
                pruning.store(false, Ordering::Release);
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(window as *mut _)),
                        MESSAGE,
                        WPARAM(PRUNED),
                        LPARAM(0),
                    );
                }
            })
            .is_ok();
        if !started {
            self.shelf.pruning.store(false, Ordering::Release);
        }
    }

    /// A click copies the file; a second one soon after opens it (files.js's `_onClicked`).
    fn shelf_copy(&mut self, uri: String) {
        let now = Instant::now();
        let window = Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }));
        let double = self
            .shelf
            .last_click
            .as_ref()
            .is_some_and(|(last, at)| *last == uri && now.duration_since(*at) < window);
        self.shelf.last_click = (!double).then(|| (uri.clone(), now));
        let Some(path) = path_from_uri(&uri) else {
            return;
        };
        if double {
            os::open(&path);
            return;
        }
        // Said once it is on the clipboard: a file out of reach is not.
        let (copied, window) = (self.shelf.copied.clone(), self.island.hwnd.0 as usize);
        os::copy(
            self.island.hwnd,
            &path,
            MESSAGE,
            PICTURE,
            self.shelf.picture.clone(),
            move |done| {
                if let Ok(mut copied) = copied.lock() {
                    copied.push((uri, done));
                }
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(window as *mut _)),
                        MESSAGE,
                        WPARAM(COPIED),
                        LPARAM(0),
                    );
                }
            },
        );
    }

    /// ↓ on a file the Shelf keeps itself: into Downloads, then an alert says so, with Show (controller.js's
    /// `_saveToDownloads`). Only the Shelf's own copies, whoever asks.
    fn shelf_save(&mut self, uri: String) {
        let own_dir = self.shelf.own_dir();
        let Some(path) = path_from_uri(&uri).filter(|path| is_copy(path, &own_dir)) else {
            return;
        };
        if !self.shelf.saving.insert(uri.clone()) {
            return;
        }
        let (saved, window) = (self.shelf.saved.clone(), self.island.hwnd.0 as usize);
        let of = uri.clone();
        let saving = os::save_to_downloads(&path, move |result| {
            if let Ok(mut saved) = saved.lock() {
                saved.push((of, result));
            }
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(window as *mut _)),
                    MESSAGE,
                    WPARAM(SAVED),
                    LPARAM(0),
                );
            }
        });
        self.island.shelf.set_saving(&uri, Some(saving));
        self.shelf_wake();
    }

    /// The alert with `key` is no longer needed: off the island, or out of those waiting.
    fn shelf_forget_alert(&mut self, key: &str) {
        self.shelf.waiting.retain(|alert| alert.key != key);
        if self.island.state == State::Alert
            && self
                .island
                .alerts
                .shown
                .as_ref()
                .is_some_and(|alert| alert.key == key)
        {
            self.alert_done();
        }
    }

    /// Shows `alert` now, or once the island closes if it is open (GNOME queues alerts while it is open).
    fn shelf_tell(&mut self, alert: Alert) {
        if self.island.state == State::Open {
            self.shelf
                .waiting
                .retain(|waiting| waiting.key != alert.key);
            self.shelf.waiting.push(alert);
        } else {
            self.post(alert);
        }
    }

    /// A press on the open island: on a file's tile it may become a drag out, so the pointer is followed even off
    /// the island until it is let go.
    pub(super) fn shelf_press(&mut self, x: i32, y: i32) {
        if self.island.state != State::Open {
            return;
        }
        if let Some(Action::Shelf(Ask::Copy(uri))) = self.island.hit(x, y) {
            self.shelf.press = Some((uri, x, y));
            unsafe {
                SetCapture(self.island.hwnd);
            }
        }
    }

    /// Whether the pointer, pressed on a tile, has moved far enough to drag the file out (Windows' own drag
    /// distance); the drag is then made once the app is free (`drag_out`).
    pub(super) fn shelf_drags(&mut self, x: i32, y: i32) -> bool {
        let Some((_, from_x, from_y)) = &self.shelf.press else {
            return false;
        };
        let (reach_x, reach_y) =
            unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
        if (x - from_x).abs() <= reach_x && (y - from_y).abs() <= reach_y {
            return false;
        }
        let Some((uri, ..)) = self.shelf.press.take() else {
            return false;
        };
        unsafe {
            let _ = ReleaseCapture();
        }
        self.shelf.drag_path = path_from_uri(&uri);
        self.shelf.drag_path.is_some()
    }

    /// The button came up: no drag after all.
    pub(super) fn shelf_release(&mut self) {
        if self.shelf.press.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
    }

    /// A drag came onto the island: files open it on the Shelf's Files tab, the light ready (controller.js's
    /// `drag-near`); anything else is left alone.
    pub(super) fn shelf_drag_enter(&mut self, what: Carried, at: (i32, i32)) -> DROPEFFECT {
        if self.shelf.dragging_out || !self.island.shelf.shown || self.island.hidden {
            return DROPEFFECT_NONE;
        }
        let uris: Vec<String> = match what {
            Carried::Nothing => return DROPEFFECT_NONE,
            Carried::Files(paths) => paths.iter().map(|path| uri_from_path(path)).collect(),
            Carried::Online => Vec::new(),
        };
        unsafe {
            let _ = KillTimer(Some(self.island.hwnd), WATCH);
        }
        if !self.island.shelf.dropping() {
            self.shelf_tab(Tab::Files);
            self.island.shelf.set_dropping(true);
            self.shelf.drag_since = Some(Instant::now());
            if self.island.state != State::Open || self.island.page() != Kind::Shelf {
                self.open_on(Kind::Shelf);
            }
        }
        for uri in uris.iter().take(3) {
            self.shelf_preview(uri);
        }
        let targets = if uris.is_empty() {
            Vec::new()
        } else {
            self.shelf_peers()
        };
        self.island.shelf.set_targets(targets);
        self.island.shelf.set_dragged(uris);
        self.shelf_drag_colors();
        self.shelf_drag_over(at)
    }

    /// The drag moves over the island: over it once it is open, where a drop lands; whether it may.
    pub(super) fn shelf_drag_over(&mut self, at: (i32, i32)) -> DROPEFFECT {
        if !self.island.shelf.dropping() {
            return DROPEFFECT_NONE;
        }
        let over = self.island.state == State::Open;
        let before = (self.island.shelf.refusal(), self.island.shelf.over());
        self.island.shelf.set_over(over);
        let aimed = self.shelf_aim(at);
        let mut changed = self.island.shelf.set_aimed(aimed.clone());
        if aimed != Some(Ask::SendMore) {
            self.shelf.turn_since = None;
        } else if self
            .shelf
            .turn_since
            .get_or_insert_with(Instant::now)
            .elapsed()
            >= TURN_EVERY
        {
            self.shelf.turn_since = Some(Instant::now());
            self.island.shelf.more_names();
            changed = true;
        }
        if changed || before != (self.island.shelf.refusal(), self.island.shelf.over()) {
            self.shelf_redraw();
        }
        if matches!(aimed, Some(Ask::SendTo(_))) {
            return DROPEFFECT_COPY;
        }
        if over && self.island.shelf.refusal().is_none() {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        }
    }

    /// What a drag at the screen's point `at` is over, among the names it can be let go on.
    fn shelf_aim(&self, (x, y): (i32, i32)) -> Option<Ask> {
        let settled = self
            .shelf
            .drag_since
            .is_some_and(|since| since.elapsed() >= AIM_AFTER);
        if !settled || self.island.state != State::Open {
            return None;
        }
        let at = self.island.screen_to_inner(POINT { x, y });
        match self.island.hit(at.x, at.y) {
            Some(Action::Shelf(ask @ (Ask::SendTo(_) | Ask::SendMore))) => Some(ask),
            _ => None,
        }
    }

    /// The drag left the island; it may come back, end elsewhere, or go far off (watched until then).
    pub(super) fn shelf_drag_leave(&mut self) {
        if !self.island.shelf.dropping() {
            return;
        }
        self.island.shelf.set_over(false);
        self.island.shelf.set_aimed(None);
        self.shelf.turn_since = None;
        unsafe {
            SetTimer(Some(self.island.hwnd), WATCH, WATCH_MS, None);
        }
        self.shelf_redraw();
    }

    /// Files let go over the island: on the shelf unless they can't all land (shelf.js's `endDrop`); the light
    /// waits for them, then flares.
    pub(super) fn shelf_drop(&mut self, what: Carried, at: (i32, i32)) -> DROPEFFECT {
        unsafe {
            let _ = KillTimer(Some(self.island.hwnd), WATCH);
        }
        if self.shelf.dragging_out || !self.island.shelf.dropping() {
            return DROPEFFECT_NONE;
        }
        let paths = match what {
            Carried::Files(paths) => paths,
            Carried::Online | Carried::Nothing => Vec::new(),
        };
        // Let go on a name: sent there, and not kept on the shelf.
        if !paths.is_empty()
            && let Some(Ask::SendTo(to)) = self.shelf_aim(at)
        {
            self.island.shelf.set_dropping(false);
            self.shelf.drag_since = None;
            self.shelf.turn_since = None;
            let sent = self.shelf_send(paths, &to);
            self.shelf_sync();
            self.tracking = false;
            self.leave_later();
            return if sent {
                DROPEFFECT_COPY
            } else {
                DROPEFFECT_NONE
            };
        }
        let uris: Vec<String> = paths.iter().map(|path| uri_from_path(path)).collect();
        self.island.shelf.set_dragged(uris.clone());
        let over = self.island.state == State::Open;
        let landed = over && self.island.shelf.refusal().is_none();
        if landed {
            {
                let (mut light, now) = self.island.shelf.light();
                light.release(now);
            }
            self.island.shelf.flash_landed();
            let now = rules_now_ms();
            for (uri, path) in uris.iter().zip(&paths) {
                self.shelf.shelf.add(ShelfItem {
                    uri: uri.clone(),
                    name: file_name(path).to_owned(),
                    added_at_ms: now,
                });
            }
            self.shelf.save();
        }
        self.island.shelf.set_dropping(false);
        self.shelf.drag_since = None;
        self.shelf_sync();
        // The pointer is on it: it stays open, and closes as usual once the pointer leaves.
        self.tracking = false;
        self.leave_later();
        if landed {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        }
    }

    /// A drag that left the island: ended elsewhere (its button let go), or gone far off (DRAG_AWAY); else looked
    /// at again in a moment.
    fn shelf_watch(&mut self) {
        if !self.island.shelf.dropping() {
            return;
        }
        let held = unsafe {
            (GetAsyncKeyState(i32::from(VK_LBUTTON.0)) as u16 & 0x8000 != 0)
                || (GetAsyncKeyState(i32::from(VK_RBUTTON.0)) as u16 & 0x8000 != 0)
        };
        if !held {
            self.island.shelf.set_dropping(false);
            self.shelf.drag_since = None;
            self.shelf_redraw();
            self.leave_later();
            return;
        }
        if self.shelf_distance() > DRAG_AWAY * self.scale() {
            self.island.shelf.set_dropping(false);
            self.shelf.drag_since = None;
            if !self.pointer_on_island() {
                self.island
                    .go(&self.graphics, State::Closed, &self.settings);
                self.follow_ticks();
            }
            self.shelf_redraw();
            return;
        }
        unsafe {
            SetTimer(Some(self.island.hwnd), WATCH, WATCH_MS, None);
        }
    }

    /// How far the pointer is from the island's shape, in pixels.
    fn shelf_distance(&self) -> f64 {
        unsafe {
            let mut at = POINT::default();
            if GetCursorPos(&mut at).is_err() {
                return 0.0;
            }
            let at = self.island.screen_to_inner(at);
            let Some(shape) = self.island.shape_box() else {
                return 0.0;
            };
            let dx = (shape.left - at.x).max(0).max(at.x - shape.right);
            let dy = (shape.top - at.y).max(0).max(at.y - shape.bottom);
            f64::from(dx).hypot(f64::from(dy))
        }
    }
}

const OUT_OF_REACH: &str = "This file cannot be reached now";

/// Whether the file is gone for good: not merely out of reach, its drive unplugged or its share offline.
fn is_gone(path: &Path) -> bool {
    !path.exists() && path.ancestors().last().is_some_and(Path::exists)
}

/// The time now in epoch milliseconds, as the shelf dates its files.
fn rules_now_ms() -> i64 {
    super::island::now_ms()
}

/// How a save into Downloads went, as an alert (alerts.js's `savedToDownloads`, `saveFailed`).
fn saved_alert(result: Saved) -> Alert {
    match result {
        Ok(target) => {
            let name = target
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            Alert {
                key: "shelf-saved",
                motion: Some(crate::motion::IconMotion::Bounce),
                lead: Lead::Icon("isle-save-symbolic"),
                title: "Saved to Downloads".into(),
                subtitle: name,
                tone: Some(crate::look::GREEN),
                action: Some((
                    "Show",
                    Action::Shelf(Ask::Show(target.to_string_lossy().into_owned())),
                )),
                millis: ALERT_MS,
                page: None,
                trail: crate::win::osd::Trail::None,
                ..Default::default()
            }
        }
        Err(why) => Alert {
            key: "shelf-saved",
            lead: Lead::Icon("isle-warning-symbolic"),
            title: "Couldn\u{2019}t save to Downloads".into(),
            subtitle: why,
            tone: Some(crate::look::RED),
            action: None,
            millis: ALERT_MS,
            page: None,
            trail: crate::win::osd::Trail::None,
            ..Default::default()
        },
    }
}

#[cfg(test)]
pub(super) mod tests {
    use windows::Win32::Foundation::POINTL;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
    };

    use super::*;

    /// The app's own loop, for `ms`.
    pub(in crate::win) fn run_for(ms: u64) {
        let until = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < until {
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            with_app(|app| {
                if app.island.moving() || app.island.animating() {
                    app.frame_all();
                }
            });
            std::thread::sleep(Duration::from_millis(8));
        }
    }

    /// Where on the screen the open island asks for what `wanted` picks.
    pub(in crate::win) fn find(mut wanted: impl FnMut(&Action) -> bool) -> Option<POINTL> {
        with_app(|app| {
            let shape = app.island.shape_box()?;
            for y in (shape.top..shape.bottom).step_by(4) {
                for x in (shape.left..shape.right).step_by(4) {
                    if app.island.hit(x, y).is_some_and(|action| wanted(&action)) {
                        let mut at = app.island.outer(POINT { x, y });
                        unsafe {
                            let _ = ClientToScreen(app.island.hwnd, &mut at);
                        }
                        return Some(POINTL { x: at.x, y: at.y });
                    }
                }
            }
            None
        })?
    }

    fn olga(action: &Action) -> bool {
        *action == Action::Shelf(Ask::SendTo(To::Person("u2".into())))
    }

    /// Windows' own calls of a drag of `path` onto the island: held over it for `held` ms, then over what `on` picks
    /// (else beside every name), and let go. What Windows is told.
    fn drop_on(path: &Path, held: u64, on: Option<fn(&Action) -> bool>) -> DROPEFFECT {
        let none = MODIFIERKEYS_FLAGS(0);
        let data = os::shell_data(&path.to_string_lossy()).unwrap();
        let (target, beside) = with_app(|app| {
            let shape = app.island.shape_box().unwrap();
            let mut at = app.island.outer(POINT {
                x: (shape.left + shape.right) / 2,
                y: shape.top + 2,
            });
            unsafe {
                let _ = ClientToScreen(app.island.hwnd, &mut at);
            }
            (
                app.shelf._target.clone().unwrap(),
                POINTL { x: at.x, y: at.y },
            )
        })
        .unwrap();
        let mut effect = DROPEFFECT_COPY;
        unsafe {
            target.DragEnter(&data, none, beside, &mut effect).unwrap();
            let until = Instant::now() + Duration::from_millis(held);
            while Instant::now() < until {
                run_for(40);
                target.DragOver(none, beside, &mut effect).unwrap();
            }
            let at = on.map_or(beside, |on| find(on).expect("no such name on the island"));
            effect = DROPEFFECT_COPY;
            target.DragOver(none, at, &mut effect).unwrap();
            run_for(200);
            effect = DROPEFFECT_COPY;
            target.Drop(&data, none, at, &mut effect).unwrap();
        }
        run_for(1500);
        effect
    }

    /// Explorer's own data for several files at once, as a selection dragged out of a folder.
    fn many(paths: &[PathBuf]) -> IDataObject {
        use windows::Win32::UI::Shell::{
            BHID_DataObject, ILFree, SHCreateShellItemArrayFromIDLists, SHParseDisplayName,
        };
        unsafe {
            let mut all = Vec::new();
            for path in paths {
                let mut id = std::ptr::null_mut();
                let name = windows::core::HSTRING::from(path.as_os_str());
                SHParseDisplayName(&name, None, &mut id, 0, None).unwrap();
                all.push(id.cast_const());
            }
            let items = SHCreateShellItemArrayFromIDLists(&all).unwrap();
            for id in all {
                ILFree(Some(id));
            }
            items.BindToHandler(None, &BHID_DataObject).unwrap()
        }
    }

    /// The body of `side_tests::the_shelf_takes_and_gives_files`.
    pub(in crate::win) fn files_come_and_go(started: fn(&str) -> PathBuf) {
        use windows::Win32::UI::Shell::{BHID_SFUIObject, IShellItem, SHCreateItemFromParsingName};
        const NONE: MODIFIERKEYS_FLAGS = MODIFIERKEYS_FLAGS(0);

        let files = PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap())
            .join("files")
            .components()
            .collect::<PathBuf>();
        let _ = std::fs::remove_dir_all(&files);
        std::fs::create_dir_all(files.join("out")).unwrap();
        let make = |name: &str| {
            let path = files.join(name);
            std::fs::write(&path, name).unwrap();
            path
        };
        let long = format!("{}.txt", "Длинное имя ".repeat(6).trim());
        let first = [
            make("Договор № 5 — копия.txt"),
            make(&long),
            make("100% #1 [x] 🎧.txt"),
        ];
        let more: Vec<_> = (1..=4).map(|n| make(&format!("ещё {n}.txt"))).collect();
        // Larger than 4 GB, and no room taken for it on the disk.
        let big = make("большой.bin");
        let sparse = std::process::Command::new("fsutil")
            .args(["sparse", "setflag"])
            .arg(&big)
            .output()
            .unwrap();
        assert!(sparse.status.success());
        let file = std::fs::OpenOptions::new().write(true).open(&big).unwrap();
        file.set_len(5 << 30).unwrap();
        drop(file);
        let _ = std::fs::remove_file(super::super::paths::roaming().join("shelf.json"));

        started("top");
        run_for(800);
        let target = || with_app(|app| app.shelf._target.clone().unwrap()).unwrap();
        // The top of the island's middle, wherever it is now.
        let over = || {
            with_app(|app| {
                let shape = app.island.shape_box().unwrap();
                let (x, y) = ((shape.left + shape.right) / 2, shape.top + 2);
                let mut at = app.island.outer(POINT { x, y });
                unsafe {
                    let _ = ClientToScreen(app.island.hwnd, &mut at);
                }
                POINTL { x: at.x, y: at.y }
            })
            .unwrap()
        };
        let enter = |data: &IDataObject, ms: u64| {
            let mut effect = DROPEFFECT_COPY;
            unsafe { target().DragEnter(data, NONE, over(), &mut effect) }.unwrap();
            let until = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < until {
                run_for(40);
                effect = DROPEFFECT_COPY;
                unsafe { target().DragOver(NONE, over(), &mut effect) }.unwrap();
            }
            effect
        };
        let let_go = |data: &IDataObject| {
            let mut effect = DROPEFFECT_COPY;
            unsafe { target().Drop(data, NONE, over(), &mut effect) }.unwrap();
            run_for(300);
            effect
        };
        let state = || with_app(|app| (app.island.state, app.island.page())).unwrap();
        let sorted = |mut names: Vec<String>| {
            names.sort();
            names
        };
        let name = |path: &PathBuf| path.file_name().unwrap().to_string_lossy().into_owned();
        let three_names = sorted(first.iter().map(name).collect());

        // Given up: nothing kept, and the island is let go of.
        let three = many(&first);
        assert_eq!(enter(&three, 900), DROPEFFECT_COPY);
        assert_eq!(state(), (State::Open, Kind::Shelf));
        unsafe { target().DragLeave() }.unwrap();
        run_for(1500);
        assert!(kept().is_empty(), "{:?}", kept());
        assert!(!with_app(|app| app.island.shelf.dropping()).unwrap());

        // From another page: it turns to the Shelf and stays there, an alert or not, as long as they are held.
        with_app(|app| app.open_on(Kind::Mixer));
        run_for(900);
        assert_eq!(enter(&three, 700), DROPEFFECT_COPY);
        with_app(|app| {
            app.post(Alert {
                key: "test",
                title: "Проба".into(),
                millis: 1_000,
                ..Default::default()
            });
        });
        run_for(600);
        assert_eq!(state(), (State::Open, Kind::Shelf), "while held");
        assert_eq!(let_go(&three), DROPEFFECT_COPY);
        assert_eq!(sorted(kept()), three_names);
        // The same again: no second of any.
        enter(&three, 300);
        assert_eq!(let_go(&three), DROPEFFECT_COPY);
        assert_eq!(sorted(kept()), three_names);
        let before = kept();
        // More than there is room for: none of them, and Windows is told so.
        let four = many(&more);
        assert_eq!(enter(&four, 500), DROPEFFECT_NONE);
        assert_eq!(let_go(&four), DROPEFFECT_NONE);
        assert_eq!(kept(), before);
        // A large one at once.
        let large = many(std::slice::from_ref(&big));
        enter(&large, 300);
        let began = Instant::now();
        assert_eq!(let_go(&large), DROPEFFECT_COPY);
        assert!(began.elapsed() < Duration::from_millis(1500));
        assert_eq!(kept()[0], "большой.bin");
        picture("shelf-added", with_app(|app| app.island.hwnd).unwrap());

        // Pressed and pulled: the one under the pointer is what goes. (Once it has closed after the drop, this
        // computer's own pointer being elsewhere.)
        run_for(1500);
        with_app(|app| app.open_on(Kind::Shelf));
        run_for(900);
        let uri = uri_from_path(&first[0].to_string_lossy());
        let tile = with_app(|app| {
            let shape = app.island.shape_box().unwrap();
            let wanted = Some(Action::Shelf(Ask::Copy(uri.clone())));
            (shape.top..shape.bottom)
                .step_by(4)
                .flat_map(|y| (shape.left..shape.right).step_by(4).map(move |x| (x, y)))
                .find(|&(x, y)| app.island.hit(x, y) == wanted)
        });
        let (x, y) = tile.unwrap().unwrap_or_else(|| {
            let mut all = Vec::new();
            find(|action| {
                let words = format!("{action:?}");
                if !all.contains(&words) {
                    all.push(words);
                }
                false
            });
            panic!("no tile, {:?} {all:?}", state())
        });
        let pulled = with_app(|app| {
            app.shelf_press(x, y);
            assert!(!app.shelf_drags(x + 1, y), "a click's own tremble");
            assert!(app.shelf_drags(x + 40, y));
            app.shelf.drag_path.take()
        });
        let pulled = pulled.flatten().expect("its path");
        assert_eq!(Path::new(&pulled), first[0]);

        picture("shelf-files", with_app(|app| app.island.hwnd).unwrap());
        // Into a folder as Explorer's own takes it, and with Ctrl held, it is a copy; with Shift, which asks
        // to move it, Explorer takes nothing, a copy alone being offered.
        let folder: IShellItem = unsafe {
            let name = windows::core::HSTRING::from(files.join("out").as_os_str());
            SHCreateItemFromParsingName(&name, None).unwrap()
        };
        let folder: IDropTarget = unsafe { folder.BindToHandler(None, &BHID_SFUIObject) }.unwrap();
        for (path, held) in [(&first[0], 0x1), (&first[2], 0x5), (&first[2], 0x9)] {
            let data = os::shell_data(&path.to_string_lossy()).unwrap();
            let (at, held) = (POINTL::default(), MODIFIERKEYS_FLAGS(held));
            let mut effect = DROPEFFECT_COPY;
            unsafe {
                folder.DragEnter(&data, held, at, &mut effect).unwrap();
                effect = DROPEFFECT_COPY;
                folder.DragOver(held, at, &mut effect).unwrap();
                // As Windows' own drag ends then.
                if effect == DROPEFFECT_NONE {
                    assert_eq!(held, MODIFIERKEYS_FLAGS(0x5));
                    folder.DragLeave().unwrap();
                    assert!(path.exists());
                    continue;
                }
                assert_eq!(effect, DROPEFFECT_COPY);
                folder.Drop(&data, held, at, &mut effect).unwrap();
            }
            let copy = files.join("out").join(path.file_name().unwrap());
            for _ in 0..40 {
                if copy.exists() {
                    break;
                }
                run_for(100);
            }
            run_for(300);
            let words = Some(name(path));
            assert_eq!(std::fs::read_to_string(&copy).ok(), words);
            assert_eq!(std::fs::read_to_string(path).ok(), words, "moved");
        }

        // Started again: as it was. One deleted meanwhile is gone from it, the others stay.
        let before = kept();
        let again = || {
            with_app(App::finish);
            super::super::APP.with(|slot| slot.borrow_mut().take());
            run_for(600);
            started("top");
            run_for(800);
        };
        again();
        assert_eq!(kept(), before);
        std::fs::remove_file(&first[1]).unwrap();
        again();
        with_app(|app| app.open_on(Kind::Shelf));
        run_for(1500);
        let left: Vec<_> = before.into_iter().filter(|name| *name != long).collect();
        assert_eq!(kept(), left);
        // Taken off the Shelf, a file is still where it was.
        with_app(|app| app.shelf_ask(Ask::Remove(uri)));
        assert_eq!(kept().len(), left.len() - 1);
        assert!(first[0].exists() && big.exists());

        with_app(App::finish);
        super::super::APP.with(|slot| slot.borrow_mut().take());
        run_for(600);
        std::fs::remove_dir_all(&files).unwrap();
    }

    /// A large file the Shelf keeps itself, saved into Downloads (a folder of this test's) by presses, with the
    /// island at `edge`: how far it is, stopped, and then to its end.
    pub(in crate::win) fn a_save_is_seen_and_stopped(edge: &str, started: fn(&str) -> PathBuf) {
        use crate::win::PRETEND;
        use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE};
        started(edge);
        run_for(800);
        let to = PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap()).join("downloads");
        let _ = std::fs::remove_dir_all(&to);
        *os::TEST_DOWNLOADS.lock().unwrap() = Some(to.clone());
        let in_it = || std::fs::read_dir(&to).map_or(0, Iterator::count);
        let own = with_app(|app| app.shelf.own_dir.clone()).unwrap();
        std::fs::create_dir_all(&own).unwrap();
        let mine = own.join("Видео.bin");
        // Large, and no room taken for it on the disk.
        std::fs::write(&mine, "x").unwrap();
        let sparse = std::process::Command::new("fsutil")
            .args(["sparse", "setflag"])
            .arg(&mine)
            .output()
            .unwrap();
        assert!(sparse.status.success());
        let set = |size: u64| {
            let file = std::fs::OpenOptions::new().write(true).open(&mine).unwrap();
            file.set_len(size).unwrap();
        };
        set(4 << 30);
        put(&mine);
        let uri = uri_from_path(&mine.to_string_lossy());

        let place = |wanted: &Ask| {
            find(|action| matches!(action, Action::Shelf(ask) if ask == wanted))
                .map(|at| (at.x, at.y))
        };
        let send = |message: u32, at: (i32, i32), held: usize| {
            PRETEND.with(|cursor| cursor.set(Some(at)));
            with_app(|app| {
                let mut to = POINT { x: at.0, y: at.1 };
                unsafe {
                    let _ = windows::Win32::Graphics::Gdi::ScreenToClient(app.island.hwnd, &mut to);
                    let place = LPARAM((((to.y & 0xFFFF) << 16) | (to.x & 0xFFFF)) as isize);
                    PostMessageW(Some(app.island.hwnd), message, WPARAM(held), place).unwrap();
                }
            });
            run_for(40);
        };
        let press = |at: (i32, i32)| {
            let at = (at.0 + 4, at.1 + 4);
            send(WM_MOUSEMOVE, at, 0);
            send(WM_LBUTTONDOWN, at, 1);
            send(WM_LBUTTONUP, at, 0);
        };
        with_app(|app| {
            app.shelf_sync();
            app.open_on(Kind::Shelf);
            app.shelf_ask(Ask::Tab(Tab::Files));
        });
        // The pointer, made up, rests on the file: ↓ comes, as it does under a hand.
        run_for(900);
        let tile = place(&Ask::Copy(uri.clone())).expect("its tile");
        let save = || {
            (0..10)
                .find_map(|_| {
                    send(WM_MOUSEMOVE, (tile.0 + 20, tile.1 + 20), 0);
                    run_for(200);
                    place(&Ask::Save(uri.clone()))
                })
                .expect("its arrow")
        };
        let stop = || place(&Ask::StopSaving(uri.clone()));
        press(save());
        let button = (0..40).find_map(|_| {
            run_for(50);
            stop()
        });
        let button = button.expect("no way to stop it");
        picture(
            &format!("shelf-saving-{edge}"),
            with_app(|app| app.island.hwnd).unwrap(),
        );
        assert_eq!(in_it(), 1);
        press(button);
        run_for(900);
        assert!(stop().is_none(), "{edge}");
        assert_eq!(in_it(), 0, "{edge}: a part was left");
        assert!(mine.exists());
        assert!(with_app(|app| app.shelf.waiting.is_empty()).unwrap());
        assert_eq!(
            with_app(|app| app.island.state),
            Some(State::Open),
            "{edge}"
        );

        set(20 << 20);
        press(save());
        for _ in 0..40 {
            if to.join("Видео.bin").exists() {
                break;
            }
            run_for(50);
        }
        run_for(200);
        let saved = std::fs::metadata(to.join("Видео.bin")).unwrap();
        assert_eq!((saved.len(), in_it()), (20 << 20, 1), "{edge}");
        assert!(with_app(|app| app.shelf.saving.is_empty()).unwrap());
        with_app(|app| app.shelf_ask(Ask::Remove(uri)));
        assert!(!mine.exists());

        PRETEND.with(|cursor| cursor.set(None));
        *os::TEST_DOWNLOADS.lock().unwrap() = None;
        with_app(App::finish);
        super::super::APP.with(|slot| slot.borrow_mut().take());
        run_for(600);
        std::fs::remove_dir_all(&to).unwrap();
    }

    /// The island on every display, at `edge`: the pointer on a copy brings it there and opens it, its tabs are pressed,
    /// and it goes back once left; files dragged onto a copy bring it there too, and land on the Shelf once.
    pub(in crate::win) fn works_on_every_display(edge: &str, started: fn(&str) -> PathBuf) {
        use crate::win::{PRETEND, WM_MOUSELEAVE};
        use windows::Win32::Graphics::Gdi::{
            ClientToScreen, GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO,
            MonitorFromWindow, ScreenToClient,
        };
        use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE};
        const NONE: MODIFIERKEYS_FLAGS = MODIFIERKEYS_FLAGS(0);
        let _ = std::fs::remove_file(super::super::paths::roaming().join("shelf.json"));
        started(edge);
        PRETEND.with(|cursor| cursor.set(Some((-30_000, -30_000))));
        with_app(|app| {
            let next = crate::settings::Settings {
                island_monitor: crate::settings::Monitor::All,
                open_on_hover: true,
                ..app.settings.clone()
            };
            app.adopt(next);
        });
        run_for(1200);
        let all = with_app(|app| app.copies.len()).unwrap();
        assert!(all >= 2, "one display alone: {all}");

        let here = || {
            with_app(|app| unsafe { MonitorFromWindow(app.island.hwnd, MONITOR_DEFAULTTONEAREST) })
                .unwrap()
        };
        let state = || with_app(|app| app.island.state).unwrap();
        // The middle of a shown copy's shape, its window and its display.
        let copy = || {
            with_app(|app| {
                let copy = app.copies.iter().find(|copy| !copy.island.hidden).unwrap();
                let shape = copy.island.shape_box().unwrap();
                let mut at = copy.island.outer(POINT {
                    x: i32::midpoint(shape.left, shape.right),
                    y: i32::midpoint(shape.top, shape.bottom),
                });
                unsafe {
                    let _ = ClientToScreen(copy.island.hwnd, &mut at);
                }
                (copy.island.hwnd, copy.monitor, (at.x, at.y))
            })
            .unwrap()
        };
        let send = |hwnd: HWND, message: u32, at: (i32, i32), held: usize| {
            PRETEND.with(|cursor| cursor.set(Some(at)));
            let mut to = POINT { x: at.0, y: at.1 };
            unsafe {
                let _ = ScreenToClient(hwnd, &mut to);
                let place = LPARAM((((to.y & 0xFFFF) << 16) | (to.x & 0xFFFF)) as isize);
                PostMessageW(Some(hwnd), message, WPARAM(held), place).unwrap();
            }
            run_for(60);
        };
        let window = || with_app(|app| app.island.hwnd).unwrap();
        let bounds = |monitor: HMONITOR| {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            unsafe {
                assert!(GetMonitorInfoW(monitor, &mut info).as_bool());
            }
            info.rcMonitor
        };
        let away = || {
            send(window(), WM_MOUSELEAVE, (-30_000, -30_000), 0);
            run_for(2000);
            assert_eq!(state(), State::Closed, "{edge}: left open");
        };

        let home = here();
        // By the pointer.
        let (hwnd, there, at) = copy();
        assert_ne!(there, home);
        send(hwnd, WM_MOUSEMOVE, at, 0);
        run_for(1500);
        assert_eq!(here(), there, "{edge}: it did not come");
        assert_eq!(state(), State::Open, "{edge}");
        with_app(|app| app.island.assert_targets_within(edge));
        for kind in [Kind::Shelf, Kind::Mixer, Kind::Notifications, Kind::Home] {
            let tab = find(|action| matches!(action, Action::Tab(one) if *one == kind)).unwrap();
            let (x, y) = (tab.x + 8, tab.y + 8);
            let screen = bounds(there);
            assert!((screen.left..screen.right).contains(&x), "{edge}: {x}");
            assert!((screen.top..screen.bottom).contains(&y), "{edge}: {y}");
            send(window(), WM_MOUSEMOVE, (x, y), 0);
            send(window(), WM_LBUTTONDOWN, (x, y), 1);
            send(window(), WM_LBUTTONUP, (x, y), 0);
            run_for(500);
            assert_eq!(with_app(|app| app.island.page()), Some(kind), "{edge}");
            assert_eq!(state(), State::Open, "{edge}");
        }
        picture(&format!("display2-{edge}"), window());
        away();
        // (Where the window in use is now: whoever works here may have changed it.)
        let home = here();
        assert!(with_app(|app| !app.pointed).unwrap(), "{edge}: stays there");

        // By files.
        let files = PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap())
            .join("files")
            .components()
            .collect::<PathBuf>();
        std::fs::create_dir_all(&files).unwrap();
        let three = ["раз.txt", "два.txt", "три.txt"].map(|name| {
            std::fs::write(files.join(name), name).unwrap();
            files.join(name)
        });
        let data = many(&three);
        let (hwnd, there, at) = copy();
        assert_ne!(there, home);
        PRETEND.with(|cursor| cursor.set(Some(at)));
        let point = POINTL { x: at.0, y: at.1 };
        let target = with_app(|app| {
            let copy = app.copies.iter().find(|copy| copy.island.hwnd == hwnd);
            copy.unwrap().target.clone().expect("takes no drops")
        });
        let target = target.unwrap();
        let mut effect = DROPEFFECT_COPY;
        unsafe { target.DragEnter(&data, NONE, point, &mut effect) }.unwrap();
        // The copy is gone from under the pointer: Windows turns to the island there.
        assert_eq!(here(), there, "{edge}: it did not come for files");
        assert!(
            with_app(|app| app
                .copies
                .iter()
                .all(|c| c.island.hwnd != hwnd || c.island.hidden))
            .unwrap()
        );
        unsafe { target.DragLeave() }.unwrap();
        let island = with_app(|app| app.shelf._target.clone().unwrap()).unwrap();
        unsafe { island.DragEnter(&data, NONE, point, &mut effect) }.unwrap();
        run_for(700);
        effect = DROPEFFECT_COPY;
        unsafe { island.DragOver(NONE, point, &mut effect) }.unwrap();
        assert_eq!(effect, DROPEFFECT_COPY, "{edge}: refused");
        assert_eq!(state(), State::Open);
        unsafe { island.Drop(&data, NONE, point, &mut effect) }.unwrap();
        assert_eq!(kept().len(), 3, "{edge}");
        run_for(300);
        away();
        assert!(three.iter().all(|path| path.exists()));

        // Onto a copy, and given up before the island hears of it: it closes.
        let (hwnd, _, at) = copy();
        PRETEND.with(|cursor| cursor.set(Some((-30_000, -30_000))));
        let point = POINTL { x: at.0, y: at.1 };
        let target = with_app(|app| {
            let copy = app.copies.iter().find(|copy| copy.island.hwnd == hwnd);
            copy.unwrap().target.clone().unwrap()
        });
        unsafe { target.unwrap().DragEnter(&data, NONE, point, &mut effect) }.unwrap();
        run_for(2500);
        assert_eq!(
            state(),
            State::Closed,
            "{edge}: left open by a drag given up"
        );
        assert_eq!(kept().len(), 3, "{edge}");

        PRETEND.with(|cursor| cursor.set(None));
        with_app(App::finish);
        super::super::APP.with(|slot| slot.borrow_mut().take());
        run_for(600);
        std::fs::remove_dir_all(&files).unwrap();
    }

    fn offered() -> Vec<String> {
        with_app(|app| {
            let files = &app.planner_now().unwrap().files;
            files
                .items
                .iter()
                .filter(|item| !item.incoming && item.person == "u2")
                .map(|item| item.name.clone())
                .collect()
        })
        .unwrap()
    }

    /// `path` put on the Shelf, as a drop does.
    pub(in crate::win) fn put(path: &Path) {
        with_app(|app| {
            app.shelf.shelf.add(ShelfItem {
                uri: uri_from_path(&path.to_string_lossy()),
                name: file_name(&path.to_string_lossy()).to_owned(),
                added_at_ms: rules_now_ms(),
            });
            app.shelf.save();
        });
    }

    pub(in crate::win) fn kept() -> Vec<String> {
        with_app(|app| {
            let items = app.shelf.shelf.items();
            items.iter().map(|item| item.name.clone()).collect()
        })
        .unwrap()
    }

    #[test]
    fn a_file_out_of_reach_stays_on_the_shelf() {
        let dir = std::env::temp_dir();
        assert!(is_gone(&dir.join("ondaero no such file.txt")));
        assert!(!is_gone(&dir));
        // No drive of that letter here, as with a stick unplugged.
        let free = (b'D'..=b'Z').map(|letter| format!("{}:\\", letter as char));
        let free = free.rev().find(|drive| !Path::new(drive).exists());
        assert!(!is_gone(&Path::new(&free.unwrap()).join("файл.txt")));
    }

    /// The whole app against a test hub (as `tasks_hub`'s test), its data in `ONDAERO_TEST_HOME`: nothing of the
    /// person's own is read or written, and their pointer is not moved.
    #[test]
    #[ignore = "needs a desktop and a test hub: ONDAERO_TEST_HOME, ONDAERO_TEST_CLOUD, ONDAERO_TEST_TOKEN"]
    fn a_file_let_go_on_a_person_is_offered_to_them() {
        let home = PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap());
        let dir = super::super::paths::roaming();
        assert!(dir.starts_with(&home));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            r#"{"language": "russian", "check_updates": false}"#,
        )
        .unwrap();
        let cloud = std::env::var("ONDAERO_TEST_CLOUD").unwrap();
        let cloud = crate::cloud::Endpoint::parse(&cloud).unwrap();
        cloud.hub("", "", "").save(&dir).unwrap();
        let token = std::env::var("ONDAERO_TEST_TOKEN").unwrap();
        assert!(super::super::secret::keep(&dir, &token));
        let file = |name: &str| {
            let path = home.join(name);
            std::fs::write(&path, name).unwrap();
            path
        };
        unsafe {
            super::super::RoInitialize(super::super::RO_INIT_SINGLETHREADED).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let app = super::super::start().unwrap();
            super::super::APP.with(|slot| *slot.borrow_mut() = Some(app));
        }
        let people = || {
            with_app(|app| app.shelf_peers())
                .unwrap()
                .iter()
                .any(|peer| peer.to == To::Person("u2".into()))
        };
        for _ in 0..50 {
            if people() {
                break;
            }
            run_for(200);
        }
        assert!(people(), "the hub told of no one");

        // What an earlier run left at the hub.
        let before = offered().len();

        // Thrown at the island, or let go beside the names: on the shelf, sent to no one.
        assert_eq!(drop_on(&file("quick.txt"), 0, None), DROPEFFECT_COPY);
        assert_eq!(drop_on(&file("beside.txt"), 1200, None), DROPEFFECT_COPY);
        assert_eq!(kept(), ["beside.txt", "quick.txt"]);
        assert_eq!(offered().len(), before);
        // On a person: offered to them, and not kept.
        assert_eq!(
            drop_on(&file("План.txt"), 1200, Some(olga)),
            DROPEFFECT_COPY
        );
        assert_eq!(offered().len(), before + 1);
        assert_eq!(offered()[0], "План.txt");
        assert_eq!(kept().len(), 2);
        // A folder is not sent.
        let folder = home.join("folder");
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(drop_on(&folder, 1200, Some(olga)), DROPEFFECT_NONE);
        assert_eq!(offered().len(), before + 1);
        // A full shelf takes no more, and a person still does.
        for name in ["3.txt", "4.txt", "5.txt", "6.txt"] {
            assert_eq!(drop_on(&file(name), 0, None), DROPEFFECT_COPY);
        }
        assert_eq!(drop_on(&file("7.txt"), 1200, None), DROPEFFECT_NONE);
        assert_eq!(kept().len(), 6);
        assert_eq!(drop_on(&file("8.txt"), 1200, Some(olga)), DROPEFFECT_COPY);
        assert_eq!(offered().len(), before + 2);
        // The send button on a file already there.
        let uri = uri_from_path(&home.join("beside.txt").to_string_lossy());
        with_app(|app| {
            app.shelf_ask(Ask::Send(uri));
            app.shelf_ask(Ask::SendTo(To::Person("u2".into())));
        });
        run_for(1500);
        assert_eq!(offered().len(), before + 3);
        with_app(super::super::App::finish);
        super::super::APP.with(|slot| slot.borrow_mut().take());
    }

    /// The whole app's island at each edge of the main display, its data in `ONDAERO_TEST_HOME`; the pointer is not
    /// moved. With `ONDAERO_TEST_SHOTS`, pictures of it are asked for (`picture`).
    #[test]
    #[ignore = "needs a desktop nobody is using meanwhile: ONDAERO_TEST_HOME"]
    fn the_island_works_at_every_edge() {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Gdi::GetWindowRgnBox;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowRect, IsWindowVisible, PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP,
            WM_MOUSEMOVE,
        };

        use crate::settings::{EDGES, Edge};

        let home = PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap());
        let dir = super::super::paths::roaming();
        assert!(dir.starts_with(&home));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            r#"{"language": "russian", "check_updates": false, "voice_assistant": false,
                "hide_in_fullscreen": false, "open_on_hover": false, "new_song_alert": false, "alert_power": false, "alert_bluetooth": false,
                "alert_bluetooth_battery": false, "alert_network": false, "alert_caps_lock": false,
                "replace_osd": false, "notifications_muted": true, "agent_alerts_claude": false,
                "agent_alerts_codex": false, "event_alerts": false}"#,
        )
        .unwrap();
        unsafe {
            super::super::RoInitialize(super::super::RO_INIT_SINGLETHREADED).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let app = super::super::start().unwrap();
            super::super::APP.with(|slot| *slot.borrow_mut() = Some(app));
        }
        // What of the island's window takes the pointer, on the screen.
        let on_screen = || {
            // (At rest: while it springs, as for an alert of this computer's own, the region is wider than it.)
            for _ in 0..50 {
                if !with_app(|app| app.island.moving()).unwrap() {
                    break;
                }
                run_for(100);
            }
            with_app(|app| {
                let (mut window, mut region) = (RECT::default(), RECT::default());
                unsafe {
                    GetWindowRect(app.island.hwnd, &mut window).unwrap();
                    GetWindowRgnBox(app.island.hwnd, &mut region);
                }
                (
                    [
                        window.left + region.left,
                        window.top + region.top,
                        window.left + region.right,
                        window.top + region.bottom,
                    ],
                    app.island.display,
                )
            })
            .unwrap()
        };
        // Closed and at rest, whatever this computer tells of meanwhile, or its own pointer opened.
        let close = || {
            for _ in 0..40 {
                with_app(|app| {
                    if app.island.state != State::Closed {
                        app.island.go(&app.graphics, State::Closed, &app.settings);
                    }
                });
                run_for(500);
                if with_app(|app| app.island.state == State::Closed && !app.island.moving())
                    .unwrap()
                {
                    return;
                }
            }
            panic!("not closed: {:?}", with_app(|app| app.island.state));
        };
        let shot = |name: &str| picture(name, with_app(|app| app.island.hwnd).unwrap());
        let near = |edge: Edge, at: [i32; 4], display: RECT, most: i32| {
            let (off, along, middle) = match edge {
                Edge::Top => (
                    at[1] - display.top,
                    at[0] + at[2],
                    display.left + display.right,
                ),
                Edge::Left => (at[0] - display.left, 0, 0),
                Edge::Right => (display.right - at[2], 0, 0),
                // Above the taskbar.
                Edge::Bottom => (
                    display.bottom - at[3],
                    at[0] + at[2],
                    display.left + display.right,
                ),
            };
            let hidden = with_app(|app| app.island.hidden);
            assert!(
                (-2..=most).contains(&off),
                "{edge:?} {at:?} off by {off}, hidden {hidden:?}"
            );
            assert!((along - middle).abs() <= 4, "{edge:?} {at:?}");
        };
        for edge in EDGES {
            with_app(|app| {
                let next = crate::settings::Settings {
                    island_edge: edge,
                    ..app.settings.clone()
                };
                app.adopt(next);
            });
            run_for(700);
            close();
            let (closed, display) = on_screen();
            near(edge, closed, display, 160);
            let (across, down) = (closed[2] - closed[0], closed[3] - closed[1]);
            match edge {
                Edge::Top | Edge::Bottom => assert!(across > down, "{edge:?} {closed:?}"),
                Edge::Left | Edge::Right => assert!(down > across, "{edge:?} {closed:?}"),
            }
            shot(&format!("{edge:?}-closed"));
            // (A press elsewhere on this computer closes it, as it should: opened again.)
            let mut open = closed;
            for _ in 0..5 {
                with_app(|app| app.open());
                run_for(1200);
                open = on_screen().0;
                if with_app(|app| app.island.state == State::Open).unwrap() {
                    break;
                }
                eprintln!("{edge:?}: closed again by this computer");
            }
            assert_eq!(
                with_app(|app| app.island.state),
                Some(State::Open),
                "{edge:?}"
            );
            near(edge, open, display, 160);
            assert!(open[3] - open[1] > closed[3] - closed[1]);
            assert!(open[0] >= display.left - 2 && open[2] <= display.right + 2);
            assert!(open[1] >= display.top - 2 && open[3] <= display.bottom + 2);
            shot(&format!("{edge:?}-open"));
            // A click lands on what is under it: the Shelf's tab, pressed where it is on the screen.
            // (An alert of this computer's own may be in the tabs' place, or the island closed again, the pointer
            // being elsewhere: opened anew until the tab is there.)
            let mut tab = None;
            for _ in 0..20 {
                with_app(|app| {
                    if app.island.state != State::Open {
                        app.open();
                    }
                });
                run_for(500);
                tab = find(|action| matches!(action, Action::Tab(Kind::Shelf)));
                if tab.is_some() {
                    break;
                }
            }
            let tab = tab.unwrap_or_else(|| {
                panic!("{edge:?}: no tab, {:?}", with_app(|app| app.island.state))
            });
            with_app(|app| {
                let mut at = POINT { x: tab.x, y: tab.y };
                unsafe {
                    let _ = windows::Win32::Graphics::Gdi::ScreenToClient(app.island.hwnd, &mut at);
                    let place = LPARAM(((at.y << 16) | (at.x & 0xFFFF)) as isize);
                    for message in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
                        PostMessageW(Some(app.island.hwnd), message, WPARAM(0), place).unwrap();
                    }
                }
            });
            run_for(700);
            assert_eq!(with_app(|app| app.island.page()), Some(Kind::Shelf));
            close();
            // Hidden by auto-hide, a strip at the very edge is left to point at.
            // (This computer's own pointer on it brings it out, as it should: put away again.)
            let mut strip = open;
            for _ in 0..5 {
                with_app(|app| {
                    app.settings.auto_hide = crate::settings::AutoHide::Always;
                    app.island.tucked = true;
                    app.island.go(&app.graphics, State::Closed, &app.settings);
                });
                run_for(800);
                strip = on_screen().0;
                if with_app(|app| app.island.tucked).unwrap() {
                    break;
                }
                eprintln!("{edge:?}: brought out by {:?}", super::super::App::cursor());
            }
            near(edge, strip, display, 120);
            let thin = match edge {
                Edge::Top | Edge::Bottom => strip[3] - strip[1],
                Edge::Left | Edge::Right => strip[2] - strip[0],
            };
            assert!(
                thin <= 6,
                "{edge:?} {strip:?}, tucked {:?}, the real pointer at {:?}",
                with_app(|app| app.island.tucked),
                super::super::App::cursor()
            );
            with_app(|app| {
                app.settings.auto_hide = crate::settings::AutoHide::Off;
                app.island.tucked = false;
                app.island.go(&app.graphics, State::Closed, &app.settings);
            });
            run_for(800);
        }
        // Dragged by the mouse from each edge to the next, through the window's own messages (the pointer pretended).
        let display = on_screen().1;
        let mouse = |message: u32, at: (i32, i32)| {
            with_app(|app| {
                super::super::PRETEND.with(|cursor| cursor.set(Some(at)));
                let mut at = POINT { x: at.0, y: at.1 };
                unsafe {
                    let _ = windows::Win32::Graphics::Gdi::ScreenToClient(app.island.hwnd, &mut at);
                    let place = LPARAM(((at.y << 16) | (at.x & 0xFFFF)) as isize);
                    PostMessageW(Some(app.island.hwnd), message, WPARAM(0), place).unwrap();
                }
            });
            run_for(60);
        };
        let middle = (
            (display.left + display.right) / 2,
            (display.top + display.bottom) / 2,
        );
        for (edge, to) in [
            (Edge::Left, (display.left + 30, middle.1)),
            (Edge::Bottom, (middle.0, display.bottom - 60)),
            (Edge::Right, (display.right - 30, middle.1)),
            (Edge::Top, (middle.0, display.top + 20)),
        ] {
            close();
            let (at, _) = on_screen();
            let from = ((at[0] + at[2]) / 2, (at[1] + at[3]) / 2);
            mouse(WM_LBUTTONDOWN, from);
            for step in 1..=10 {
                let part = |a: i32, b: i32| a + (b - a) * step / 10;
                mouse(WM_MOUSEMOVE, (part(from.0, to.0), part(from.1, to.1)));
            }
            // Held, it is under the pointer.
            let (held, _) = on_screen();
            assert!(
                held[0] <= to.0 && to.0 <= held[2],
                "{edge:?} {held:?} {to:?}"
            );
            assert!(
                held[1] <= to.1 && to.1 <= held[3],
                "{edge:?} {held:?} {to:?}"
            );
            mouse(WM_LBUTTONUP, to);
            run_for(1200);
            assert_eq!(with_app(|app| app.settings.island_edge), Some(edge));
            assert!(with_app(|app| app.grab.is_none()).unwrap());
            near(edge, on_screen().0, display, 160);
        }
        super::super::PRETEND.with(|cursor| cursor.set(None));
        // Off: nothing of it on the screen, and back as it was.
        let seen =
            || with_app(|app| unsafe { IsWindowVisible(app.island.hwnd) }.as_bool()).unwrap();
        for on in [false, true] {
            with_app(|app| {
                let next = crate::settings::Settings {
                    island_on: on,
                    ..app.settings.clone()
                };
                app.adopt(next);
            });
            run_for(500);
            assert_eq!(seen(), on);
        }
        with_app(super::super::App::finish);
        super::super::APP.with(|slot| slot.borrow_mut().take());
    }

    /// Another person's words, from their offer on the island to the clipboard (which a test leaves alone) and the list
    /// of files; as `a_file_let_go_on_a_person_is_offered_to_them`, with the other's token in `ONDAERO_TEST_OTHER`.
    #[test]
    #[ignore = "needs a desktop and a test hub: ONDAERO_TEST_HOME, ONDAERO_TEST_CLOUD, ONDAERO_TEST_TOKEN, ONDAERO_TEST_OTHER"]
    fn words_from_a_person_come_to_the_clipboard() {
        use crate::win::{remote, secret, sync};

        let home = PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap());
        let dir = super::super::paths::roaming();
        assert!(dir.starts_with(&home));
        let cloud = std::env::var("ONDAERO_TEST_CLOUD").unwrap();
        let cloud = crate::cloud::Endpoint::parse(&cloud).unwrap();
        let other = home.join("other");
        for (dir, token) in [(&dir, "ONDAERO_TEST_TOKEN"), (&other, "ONDAERO_TEST_OTHER")] {
            std::fs::create_dir_all(dir).unwrap();
            cloud.hub("", "", "").save(dir).unwrap();
            assert!(secret::keep(dir, &std::env::var(token).unwrap()));
        }
        std::fs::write(
            dir.join("settings.json"),
            r#"{"language": "russian", "check_updates": false, "voice_assistant": false, "hide_in_fullscreen": false,
                "onboarding_done": true, "island_edge": "right", "agent_alerts_claude": false,
                "agent_alerts_codex": false, "alert_bluetooth": false,
                "alert_bluetooth_battery": false, "new_song_alert": false}"#,
        )
        .unwrap();
        unsafe {
            super::super::RoInitialize(super::super::RO_INIT_SINGLETHREADED).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let app = super::super::start().unwrap();
            super::super::APP.with(|slot| *slot.borrow_mut() = Some(app));
        }
        let wait = |what: &str, seen: &dyn Fn(&mut super::super::App) -> bool| {
            // (What the island tells of already may come first.)
            for _ in 0..200 {
                if with_app(|app| seen(app)).unwrap() {
                    return;
                }
                run_for(200);
            }
            panic!(
                "{what}: {:?}",
                with_app(|app| (
                    app.island.state,
                    app.island.alerts.shown.as_ref().map(|a| (
                        a.title.clone(),
                        a.id.clone(),
                        a.action.clone()
                    )),
                    app.planner_now()
                        .map(|b| (b.files.ready, b.files.items.clone())),
                ))
            );
        };
        wait("the hub told of no one", &|app| {
            !app.shelf_peers().is_empty()
        });
        run_for(1500);
        let words = "Адрес офиса: ул. Садовая, 5, второй этаж";
        let sent = sync::with_hub(&other, |host, port, pin, token| {
            Some(remote::offer_text(host, port, pin, token, "u1", words))
        })
        .unwrap()
        .unwrap();
        let id = sent["id"].as_str().unwrap().to_owned();
        let key = crate::people_files::key(&id);
        let offered = Action::PeopleText(key);
        wait("no alert of it", &|app| {
            app.island
                .alerts
                .shown
                .as_ref()
                .and_then(|alert| alert.action.as_ref())
                .is_some_and(|(_, action)| *action == offered)
        });
        run_for(700);
        picture("offer", with_app(|app| app.island.hwnd).unwrap());
        with_app(|app| app.act(Action::PeopleText(key)));
        wait("not taken", &|app| {
            app.planner_now()
                .is_some_and(|board| board.files.texts.get(&id).map(String::as_str) == Some(words))
        });
        run_for(900);
        picture("taken", with_app(|app| app.island.hwnd).unwrap());
        if std::env::var_os("ONDAERO_TEST_SHOTS").is_some() {
            with_app(|app| app.act(Action::PeopleFiles));
            run_for(2000);
            if let Some(hwnd) = with_app(|app| app.shell.as_ref().map(|s| s.hwnd)).unwrap() {
                picture("files", hwnd);
            }
        }
        with_app(super::super::App::finish);
        super::super::APP.with(|slot| slot.borrow_mut().take());
    }

    /// With `ONDAERO_TEST_SHOTS`, waits for a picture of `hwnd` (told of in `shot.txt`) to be taken.
    pub(in crate::win) fn picture(name: &str, hwnd: windows::Win32::Foundation::HWND) {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Gdi::GetWindowRgnBox;
        if std::env::var_os("ONDAERO_TEST_SHOTS").is_none() {
            return;
        }
        let (mut window, mut region) = (RECT::default(), RECT::default());
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut window).unwrap();
            if GetWindowRgnBox(hwnd, &mut region).0 == 0 {
                region.right = window.right - window.left;
                region.bottom = window.bottom - window.top;
            }
        }
        let file = PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap()).join("shot.txt");
        // The window itself is to be pictured (PrintWindow), not the screen: what else is there is the person's own.
        let place = format!(
            "{name} {} {} {} {} {} {} {}",
            hwnd.0 as isize,
            window.right - window.left,
            window.bottom - window.top,
            region.left,
            region.top,
            region.right,
            region.bottom
        );
        std::fs::write(file.with_extension("part"), place).unwrap();
        std::fs::rename(file.with_extension("part"), &file).unwrap();
        for _ in 0..80 {
            if !file.exists() {
                break;
            }
            run_for(100);
        }
    }
}
