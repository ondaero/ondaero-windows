// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

mod clips;
mod phone;

pub use self::clips::{ClipAsk, Need, REMOVE as CLIP_REMOVE};
pub use self::phone::{PhoneAsk, PhoneRow, Sharing};

use std::cell::{RefCell, RefMut};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ondaero_core::shelf::ShelfItem;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_DASH_STYLE_CUSTOM, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES1, ID2D1Bitmap1, ID2D1DeviceContext5, ID2D1Factory1,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_EMERGENCY_BREAK, IDWriteTextLayout1,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Interface;
use windows_numerics::{Matrix3x2, Vector2};

use super::{Action, CAPSULE, Cx, Rect};
use crate::drop_light::DropLight;
use crate::shelf::{self as rules, HintState, Refusal};
use crate::win::paint::{self, Format, Text};
use crate::win::shelf::os::Saving;
use crate::win::shelf::previews::{Look, Made, Pixels};
use crate::win::text::Style;

const BAR_SPACING: f64 = 8.0;
const COLUMN_SPACING: f64 = 8.0;
/// A tile (files.js, tile.rs): 84 wide, 6 px above and below its box, its corners 14; its preview 52 square, 6 px under
/// the frame's top (room for the ×), its corners 12; a file's own icon 46; the × an 18 px disc with a 10 px cross.
const TILE_WIDTH: f64 = 84.0;
const TILE_PADDING: f64 = 6.0;
const TILE_RADIUS: f64 = 14.0;
const PREVIEW: f64 = 52.0;
const PREVIEW_RADIUS: f64 = 12.0;
const FRAME_HEIGHT: f64 = PREVIEW + 6.0;
const ICON: f64 = 46.0;
const REMOVE: f64 = 18.0;
const REMOVE_ICON: f64 = 10.0;
const NAME_WIDTH: f64 = 76.0;
const NAME_LINES: f64 = 2.5;
const TILE_SPACING: f64 = 6.0;
const TILES_PADDING: f64 = 1.0;
const BOX_SPACING: f64 = 4.0;
/// The plain file sign while a file's own look is read: 0.6 of the icon.
const FILE_SIGN: f64 = ICON * 0.6;
/// "Copied" over a preview: an 18 px check, shown this long, then fading over 200 ms (COPIED_MS).
const COPIED_ICON: f64 = 18.0;
const COPIED: Duration = Duration::from_millis(1100);
const COPIED_FADE: Duration = Duration::from_millis(200);
/// A new file drops into place (style.css's `arrive`, 560 ms), the ↓ fades with the pointer (SAVE_FADE_MS), the views
/// cross-fade (TAB_FADE_MS), a landing flashes the outline (LANDED_MS), the hint says a file was added (ADDED_MS).
const ARRIVE: Duration = Duration::from_millis(560);
const SAVE_FADE: Duration = Duration::from_millis(120);
/// A save is shown once it takes this long, and then as often.
const SAVING_AFTER: Duration = Duration::from_millis(250);
const SAVING_EVERY: Duration = Duration::from_millis(100);
const TAB_FADE: Duration = Duration::from_millis(150);
const LANDED: Duration = Duration::from_millis(650);
const ADDED: Duration = Duration::from_millis(2200);
/// The drop zone: its corners and its dashes.
const ZONE_RADIUS: f64 = 16.0;
const DASH: [f32; 2] = [4.0, 3.0];

/// The Shelf's tabs, in their order (TABS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Clipboard,
    Files,
    /// Files sent to and received from the other devices.
    Transfers,
    /// Only while sharing with a phone.
    Phone,
}

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Tab::Clipboard => "Clipboard",
            Tab::Files => "Files",
            Tab::Transfers => "Transfers",
            Tab::Phone => "Phone",
        }
    }
}

/// What a click on the page asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// One of its tabs.
    Tab(Tab),
    /// A file's tile: copy it (a second click soon after opens it).
    Copy(String),
    /// × on a file: off the shelf.
    Remove(String),
    /// ↓ on the Shelf's own copy: into Downloads.
    Save(String),
    /// ■ while that goes on: given up.
    StopSaving(String),
    /// A file saved into Downloads, shown in Explorer (the alert's Show), by its path.
    Show(String),
    /// Something on the Clipboard tab.
    Clip(ClipAsk),
    /// Sharing with a phone.
    Phone(PhoneAsk),
    /// The send button on a file: the devices to send it to.
    Send(String),
    /// One of those devices or people.
    SendTo(To),
    /// The next of them, when they don't all fit.
    SendMore,
    /// The devices' strip closed.
    SendCancel,
    /// The finished transfers off the Transfers tab.
    ClearTransfers,
}

/// Who a file can be sent to: one of the person's own devices, by its id at the server, or someone they share a
/// space or a board with, who is asked first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum To {
    Device(String),
    Person(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Peer {
    pub to: To,
    pub name: String,
    pub icon: &'static str,
}

/// A file to be sent: which, and the devices online and the people to choose from.
#[derive(Debug, Clone, PartialEq)]
pub struct Sending {
    /// A file; or words copied, in its place.
    pub uri: String,
    pub text: Option<String>,
    pub name: String,
    pub peers: Vec<Peer>,
}

/// A preview's pixels until first drawn, then also the bitmap made of them on the island's device (the pixels kept:
/// a new device, after the old one was lost, has it made again without reading the file again).
enum Image {
    Pixels(Pixels),
    Bitmap(Pixels, ID2D1Bitmap1),
    Failed,
}

impl Image {
    fn bitmap(&mut self, context: &ID2D1DeviceContext5) -> Option<ID2D1Bitmap1> {
        if let Image::Pixels(pixels) = self {
            let pixels = std::mem::take(pixels);
            *self = match bitmap(context, &pixels) {
                Some(bitmap) => Image::Bitmap(pixels, bitmap),
                None => Image::Failed,
            };
        }
        match self {
            Image::Bitmap(_, bitmap) => Some(bitmap.clone()),
            _ => None,
        }
    }

    /// The device went: back to its pixels, made again on the next one as it is drawn.
    fn forget_device(&mut self) {
        if let Image::Bitmap(pixels, _) = self {
            *self = Image::Pixels(std::mem::take(pixels));
        }
    }
}

/// `pixels` as a Direct2D bitmap on `context`'s device.
fn bitmap(context: &ID2D1DeviceContext5, pixels: &Pixels) -> Option<ID2D1Bitmap1> {
    unsafe {
        context
            .CreateBitmap(
                D2D_SIZE_U {
                    width: pixels.width,
                    height: pixels.height,
                },
                Some(pixels.data.as_ptr().cast()),
                pixels.width * 4,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                    colorContext: std::mem::ManuallyDrop::new(None),
                },
            )
            .ok()
    }
}

/// What a tile shows of its file, and its colour.
struct Preview {
    shown: Shown,
    color: [f64; 3],
}

enum Shown {
    Picture { image: RefCell<Image>, whole: bool },
    Icon(RefCell<Image>),
    Nothing,
}

/// The tile under the pointer, the one before it, and since when: the ↓ fades in on one as it fades out on the other.
#[derive(Default)]
struct Hover {
    now: Option<String>,
    before: Option<String>,
    since: Option<Instant>,
}

pub struct ShelfPage {
    /// Not left out in Settings (its tab shows).
    pub shown: bool,
    /// The Clipboard tab's cards.
    pub clips: clips::ClipsView,
    /// The Phone tab, while sharing.
    phone: phone::PhoneView,
    /// A file being sent: the devices' strip over the files.
    pub sending: Option<Sending>,
    /// Who a file on its way in can be let go on, and the one it is over now.
    targets: Vec<Peer>,
    aimed: Option<Ask>,
    /// The page of names shown, when they don't all fit.
    names_page: usize,
    /// The Transfers tab's, the newest first.
    pub transfers: Vec<crate::transfers::Transfer>,
    /// Why sharing couldn't start, said in the Files tab's hint until then.
    share_error: Option<(String, Instant)>,
    tab: Tab,
    /// When the tab shown last changed (its view fades in).
    tab_at: Option<Instant>,
    items: Vec<ShelfItem>,
    /// The Shelf's own folder (files from a phone, clipboard pictures): its files can be saved into Downloads.
    own_dir: String,
    listed: bool,
    previews: HashMap<String, Preview>,
    /// A file is on its way in, and over the island; the files it carries (`None` until read).
    dropping: bool,
    over: bool,
    dragged: Option<Vec<String>>,
    light: RefCell<DropLight>,
    clock: Instant,
    landed_at: Option<Instant>,
    added_until: Option<Instant>,
    copied: Vec<(String, Instant)>,
    /// Files on their way into Downloads, and since when.
    saving: Vec<(String, Arc<Saving>, Instant)>,
    fresh: Vec<(String, Instant)>,
    hover: RefCell<Hover>,
    /// Each file's name laid out in its two lines, and the type it is set in.
    names: RefCell<HashMap<(String, u64), Text>>,
    name_format: RefCell<Option<(u64, Format)>>,
}

impl Default for ShelfPage {
    fn default() -> Self {
        Self {
            shown: true,
            clips: clips::ClipsView::default(),
            phone: phone::PhoneView::default(),
            sending: None,
            targets: Vec::new(),
            aimed: None,
            names_page: 0,
            transfers: Vec::new(),
            share_error: None,
            tab: Tab::Clipboard,
            tab_at: None,
            items: Vec::new(),
            own_dir: String::new(),
            listed: false,
            previews: HashMap::new(),
            dropping: false,
            over: false,
            dragged: None,
            light: RefCell::default(),
            clock: Instant::now(),
            landed_at: None,
            added_until: None,
            copied: Vec::new(),
            saving: Vec::new(),
            fresh: Vec::new(),
            hover: RefCell::default(),
            names: RefCell::default(),
            name_format: RefCell::default(),
        }
    }
}

/// A transfer's row, and the room between two.
const TRANSFER: f64 = 36.0;
const TRANSFER_GAP: f64 = 2.0;

/// When a transfer started: its time today, else its day and time ("Dec 16 14:32").
fn transfer_time(at: u64) -> String {
    let ticks = |secs: u64| (secs as i64 + 11_644_473_600) * 10_000_000;
    let time = crate::win::selection::local_time(ticks(at));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    if now.saturating_sub(at) < 20 * 3600 {
        time
    } else {
        let days = now.saturating_sub(at) / 86_400;
        format!("{}d \u{b7} {time}", days.max(1))
    }
}

/// Clutter's ease-out-quad.
fn ease_out(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

/// How far into `length` `since` is at `now` (0..1), if it has begun.
fn progress(now: Instant, since: Instant, length: Duration) -> f64 {
    now.saturating_duration_since(since).as_secs_f64() / length.as_secs_f64()
}

/// CSS's cubic-bezier(x1, y1, x2, y2) at `x` (0..1).
fn bezier(x1: f64, y1: f64, x2: f64, y2: f64, x: f64) -> f64 {
    let curve = |a: f64, b: f64, t: f64| {
        3.0 * (1.0 - t) * (1.0 - t) * t * a + 3.0 * (1.0 - t) * t * t * b + t * t * t
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if curve(x1, x2, mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    curve(y1, y2, (lo + hi) / 2.0)
}

/// A new tile's opacity, drop (px) and scale `t` of the way into `arrive` (0% clear, 10 px up, 0.6; 55% whole,
/// in place, 1.06; then 1), each stretch eased by cubic-bezier(0.2, 0.9, 0.3, 1).
fn arrive(t: f64) -> (f64, f64, f64) {
    let ease = |x: f64| bezier(0.2, 0.9, 0.3, 1.0, x.clamp(0.0, 1.0));
    if t < 0.55 {
        let s = ease(t / 0.55);
        (s, -10.0 * (1.0 - s), 0.6 + 0.46 * s)
    } else {
        let s = ease((t - 0.55) / 0.45);
        (1.0, 0.0, 1.06 - 0.06 * s)
    }
}

impl ShelfPage {
    /// Whether its tab shows: not left out in Settings.
    pub fn available(&self) -> bool {
        self.shown
    }

    /// The Shelf has no dot on its tab.
    pub fn news(&self) -> bool {
        false
    }

    /// Nothing on it counts the seconds.
    pub fn ticks(&self) -> bool {
        false
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    /// Sharing with a phone as it stands (none while not): the Phone tab comes and goes with it.
    pub fn set_phone(&mut self, shown: Option<Sharing>) {
        self.phone.set(shown);
        if !self.phone.sharing() && self.tab == Tab::Phone {
            self.show_tab(Tab::Files);
        }
    }

    /// Whether the Shelf is shared with a phone now.
    pub fn sharing(&self) -> bool {
        self.phone.sharing()
    }

    /// × on a phone: its row says it was taken off.
    pub fn phone_leaving(&mut self, id: &str) {
        self.phone.take_off(id);
    }

    /// The link was copied: its button says so a moment.
    pub fn phone_copied(&mut self) {
        self.phone.copied();
    }

    /// Why sharing couldn't start, in the Files tab's hint for `ms`.
    pub fn set_share_error(&mut self, why: Option<String>, ms: u64) {
        self.share_error = why.map(|why| (why, Instant::now() + Duration::from_millis(ms)));
    }

    /// Turns to `tab` (Phone only while sharing); its view fades in.
    pub fn show_tab(&mut self, tab: Tab) {
        let tab = if tab == Tab::Phone && !self.phone.sharing() {
            Tab::Files
        } else {
            tab
        };
        if tab != self.tab {
            self.sending = None;
            self.tab = tab;
            self.tab_at = Some(Instant::now());
        }
    }

    /// The shelf's files now; the one that just landed (the first new one, or one dropped again that moved to the
    /// front), if any (shelf.js's `_noticeNewFiles`).
    pub fn set_items(&mut self, items: Vec<ShelfItem>, own_dir: &str) -> Option<String> {
        let now = Instant::now();
        let known: Vec<&str> = self.items.iter().map(|item| item.uri.as_str()).collect();
        let new = items
            .iter()
            .find(|item| !known.contains(&item.uri.as_str()));
        let moved = (items.len() == known.len()
            && items.first().map(|i| i.uri.as_str()) != known.first().copied())
        .then(|| items.first())
        .flatten();
        let landed = self
            .listed
            .then(|| new.or(moved).map(|item| item.uri.clone()))
            .flatten();
        if self.listed {
            for item in items.iter().filter(|i| !known.contains(&i.uri.as_str())) {
                self.fresh.push((item.uri.clone(), now));
            }
        }
        self.listed = true;
        self.own_dir = own_dir.to_owned();
        self.items = items;
        let uris: Vec<String> = self.items.iter().map(|item| item.uri.clone()).collect();
        self.names
            .borrow_mut()
            .retain(|(uri, _), _| uris.contains(uri));
        self.copied.retain(|(uri, _)| uris.contains(uri));
        self.fresh
            .retain(|(uri, at)| uris.contains(uri) && now.duration_since(*at) < ARRIVE);
        landed
    }

    /// A preview made for a file.
    pub fn set_preview(&mut self, made: Made) {
        let shown = match made.look {
            Look::Picture { pixels, whole } => Shown::Picture {
                image: RefCell::new(Image::Pixels(pixels)),
                whole,
            },
            Look::Icon(pixels) => Shown::Icon(RefCell::new(Image::Pixels(pixels))),
            Look::Nothing => Shown::Nothing,
        };
        self.previews.insert(
            made.uri,
            Preview {
                shown,
                color: made.color,
            },
        );
    }

    /// Whether `uri`'s preview is made, and its colour.
    pub fn preview_color(&self, uri: &str) -> Option<[f64; 3]> {
        self.previews.get(uri).map(|preview| preview.color)
    }

    /// Forgets the previews of files not wanted any more.
    pub fn keep_previews(&mut self, wanted: impl Fn(&str) -> bool) {
        self.previews.retain(|uri, _| wanted(uri));
    }

    /// Milliseconds on the light's clock at `now`.
    fn ms(&self, now: Instant) -> f64 {
        now.saturating_duration_since(self.clock).as_secs_f64() * 1000.0
    }

    /// The drop light, and its clock's time now.
    pub fn light(&self) -> (RefMut<'_, DropLight>, f64) {
        (self.light.borrow_mut(), self.ms(Instant::now()))
    }

    /// Why the files on their way can't all land, while they are on their way (shelf.js's `_refusal`).
    pub fn refusal(&self) -> Option<Refusal> {
        if !self.dropping {
            return None;
        }
        let shelf: Vec<String> = self.items.iter().map(|item| item.uri.clone()).collect();
        rules::refusal(&shelf, self.dragged.as_deref())
    }

    /// Whether letting go now does nothing: the files can't land, and are over no one to send them to.
    fn refused(&self) -> bool {
        !matches!(self.aimed, Some(Ask::SendTo(_))) && self.refusal().is_some()
    }

    pub fn dropping(&self) -> bool {
        self.dropping
    }

    /// The file on its way is over the island, where it lands.
    pub fn over(&self) -> bool {
        self.over
    }

    /// A file is on its way to the island, or not any more (shelf.js's `set dropping`).
    pub fn set_dropping(&mut self, dropping: bool) {
        self.dropping = dropping;
        if dropping {
            self.sending = None;
            self.names_page = 0;
        } else {
            self.targets = Vec::new();
            self.aimed = None;
            self.over = false;
            self.dragged = None;
            let (mut light, now) = self.light();
            light.set_file_colors(&[]);
            if !matches!(
                light.state(),
                Some(crate::drop_light::State::Landing | crate::drop_light::State::Landed)
            ) {
                light.off(now);
            }
        }
    }

    /// The file is over the island, where it lands, or not (shelf.js's `set dropOver`); the light follows.
    pub fn set_over(&mut self, over: bool) {
        self.over = over && self.dropping;
        if self.dropping {
            let refused = self.refused();
            let over = self.over;
            let (mut light, now) = self.light();
            light.approach(over, refused, now);
        }
    }

    /// The files the drag carries (`file://` addresses; none when it carries none from this computer).
    pub fn set_dragged(&mut self, uris: Vec<String>) {
        if self.dropping {
            self.dragged = Some(uris);
            let refused = self.refused();
            let over = self.over;
            let (mut light, now) = self.light();
            light.approach(over, refused, now);
        }
    }

    /// Who the files on their way can be let go on.
    pub fn set_targets(&mut self, targets: Vec<Peer>) {
        self.targets = targets;
    }

    /// What the file is over: someone to send it to, or the button for more of them. Whether that changed.
    pub fn set_aimed(&mut self, aimed: Option<Ask>) -> bool {
        let changed = self.aimed != aimed;
        self.aimed = aimed;
        changed
    }

    /// The strip of names opened for a file, from its first page.
    pub fn send(&mut self, sending: Option<Sending>) {
        self.sending = sending;
        self.names_page = 0;
    }

    /// The next page of names.
    pub fn more_names(&mut self) {
        self.names_page += 1;
    }

    /// The drag's files, as read.
    pub fn dragged(&self) -> Option<&[String]> {
        self.dragged.as_deref()
    }

    /// A file landed: the outline flashes white and fades.
    pub fn flash_landed(&mut self) {
        self.landed_at = Some(Instant::now());
    }

    /// The hint says a file was added, for a moment.
    pub fn set_added(&mut self, added: bool) {
        self.added_until = added.then(|| Instant::now() + ADDED);
    }

    /// "Copied" over `uri`'s tile, for a moment.
    pub fn flash_copied(&mut self, uri: &str) {
        self.copied.retain(|(other, _)| other != uri);
        self.copied.push((uri.to_owned(), Instant::now()));
    }

    /// `uri` is being saved into Downloads, or no longer.
    pub fn set_saving(&mut self, uri: &str, saving: Option<Arc<Saving>>) {
        self.saving.retain(|(other, _, _)| other != uri);
        if let Some(saving) = saving {
            self.saving.push((uri.to_owned(), saving, Instant::now()));
        }
    }

    pub fn stop_saving(&self, uri: &str) {
        for (_, saving, _) in self.saving.iter().filter(|(other, _, _)| other == uri) {
            saving.stop();
        }
    }

    /// The island's device was lost: every bitmap made on it goes back to its pixels, the cards' too.
    /// `Island::forget_device` calls it.
    pub fn forget_device(&self) {
        for preview in self.previews.values() {
            match &preview.shown {
                Shown::Picture { image, .. } | Shown::Icon(image) => {
                    image.borrow_mut().forget_device()
                }
                Shown::Nothing => {}
            }
        }
        self.clips.forget_device();
    }

    /// Drops cached DirectWrite filename/card layouts and GPU bitmaps while closed and idle.
    pub fn trim_idle(&self) {
        let mut names = self.names.borrow_mut();
        names.clear();
        names.shrink_to_fit();
        drop(names);
        self.forget_device();
        self.clips.trim_idle();
    }

    /// The page goes out of sight: its light sinks, its hint forgets the file just added (`onDeactivate`).
    pub fn deactivate(&mut self) {
        let (mut light, now) = self.light();
        light.off(now);
        drop(light);
        self.added_until = None;
        self.sending = None;
    }

    /// Whether something on it is moving now and needs frames: the light, a landing's flash, a tile arriving, a
    /// "Copied" fading, the ↓ fading, the views cross-fading.
    pub fn animating(&self) -> bool {
        let now = Instant::now();
        let ms = self.ms(now);
        let mut light = self.light.borrow_mut();
        light.tick(ms);
        if light.busy(ms) {
            return true;
        }
        let within = |since: Option<Instant>, length: Duration| {
            since.is_some_and(|since| now.saturating_duration_since(since) < length)
        };
        within(self.landed_at, LANDED)
            || within(self.tab_at, TAB_FADE)
            || (self.tab == Tab::Clipboard && self.clips.animating(now))
            || (self.tab == Tab::Phone && self.phone.animating(now))
            || within(self.hover.borrow().since, SAVE_FADE)
            || self.fresh.iter().any(|(_, at)| within(Some(*at), ARRIVE))
            || self.copied.iter().any(|(_, at)| {
                let gone = now.saturating_duration_since(*at);
                gone >= COPIED && gone < COPIED + COPIED_FADE
            })
    }

    /// How long until something changes on its own (a "Copied" begins to fade, the hint forgets a file added), for
    /// a timer to wake the island then: nothing is drawn while it waits.
    pub fn wake_in(&self) -> Option<Duration> {
        let now = Instant::now();
        let copied = self
            .copied
            .iter()
            .map(|(_, at)| *at + COPIED)
            .filter(|at| *at > now);
        let clips = self.clips.wake_in(now).map(|wait| now + wait);
        let phone = self.phone.wake_in(now).map(|wait| now + wait);
        let error = self.share_error.as_ref().map(|(_, until)| *until);
        copied
            .chain(self.added_until.filter(|at| *at > now))
            .chain(clips)
            .chain(phone)
            .chain(error.filter(|at| *at > now))
            .chain(
                self.saving
                    .iter()
                    .map(|(_, _, since)| (*since + SAVING_AFTER).max(now + SAVING_EVERY)),
            )
            .min()
            .map(|at| at - now)
    }

    /// The line along the island's edge while a file comes in: in its colour (else the accent), red when it can't be taken; `cx` as strong
    /// as the open island is.
    pub fn draw_light(&self, cx: &Cx, outline: &crate::shape::Outline) {
        let now = self.ms(Instant::now());
        let mut light = self.light.borrow_mut();
        light.tick(now);
        let strength = light.strength(now);
        if strength <= 0.0 {
            return;
        }
        let rgb = crate::look::on_dark(light.shown_colors()[0]);
        let level = light.motion().1.clamp(0.0, 1.0);
        let ink = cx.tone(rgb);
        let ink = D2D1_COLOR_F {
            a: ink.a * (strength * (0.4 + 0.6 * level)) as f32,
            ..ink
        };
        let body = crate::win::aura::Body::of(outline);
        let _ = crate::win::aura::draw(cx.context, body, ink, cx.scale);
    }

    /// The tabs shown, in order.
    fn tabs(&self) -> Vec<Tab> {
        let mut tabs = vec![Tab::Clipboard, Tab::Files, Tab::Transfers];
        if self.phone.sharing() {
            tabs.push(Tab::Phone);
        }
        tabs
    }

    pub fn draw(&self, cx: &Cx, area: Rect) {
        if self.tab == Tab::Phone && cx.upright {
            // On a tall tab the code is in the middle under the bar, the steps under it.
            let bar = self.draw_bar(cx, area) + cx.px(COLUMN_SPACING);
            let side = self.phone.code_side(cx).map_or(0.0, |(side, _)| side);
            let top = area.y + bar;
            let centred = (area.w + side) / 2.0;
            self.phone
                .draw_code(cx, Rect::new(area.x, top, centred, side));
            let under = top
                + side
                + if side > 0.0 {
                    cx.px(COLUMN_SPACING)
                } else {
                    0.0
                };
            let view = Rect::new(area.x, under, area.w, (area.bottom() - under).max(0.0));
            self.phone.draw(cx, view);
            return;
        }
        // On the Phone tab, the code beside the tab, the page's full height.
        let area = if self.tab == Tab::Phone {
            self.phone.draw_code(cx, area);
            Rect::new(
                area.x,
                area.y,
                (area.w - self.phone.code_room(cx)).max(0.0),
                area.h,
            )
        } else {
            area
        };
        let bar = self.draw_bar(cx, area);
        let top = area.y + bar + cx.px(COLUMN_SPACING);
        let view = Rect::new(area.x, top, area.w, (area.bottom() - top).max(0.0));
        let fade = self
            .tab_at
            .map(|at| ease_out(progress(cx.now, at, TAB_FADE)))
            .unwrap_or(1.0);
        let cx = faded(cx, fade);
        match self.tab {
            Tab::Clipboard => {
                self.clips.draw(&cx, view);
                if let Some(sending) = &self.sending {
                    draw_sending(&cx, view, sending, self.names_page);
                }
            }
            Tab::Files => self.draw_files(&cx, view),
            Tab::Transfers => self.draw_transfers(&cx, view),
            Tab::Phone => self.phone.draw(&cx, view),
        }
    }

    /// The bar: the tabs at the left; the hint at the right. Its height.
    fn draw_bar(&self, cx: &Cx, area: Rect) -> f64 {
        let height = cx.px(CAPSULE);
        let tabs = self.tabs();
        let width = cx.choice(
            area.x,
            area.y,
            tabs.iter()
                .map(|tab| (tab.label(), *tab == self.tab, Action::Shelf(Ask::Tab(*tab))))
                .collect(),
        );
        let control = Rect::new(area.x, area.y, width, height);
        // The tab's words at the right end; on a tall tab, too narrow for both, on a line of their own.
        let mut left = control.right() + cx.px(BAR_SPACING);
        let right = area.right();
        let mut bar = height;
        let mut area = area;
        if cx.upright && self.tab != Tab::Phone {
            left = area.x;
            area.y += height + cx.px(COLUMN_SPACING);
            bar += height + cx.px(COLUMN_SPACING);
        }
        match self.tab {
            Tab::Clipboard => self
                .clips
                .draw_controls(cx, left, right, area.y + height / 2.0),
            Tab::Files => {
                // Phone at the right end, while not sharing; the hint before it.
                let middle = area.y + height / 2.0;
                let right = if self.phone.sharing() {
                    right
                } else {
                    self.draw_phone_button(cx, right, middle) - cx.px(BAR_SPACING)
                };
                self.draw_hint(cx, left, right, middle);
            }
            Tab::Transfers => {
                if self
                    .transfers
                    .iter()
                    .any(|t| t.state != crate::transfers::State::Going)
                {
                    let middle = area.y + height / 2.0;
                    let width = cx.capsule_width(false, "Clear");
                    let rect = Rect::new(right - width, middle - height / 2.0, width, height);
                    let action = Action::Shelf(Ask::ClearTransfers);
                    cx.capsule(rect, None, "Clear", false, true, action);
                }
            }
            Tab::Phone => {
                // On a tall tab under the tabs, beside the code.
                let down = if cx.upright {
                    height + cx.px(COLUMN_SPACING)
                } else {
                    0.0
                };
                let middle = area.y + down + height / 2.0;
                let width = cx.capsule_width(false, "Stop");
                let rect = Rect::new(right - width, middle - height / 2.0, width, height);
                let action = Action::Shelf(Ask::Phone(PhoneAsk::Stop));
                cx.capsule(rect, None, "Stop", false, true, action);
            }
        }
        bar
    }

    /// Phone: shares the shelf with one; its left edge.
    fn draw_phone_button(&self, cx: &Cx, right: f64, middle: f64) -> f64 {
        let (width, height) = (cx.capsule_width(true, "Phone"), cx.px(CAPSULE));
        let rect = Rect::new(right - width, middle - height / 2.0, width, height);
        cx.capsule(
            rect,
            Some("isle-smartphone-symbolic"),
            "Phone",
            false,
            true,
            Action::Shelf(Ask::Phone(PhoneAsk::Start)),
        );
        rect.x
    }

    /// The Files tab's hint, right-aligned between `left` and `right`, centred on `middle`.
    fn draw_hint(&self, cx: &Cx, left: f64, right: f64, middle: f64) {
        let saves = self.items.iter().any(|item| {
            rules::path_from_uri(&item.uri).is_some_and(|p| rules::is_copy(&p, &self.own_dir))
        });
        let (words, lit) = rules::files_hint(&HintState {
            count: self.items.len(),
            saves,
            dropping: self.dropping,
            over: self.over,
            refusal: self.refusal(),
            added: self.added_until.is_some_and(|until| until > cx.now),
            share_error: self
                .share_error
                .as_ref()
                .filter(|(_, until)| *until > cx.now)
                .map(|(why, _)| why.as_str()),
        });
        // The tall tab has no room for how many as well: what can be done with them stays whole.
        let words = match words.split_once(" \u{b7} ") {
            Some((count, how)) if cx.upright && count.starts_with(|c: char| c.is_ascii_digit()) => {
                how.to_owned()
            }
            Some(("Added", _)) if cx.upright => "Added \u{b7} click to copy".to_owned(),
            _ => words,
        };
        // The names say what letting go does.
        let names = self.dropping && !self.targets.is_empty() && self.refusal().is_none();
        if words.is_empty() || names || right - left <= 0.0 {
            return;
        }
        let (style, ink) = if lit {
            (Style::Small, cx.text())
        } else {
            (Style::SmallQuiet, cx.muted())
        };
        if let Some(text) = cx.fitted(&words, style, right - left) {
            let _ = text.draw(
                cx.context,
                right - text.width,
                middle - text.height / 2.0,
                ink,
            );
        }
    }

    /// The Transfers tab: a row per file sent or received, the newest first, as many as fit; or words saying how to
    /// send one.
    fn draw_transfers(&self, cx: &Cx, view: Rect) {
        if self.transfers.is_empty() {
            cx.empty(
                view,
                "isle-send-symbolic",
                "No transfers yet",
                "Send a file from the Files tab, or share one from your phone",
                0.0,
            );
            return;
        }
        let (height, gap) = (cx.px(TRANSFER), cx.px(TRANSFER_GAP));
        let fits = (((view.h + gap) / (height + gap)).floor() as usize).max(1);
        for (index, transfer) in self.transfers.iter().take(fits).enumerate() {
            let y = view.y + index as f64 * (height + gap);
            self.draw_transfer(cx, Rect::new(view.x, y, view.w, height), transfer);
        }
    }

    /// One file on its way or done: which way, its name, whose it is and how big; at the end how far it is, or how it
    /// ended and when. One received opens in its folder.
    fn draw_transfer(&self, cx: &Cx, row: Rect, transfer: &crate::transfers::Transfer) {
        use crate::transfers::{State, Way, size_text};
        let openable =
            transfer.way == Way::In && transfer.state == State::Done && !transfer.path.is_empty();
        if openable {
            let lit = cx.hover(row, super::HOVER);
            if lit > 0.0 {
                let wide = Rect::new(row.x - cx.px(8.0), row.y, row.w + cx.px(16.0), row.h);
                cx.pill(wide, cx.px(PREVIEW_RADIUS), cx.wash(lit));
            }
            cx.target(row, Action::Shelf(Ask::Show(transfer.path.clone())));
        }
        let failed = transfer.state == State::Failed;
        let icon = cx.px(16.0);
        let ink = if failed {
            cx.tone(crate::look::RED)
        } else {
            cx.muted()
        };
        let name = if transfer.way == Way::Out {
            "isle-send-symbolic"
        } else {
            "isle-save-symbolic"
        };
        cx.icon_in(name, row.x, row.y + (row.h - icon) / 2.0, icon, ink);
        // At the end, two lines: how it stands over its figures.
        let (state, state_ink) = match (transfer.state, transfer.way) {
            (State::Going, _) => (transfer.percent(), cx.text()),
            (State::Failed, Way::Out) => ("Not sent".to_owned(), ink),
            (State::Failed, Way::In) => ("Not received".to_owned(), ink),
            (_, Way::Out) => ("Sent".to_owned(), cx.muted()),
            (_, Way::In) => ("Show in folder".to_owned(), cx.text()),
        };
        let end = cx.px(if cx.upright { 104.0 } else { 150.0 });
        let left = row.right() - end;
        let state = cx.fitted(&state, Style::Small, end);
        let line = state.as_ref().map_or(0.0, |s| s.height);
        let going = transfer.state == State::Going;
        let below = if going { cx.px(4.0) } else { line };
        let gap = cx.px(if going { 5.0 } else { 1.0 });
        let top = row.y + (row.h - line - gap - below) / 2.0;
        if let Some(state) = &state {
            let _ = state.draw(cx.context, row.right() - state.width, top, state_ink);
        }
        if going {
            let track = Rect::new(left, top + line + gap, end, below);
            cx.bar(track, transfer.fraction(), cx.accent());
        } else if let Some(when) = cx.line(&transfer_time(transfer.at), Style::SmallQuiet) {
            let x = row.right() - when.width;
            let _ = when.draw(cx.context, x, top + line + gap, cx.muted());
        }
        let x = row.x + icon + cx.px(12.0);
        let room = (left - cx.px(12.0) - x).max(1.0);
        let title = cx.fitted(&transfer.name, Style::StepperName, room);
        let size = if going && transfer.rate >= 1.0 {
            format!("{}/s", size_text(transfer.rate as u64))
        } else {
            size_text(transfer.size)
        };
        let about = format!("{} \u{b7} {size}", transfer.peer);
        let about = cx.fitted(&about, Style::SmallQuiet, room);
        let tall = title.as_ref().map_or(0.0, |t| t.height);
        let all = tall + about.as_ref().map_or(0.0, |t| t.height);
        let y = row.y + (row.h - all) / 2.0;
        if let Some(title) = title {
            let _ = title.draw(cx.context, x, y, cx.text());
        }
        if let Some(about) = about {
            let _ = about.draw(cx.context, x, y + tall, cx.muted());
        }
    }

    /// The Files tab: the drop zone behind, then a tile per file, or the empty shelf's words.
    fn draw_files(&self, cx: &Cx, view: Rect) {
        self.draw_zone(cx, view);
        if self.dropping && !self.targets.is_empty() {
            self.draw_targets(cx, view);
            return;
        }
        if self.items.is_empty() {
            self.draw_empty(cx, view);
            return;
        }
        let name_size = 12.0;
        let lines = NAME_LINES * name_size;
        let tile_height = 2.0 * TILE_PADDING + FRAME_HEIGHT + BOX_SPACING + lines;
        // One row, or on a tall tab as many as they take, from its top.
        let step = (
            cx.px(TILE_WIDTH + TILE_SPACING),
            cx.px(tile_height + TILE_SPACING),
        );
        let across = if cx.upright {
            (((view.w + cx.px(TILE_SPACING)) / step.0).floor() as usize).max(1)
        } else {
            usize::MAX
        };
        let left = if cx.upright {
            view.x + ((view.w + cx.px(TILE_SPACING) - across as f64 * step.0) / 2.0).round()
        } else {
            view.x + cx.px(TILES_PADDING)
        };
        let top = if cx.upright {
            view.y
        } else {
            view.y + (view.h - cx.px(tile_height)) / 2.0
        };
        let place = |index: usize| {
            Rect::new(
                left + (index % across) as f64 * step.0,
                top + (index / across) as f64 * step.1,
                cx.px(TILE_WIDTH),
                cx.px(tile_height),
            )
        };
        // The tile under the pointer, for the ↓'s fade.
        let hovered = self
            .items
            .iter()
            .enumerate()
            .find_map(|(index, item)| cx.hovered(place(index)).then(|| item.uri.clone()));
        {
            let mut hover = self.hover.borrow_mut();
            if hover.now != hovered {
                hover.before = hover.now.take();
                hover.now = hovered;
                hover.since = Some(cx.now);
            }
        }
        for (index, item) in self.items.iter().enumerate() {
            let tile = place(index);
            let arriving = self
                .fresh
                .iter()
                .find(|(uri, _)| *uri == item.uri)
                .map(|(_, at)| progress(cx.now, *at, ARRIVE))
                .filter(|t| *t < 1.0);
            match arriving {
                Some(t) => {
                    let (opacity, drop, scale) = arrive(t);
                    let (mx, my) = tile.middle();
                    transformed(cx.context, mx, my, scale, cx.px(drop), || {
                        self.draw_tile(&faded(cx, opacity), tile, item, name_size);
                    });
                }
                None => self.draw_tile(cx, tile, item, name_size),
            }
        }
        if let Some(sending) = &self.sending {
            draw_sending(cx, view, sending, self.names_page);
        }
    }

    /// While a file comes in: the people and devices it can be let go on; anywhere beside them it stays here.
    fn draw_targets(&self, cx: &Cx, view: Rect) {
        let aimed = match &self.aimed {
            Some(Ask::SendTo(to)) => self.targets.iter().find(|peer| peer.to == *to),
            _ => None,
        };
        let title = match aimed {
            Some(peer) => {
                super::super::ru::tr("Release to send to {name}").replace("{name}", &peer.name)
            }
            None if self.refusal().is_some() => "Drop it on a name to send it".to_owned(),
            None => "Drop it on a name to send it, or beside to keep it here".to_owned(),
        };
        draw_names(
            cx,
            view,
            &title,
            &self.targets,
            self.names_page,
            self.aimed.as_ref(),
        );
    }

    /// One file's tile: its preview with "Copied" over it, × and ↓ over its corners, its name under it.
    fn draw_tile(&self, cx: &Cx, tile: Rect, item: &ShelfItem, name_size: f64) {
        // Lit under the pointer, eased (`.isle-shelf-tile`'s 120 ms).
        let hover = cx.hovered(tile);
        let lit = cx.hover(tile, super::HOVER);
        if lit > 0.0 {
            cx.pill(tile, cx.px(TILE_RADIUS), cx.wash(lit));
        }
        cx.target(tile, Action::Shelf(Ask::Copy(item.uri.clone())));
        let frame_top = tile.y + cx.px(TILE_PADDING);
        let preview = Rect::new(
            tile.x + cx.px((TILE_WIDTH - PREVIEW) / 2.0),
            frame_top + cx.px(FRAME_HEIGHT - PREVIEW),
            cx.px(PREVIEW),
            cx.px(PREVIEW),
        );
        self.draw_preview(cx, preview, &item.uri);
        // "Copied", for a moment.
        if let Some((_, at)) = self.copied.iter().find(|(uri, _)| *uri == item.uri) {
            let gone = cx.now.saturating_duration_since(*at);
            let opacity = if gone < COPIED {
                1.0
            } else {
                1.0 - ease_out((gone - COPIED).as_secs_f64() / COPIED_FADE.as_secs_f64())
            };
            if opacity > 0.0 {
                cx.pill(
                    preview,
                    cx.px(PREVIEW_RADIUS),
                    cx.rgba([0.0, 0.0, 0.0], 0.6 * opacity),
                );
                let size = cx.px(COPIED_ICON);
                let (mx, my) = preview.middle();
                cx.icon(
                    "isle-check-symbolic",
                    mx - size / 2.0,
                    my - size / 2.0,
                    size,
                    opacity,
                );
            }
        }
        // On its way into Downloads: how far, if it takes a while.
        let saving = self
            .saving
            .iter()
            .find(|(uri, _, since)| {
                *uri == item.uri && cx.now.saturating_duration_since(*since) >= SAVING_AFTER
            })
            .map(|(_, saving, _)| saving.share());
        if let Some(share) = saving {
            cx.pill(
                preview,
                cx.px(PREVIEW_RADIUS),
                cx.rgba([0.0, 0.0, 0.0], 0.7),
            );
            let (mx, my) = preview.middle();
            let words = format!("{}%", (share * 100.0).floor());
            if let Some(text) = cx.fitted(&words, Style::Small, preview.w) {
                let _ = text.draw(
                    cx.context,
                    mx - text.width / 2.0,
                    my - text.height / 2.0,
                    cx.white(1.0),
                );
            }
            let track = Rect::new(
                preview.x + cx.px(8.0),
                preview.y + preview.h - cx.px(12.0),
                preview.w - cx.px(16.0),
                cx.px(4.0),
            );
            cx.bar(track, share, cx.accent());
        }
        // × always there, its centre a few pixels inside the preview's corner; ↓ mirrored, under the pointer.
        let corner = (TILE_WIDTH - PREVIEW) / 2.0 + PREVIEW - REMOVE + 6.0;
        let remove = Rect::new(
            tile.x + cx.px(corner),
            frame_top,
            cx.px(REMOVE),
            cx.px(REMOVE),
        );
        cx.corner_button(remove, "isle-close-symbolic", REMOVE_ICON, 1.0);
        cx.target(remove, Action::Shelf(Ask::Remove(item.uri.clone())));
        let own =
            rules::path_from_uri(&item.uri).is_some_and(|p| rules::is_copy(&p, &self.own_dir));
        if own {
            let save = Rect::new(
                tile.x + cx.px(TILE_WIDTH - corner - REMOVE),
                frame_top,
                cx.px(REMOVE),
                cx.px(REMOVE),
            );
            let opacity = {
                let hover_state = self.hover.borrow();
                let t = hover_state
                    .since
                    .map(|since| ease_out(progress(cx.now, since, SAVE_FADE)))
                    .unwrap_or(1.0);
                if hover_state.now.as_deref() == Some(item.uri.as_str()) {
                    t
                } else if hover_state.before.as_deref() == Some(item.uri.as_str()) {
                    1.0 - t
                } else {
                    0.0
                }
            };
            if saving.is_some() {
                cx.corner_button(save, "isle-stop-symbolic", REMOVE_ICON, 1.0);
                cx.target(save, Action::Shelf(Ask::StopSaving(item.uri.clone())));
            } else if opacity > 0.0 {
                cx.corner_button(save, "isle-save-symbolic", REMOVE_ICON, opacity);
            }
            if hover && saving.is_none() {
                cx.target(save, Action::Shelf(Ask::Save(item.uri.clone())));
            }
        }
        // ➚ under the pointer, at the preview's lower right: to another device. (Not over how far a save is.)
        if self.sending.is_none() && saving.is_none() {
            let send = Rect::new(
                tile.x + cx.px(corner),
                frame_top + cx.px(FRAME_HEIGHT - REMOVE),
                cx.px(REMOVE),
                cx.px(REMOVE),
            );
            let opacity = {
                let hover_state = self.hover.borrow();
                let t = hover_state
                    .since
                    .map(|since| ease_out(progress(cx.now, since, SAVE_FADE)))
                    .unwrap_or(1.0);
                if hover_state.now.as_deref() == Some(item.uri.as_str()) {
                    t
                } else if hover_state.before.as_deref() == Some(item.uri.as_str()) {
                    1.0 - t
                } else {
                    0.0
                }
            };
            if opacity > 0.0 {
                cx.corner_button(send, "isle-send-symbolic", REMOVE_ICON, opacity);
            }
            if hover {
                cx.target(send, Action::Shelf(Ask::Send(item.uri.clone())));
            }
        }
        // The name, two lines' room, a shorter one in its middle.
        let lines_top = frame_top + cx.px(FRAME_HEIGHT + BOX_SPACING);
        let lines = cx.px(NAME_LINES * name_size);
        if let Some(name) = self.name(cx, &item.uri, &item.name, name_size) {
            let _ = name.draw(
                cx.context,
                tile.x + cx.px((TILE_WIDTH - NAME_WIDTH) / 2.0),
                lines_top + (lines - name.height) / 2.0,
                cx.text(),
            );
        }
    }

    /// The file's preview in its square: its picture (on grey, cut round; a page whole on clear), its own icon, or
    /// the plain file sign while it is read.
    fn draw_preview(&self, cx: &Cx, square: Rect, uri: &str) {
        let shown = self.previews.get(uri).map(|preview| &preview.shown);
        match shown {
            Some(Shown::Picture { image, whole }) => {
                let bitmap = image.borrow_mut().bitmap(cx.context);
                if !*whole {
                    cx.pill(square, cx.px(PREVIEW_RADIUS), cx.field(0.0));
                }
                if let Some(bitmap) = bitmap {
                    let radius = if *whole { 0.0 } else { cx.px(PREVIEW_RADIUS) };
                    let _ = paint::draw_cover(
                        cx.context, &bitmap, square.x, square.y, square.w, radius, cx.alpha,
                    );
                }
            }
            Some(Shown::Icon(image)) => {
                if let Some(bitmap) = image.borrow_mut().bitmap(cx.context) {
                    let size = cx.px(ICON);
                    let (mx, my) = square.middle();
                    let _ = paint::draw_cover(
                        cx.context,
                        &bitmap,
                        mx - size / 2.0,
                        my - size / 2.0,
                        size,
                        0.0,
                        cx.alpha,
                    );
                }
            }
            Some(Shown::Nothing) | None => {
                let size = cx.px(FILE_SIGN);
                let (mx, my) = square.middle();
                cx.icon_in(
                    "isle-file",
                    mx - size / 2.0,
                    my - size / 2.0,
                    size,
                    cx.muted(),
                );
            }
        }
    }

    /// `name` laid out in its tile's two lines, centred line by line: a name too long for one line whose part
    /// before the extension fits breaks after the dot; one too long for two loses its middle (files.js).
    fn name(&self, cx: &Cx, uri: &str, name: &str, size: f64) -> Option<Text> {
        let px = (size * cx.scale * 100.0).round() as u64;
        let key = (uri.to_owned(), px);
        if let Some(text) = self.names.borrow().get(&key) {
            return Some(text.clone());
        }
        let format = {
            let mut kept = self.name_format.borrow_mut();
            match kept.as_ref() {
                Some((at, format)) if *at == px => format.clone(),
                _ => {
                    let format = cx.graphics.text((size * cx.scale) as f32, 400.0).ok()?;
                    *kept = Some((px, format.clone()));
                    format
                }
            }
        };
        let width = cx.px(NAME_WIDTH);
        let one_line = |words: &str| {
            Text::new(cx.graphics, words, &format, 0.0).is_ok_and(|text| text.width <= width)
        };
        let split = rules::split_at_extension(name, one_line);
        let mut text = wrapped(cx, &split, &format, width)?;
        if lines(&text) > 2 {
            // The fewest characters out of the middle that leave it two lines.
            let count = split.chars().count();
            let (mut lo, mut hi) = (1, count.saturating_sub(1).max(1));
            while lo < hi {
                let mid = (lo + hi) / 2;
                match wrapped(cx, &rules::middle_cut(&split, mid), &format, width) {
                    Some(cut) if lines(&cut) <= 2 => hi = mid,
                    _ => lo = mid + 1,
                }
            }
            text = wrapped(cx, &rules::middle_cut(&split, lo), &format, width)?;
        }
        self.names.borrow_mut().insert(key, text.clone());
        Some(text)
    }

    /// The empty shelf: its icon, what to do, and how (the words change as a file comes in).
    fn draw_empty(&self, cx: &Cx, view: Rect) {
        let (title, hint) = rules::empty_words(self.dropping, self.over, self.refusal());
        cx.empty(view, "isle-shelf", title, hint, 0.0);
    }

    /// Where a file may be let go: a field with a dashed edge while one is on its way, in the accent under it, red when
    /// it can't be taken; a landing's flash of the edge over the files.
    fn draw_zone(&self, cx: &Cx, view: Rect) {
        let landed = self
            .landed_at
            .map(|at| 1.0 - ease_out(progress(cx.now, at, LANDED)))
            .unwrap_or(0.0)
            .max(0.0);
        if !self.dropping && landed <= 0.0 {
            return;
        }
        let refused = self.refused();
        let over = if refused {
            0.0
        } else {
            self.light.borrow().motion().1.clamp(0.0, 1.0)
        };
        let radius = cx.px(ZONE_RADIUS).min(view.w / 2.0).min(view.h / 2.0);
        if self.dropping {
            cx.pill(view, radius, cx.field(0.6 * over));
        }
        let ink = if refused && self.dropping {
            cx.tone(crate::look::RED)
        } else if self.dropping {
            super::mix(cx.muted(), cx.accent(), over)
        } else {
            cx.accent()
        };
        let shown = if self.dropping { 1.0 } else { landed };
        let ink = D2D1_COLOR_F {
            a: ink.a * shown as f32,
            ..ink
        };
        let inset = 0.5 * cx.scale;
        let rounded = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: (view.x + inset) as f32,
                top: (view.y + inset) as f32,
                right: (view.right() - inset) as f32,
                bottom: (view.bottom() - inset) as f32,
            },
            radiusX: (radius - inset) as f32,
            radiusY: (radius - inset) as f32,
        };
        let _ = dashed(cx, &rounded, ink);
    }
}

/// `cx` with everything it draws `fade` as strong.
fn faded<'a>(cx: &Cx<'a>, fade: f64) -> Cx<'a> {
    Cx {
        context: cx.context,
        graphics: cx.graphics,
        icons: cx.icons,
        texts: cx.texts,
        scale: cx.scale,
        glass: cx.glass,
        alpha: cx.alpha * fade.clamp(0.0, 1.0),
        pointer: cx.pointer,
        now: cx.now,
        targets: cx.targets,
        live: cx.live,
        shift: cx.shift,
        hovers: cx.hovers,
        upright: cx.upright,
    }
}

/// The strip over the files: the file's name, a pill for each device online and each person, and × to close it.
fn draw_sending(cx: &Cx, view: Rect, sending: &Sending, page: usize) {
    // The files dimmed behind it, the whole strip taking clicks (none reach a tile under it).
    cx.pill(
        view,
        cx.px(TILE_RADIUS),
        cx.rgba([0.0, 0.0, 0.0], if cx.glass { 0.7 } else { 0.92 }),
    );
    cx.target(view, Action::Shelf(Ask::SendCancel));
    let title = format!(
        "{} \u{201C}{}\u{201D}",
        super::super::ru::tr("Send"),
        sending.name
    );
    draw_names(cx, view, &title, &sending.peers, page, None);
    let close = Rect::new(view.right() - cx.px(28.0), view.y, cx.px(28.0), cx.px(28.0));
    cx.round_button(
        close,
        "isle-close-symbolic",
        12.0,
        Action::Shelf(Ask::SendCancel),
    );
}

/// `title` over a pill for each of `peers`, in rows that stay within `view`, with a button for the rest; `aimed`
/// lit (the pointer tells nothing of itself during a drag).
fn draw_names(cx: &Cx, view: Rect, title: &str, peers: &[Peer], page: usize, aimed: Option<&Ask>) {
    let title = cx.fitted(title, Style::Title, view.w - cx.px(72.0));
    let pill_h = cx.px(28.0);
    let gap = cx.px(8.0);
    let spacing = cx.px(6.0);
    let icon = cx.px(16.0);
    let pad = cx.px(12.0);
    let inner = cx.px(7.0);
    let names: Vec<_> = peers
        .iter()
        .map(|peer| cx.fitted(&peer.name, Style::RowBody, cx.px(130.0)))
        .collect();
    let widths: Vec<f64> = names
        .iter()
        .map(|name| pad * 2.0 + icon + inner + name.as_ref().map_or(0.0, |n| n.width))
        .collect();
    let more = cx.line("More\u{2026}", Style::RowBody);
    let more_w = pad * 2.0 + more.as_ref().map_or(0.0, |m| m.width);
    let pages = rules::name_pages(&widths, view.w - cx.px(20.0), spacing, more_w);
    let shown = pages.get(page % pages.len().max(1));
    let rows = shown.map_or(1, Vec::len) as f64;
    let title_h = title.as_ref().map_or(0.0, |t| t.height);
    let height = title_h + gap + rows * pill_h + (rows - 1.0) * spacing;
    let top = view.y + (view.h - height) / 2.0;
    if let Some(title) = &title {
        let _ = title.draw(
            cx.context,
            view.x + (view.w - title.width) / 2.0,
            top,
            cx.text(),
        );
    }
    let mut y = top + title_h + gap;
    let Some(shown) = shown else {
        if let Some(words) = cx.line("No one to send it to now", Style::RowBody) {
            let _ = words.draw(
                cx.context,
                view.x + (view.w - words.width) / 2.0,
                y + (pill_h - words.height) / 2.0,
                cx.muted(),
            );
        }
        return;
    };
    let pill = |rect: Rect, ask: Ask| {
        let lit = if aimed == Some(&ask) {
            1.0
        } else {
            cx.hover(rect, super::HOVER)
        };
        cx.pill(
            rect,
            pill_h / 2.0,
            super::mix(cx.field(0.6), cx.solid(0.0), lit),
        );
        cx.target(rect, Action::Shelf(ask));
        if lit > 0.5 { cx.on_solid() } else { cx.text() }
    };
    for (index, row) in shown.iter().enumerate() {
        let turns = pages.len() > 1 && index + 1 == shown.len();
        let total = row.iter().map(|at| widths[*at]).sum::<f64>()
            + spacing * (row.len() - 1) as f64
            + if turns { spacing + more_w } else { 0.0 };
        let mut x = view.x + ((view.w - total) / 2.0).max(0.0);
        for at in row {
            let rect = Rect::new(x, y, widths[*at], pill_h);
            let ink = pill(rect, Ask::SendTo(peers[*at].to.clone()));
            cx.icon_in(
                peers[*at].icon,
                x + pad,
                y + (pill_h - icon) / 2.0,
                icon,
                ink,
            );
            if let Some(name) = &names[*at] {
                let _ = name.draw(
                    cx.context,
                    x + pad + icon + inner,
                    y + (pill_h - name.height) / 2.0,
                    ink,
                );
            }
            x += widths[*at] + spacing;
        }
        if turns {
            let ink = pill(Rect::new(x, y, more_w, pill_h), Ask::SendMore);
            if let Some(more) = &more {
                let _ = more.draw(cx.context, x + pad, y + (pill_h - more.height) / 2.0, ink);
            }
        }
        y += pill_h + spacing;
    }
}

/// `words` wrapped to `width` pixels in `format`, centred line by line, breaking inside a word only when it must.
fn wrapped(cx: &Cx, words: &str, format: &Format, width: f64) -> Option<Text> {
    let wide: Vec<u16> = words.encode_utf16().collect();
    unsafe {
        let layout: IDWriteTextLayout1 = cx
            .graphics
            .write
            .CreateTextLayout(&wide, format, width as f32, 1e5)
            .ok()?
            .cast()
            .ok()?;
        layout
            .SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK)
            .ok()?;
        layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER).ok()?;
        let mut metrics = Default::default();
        layout.GetMetrics(&mut metrics).ok()?;
        let mut first = [Default::default(); 1];
        let mut count = 0;
        let _ = layout.GetLineMetrics(Some(&mut first), &mut count);
        Some(Text {
            layout,
            width,
            height: f64::from(metrics.height),
            baseline: f64::from(first[0].baseline),
            words: Box::default(),
        })
    }
}

/// How many lines `text` takes.
fn lines(text: &Text) -> u32 {
    let mut count = 0;
    unsafe {
        let _ = text.layout.GetLineMetrics(None, &mut count);
    }
    count
}

/// Draws `draw` scaled by `scale` round (`mx`, `my`) and moved `dy` pixels down.
fn transformed(
    context: &ID2D1DeviceContext5,
    mx: f64,
    my: f64,
    scale: f64,
    dy: f64,
    draw: impl FnOnce(),
) {
    unsafe {
        let mut before = Matrix3x2::default();
        context.GetTransform(&mut before);
        let around = Matrix3x2::scale_around(
            scale as f32,
            scale as f32,
            Vector2 {
                x: mx as f32,
                y: my as f32,
            },
        );
        context.SetTransform(&(around * Matrix3x2::translation(0.0, dy as f32) * before));
        draw();
        context.SetTransform(&before);
    }
}

/// The zone's outline: 1 px dashes, 4 on and 3 off (as GTK draws a dashed border).
fn dashed(cx: &Cx, rounded: &D2D1_ROUNDED_RECT, ink: D2D1_COLOR_F) -> windows::core::Result<()> {
    if ink.a <= 0.0 {
        return Ok(());
    }
    unsafe {
        let factory: ID2D1Factory1 = cx.context.GetFactory()?.cast()?;
        let style = factory.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES1 {
                dashStyle: D2D1_DASH_STYLE_CUSTOM,
                miterLimit: 10.0,
                ..Default::default()
            },
            Some(&DASH),
        )?;
        let brush = paint::solid(cx.context, ink)?;
        cx.context
            .DrawRoundedRectangle(rounded, &brush, cx.scale as f32, &style);
    }
    Ok(())
}
