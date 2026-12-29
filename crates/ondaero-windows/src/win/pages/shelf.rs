// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

mod clips;
mod glow;
mod phone;

pub use self::clips::{ClipAsk, Need, REMOVE as CLIP_REMOVE};
pub use self::phone::{PhoneAsk, PhoneRow, Sharing};

use std::cell::{RefCell, RefMut};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use ondaero_core::shelf::ShelfItem;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_DASH_STYLE_CUSTOM,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES1, ID2D1Bitmap1, ID2D1DeviceContext5,
    ID2D1Factory1, ID2D1RenderTarget,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_EMERGENCY_BREAK, IDWriteTextLayout1,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Interface;
use windows_numerics::{Matrix3x2, Vector2};

use super::{Action, Cx, Rect};
use crate::drop_light::DropLight;
use crate::shelf::{self as rules, HintState, Refusal};
use crate::win::paint::{self, Format, Text, color};
use crate::win::shelf::previews::{Look, Made, Pixels};
use crate::win::text::Style;

/// The tabs' segmented control: 3 px round its segments, 2 between them; a segment 3 px above and below its word and 10
/// at its sides, 23 tall at 12 px (`.isle-segmented`, `.isle-segment`: "the filters and the tabs line up at 29").
const SEGMENTED_PADDING: f64 = 3.0;
const SEGMENTED_SPACING: f64 = 2.0;
const SEGMENT_PADDING: f64 = 10.0;
const SEGMENT_LINE: f64 = 17.0;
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
/// The plain file sign while a file's own look is read: 0.6 of the icon, at 160 of 255.
const FILE_SIGN: f64 = ICON * 0.6;
const FILE_SIGN_OPACITY: f64 = 160.0 / 255.0;
/// "Copied" over a preview: an 18 px check, shown this long, then fading over 200 ms (COPIED_MS).
const COPIED_ICON: f64 = 18.0;
const COPIED: Duration = Duration::from_millis(1100);
const COPIED_FADE: Duration = Duration::from_millis(200);
/// A new file drops into place (style.css's `arrive`, 560 ms), the ↓ fades with the pointer (SAVE_FADE_MS), the views
/// cross-fade (TAB_FADE_MS), a landing flashes the outline (LANDED_MS), the hint says a file was added (ADDED_MS).
const ARRIVE: Duration = Duration::from_millis(560);
const SAVE_FADE: Duration = Duration::from_millis(120);
const TAB_FADE: Duration = Duration::from_millis(150);
const LANDED: Duration = Duration::from_millis(650);
const ADDED: Duration = Duration::from_millis(2200);
/// The drop zone: its corners, its dashes, and its outline's and fill's white at rest, a file on its way, a file over
/// it (ZONE_RADIUS, DASH, ZONE); the light rising in it, blue into violet until the drop light gives its colours.
const ZONE_RADIUS: f64 = 16.0;
const DASH: [f32; 2] = [4.0, 3.0];
const ZONE_IDLE: (f64, f64) = (0.22, 0.025);
const ZONE_NEAR: (f64, f64) = (0.35, 0.035);
const ZONE_OVER: (f64, f64) = (0.65, 0.06);
const ZONE_GLOW_ALPHA: (f64, f64) = (0.45, 0.12);
const ZONE_REFUSED: [f64; 4] = [1.0, 0.36, 0.36, 0.6];
/// The empty shelf: a 24 px icon 4 px over its words, each 4 apart (`.isle-empty`, `.isle-empty-icon`).
const EMPTY_ICON: f64 = 24.0;
const EMPTY_SPACING: f64 = 4.0;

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
            fresh: Vec::new(),
            hover: RefCell::default(),
            names: RefCell::default(),
            name_format: RefCell::default(),
        }
    }
}

/// A transfer's card: wide enough for a name and its figures, as tall as a file's tile.
const TRANSFER_WIDTH: f64 = 176.0;
/// A transfer's card on a tall tab: its way, its name and how it stands, close together.
const UPRIGHT_TRANSFER: f64 = 96.0;
const TRANSFER_HEIGHT: f64 = 2.0 * TILE_PADDING + FRAME_HEIGHT + BOX_SPACING + NAME_LINES * 12.0;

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
            .min()
            .map(|at| at - now)
    }

    /// The island's light while a file comes in, inside its shape (left, right, top, corner radius, bottom, in
    /// pixels), `shown` as much as the open island is.
    pub fn draw_light(
        &self,
        context: &ID2D1DeviceContext5,
        (left, right, top, radius, bottom): (f64, f64, f64, f64, f64),
        scale: f64,
        glass: bool,
        shown: f64,
    ) {
        let now = self.ms(Instant::now());
        let mut light = self.light.borrow_mut();
        light.tick(now);
        let strength = light.strength(now) * shown.clamp(0.0, 1.0);
        if strength <= 0.0 {
            return;
        }
        let (time, level) = light.motion();
        let bloom = light.burst();
        let _ = glow::paint(
            context,
            &glow::Box {
                left,
                right,
                top,
                radius,
                height: bottom,
            },
            &light.shown_colors(),
            (time, level, bloom),
            strength,
            glass,
            scale,
        );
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
        let segment = cx.px(2.0 * 3.0 + SEGMENT_LINE);
        let height = segment + cx.px(2.0 * SEGMENTED_PADDING);
        let tabs = self.tabs();
        let labels: Vec<Option<Text>> = tabs
            .iter()
            .map(|tab| cx.line(tab.label(), Style::Small))
            .collect();
        let widths: Vec<f64> = labels
            .iter()
            .map(|label| label.as_ref().map_or(0.0, |l| l.width) + cx.px(2.0 * SEGMENT_PADDING))
            .collect();
        let width = widths.iter().sum::<f64>()
            + cx.px(SEGMENTED_SPACING) * (tabs.len().saturating_sub(1)) as f64
            + cx.px(2.0 * SEGMENTED_PADDING);
        let control = Rect::new(area.x, area.y, width, height);
        let channel = if cx.glass {
            cx.white(0.08)
        } else {
            cx.rgba([0.11, 0.11, 0.118], 1.0)
        };
        cx.pill(control, height / 2.0, channel);
        let mut x = control.x + cx.px(SEGMENTED_PADDING);
        let y = control.y + cx.px(SEGMENTED_PADDING);
        for ((tab, label), w) in tabs.iter().zip(labels).zip(widths) {
            let rect = Rect::new(x, y, w, segment);
            let checked = *tab == self.tab;
            let hover = !checked && cx.hovered(rect);
            let lit = cx.hover(rect, super::HOVER);
            if checked {
                segment_checked(cx, rect);
            } else if lit > 0.0 {
                cx.pill(
                    rect,
                    rect.h / 2.0,
                    cx.white(if cx.glass { 0.08 } else { 0.05 } * lit),
                );
            }
            if let Some(label) = label {
                let ink = if checked || hover {
                    cx.white(1.0)
                } else {
                    cx.white(if cx.glass { 0.73 } else { 0.6 })
                };
                let _ = label.draw(
                    cx.context,
                    rect.x + (rect.w - label.width) / 2.0,
                    rect.y + (rect.h - label.height) / 2.0,
                    ink,
                );
            }
            cx.target(rect, Action::Shelf(Ask::Tab(*tab)));
            x += w + cx.px(SEGMENTED_SPACING);
        }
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
            Tab::Clipboard => {
                self.clips
                    .draw_controls(cx, left, right, area.y + height / 2.0, height)
            }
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
                    let width = phone::pill_width(cx, "Clear");
                    let pill = phone::pill_height(cx);
                    let rect = Rect::new(right - width, middle - pill / 2.0, width, pill);
                    phone::pill_button(cx, rect, "Clear", false);
                    cx.target(rect, Action::Shelf(Ask::ClearTransfers));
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
                let width = phone::pill_width(cx, "Stop");
                let pill = phone::pill_height(cx);
                let rect = Rect::new(right - width, middle - pill / 2.0, width, pill);
                phone::pill_button(cx, rect, "Stop", false);
                cx.target(rect, Action::Shelf(Ask::Phone(PhoneAsk::Stop)));
            }
        }
        bar
    }

    /// Phone (`.isle-shelf-phone`): its icon and word, 5 px apart, 10 px in at the left and 12 at the right; its
    /// left edge.
    fn draw_phone_button(&self, cx: &Cx, right: f64, middle: f64) -> f64 {
        let Some(label) = cx.line("Phone", Style::Small) else {
            return right;
        };
        let icon = cx.px(13.0);
        let width = cx.px(10.0 + 13.0 + 5.0 + 12.0) + label.width;
        let height = phone::pill_height(cx);
        let rect = Rect::new(right - width, middle - height / 2.0, width, height);
        let fill = cx.hover_fill(rect, |hover| match (cx.glass, hover) {
            (true, false) => cx.white(0.14),
            (true, true) => cx.white(0.2),
            (false, false) => cx.rgba([0.173, 0.173, 0.18], 1.0),
            (false, true) => cx.rgba([0.227, 0.227, 0.235], 1.0),
        });
        cx.pill(rect, height / 2.0, fill);
        cx.icon(
            "isle-smartphone-symbolic",
            rect.x + cx.px(10.0),
            middle - icon / 2.0,
            icon,
            1.0,
        );
        let _ = label.draw(
            cx.context,
            rect.x + cx.px(10.0 + 13.0 + 5.0),
            middle - label.height / 2.0,
            cx.white(1.0),
        );
        cx.target(rect, Action::Shelf(Ask::Phone(PhoneAsk::Start)));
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
        // The names say what letting go does.
        let names = self.dropping && !self.targets.is_empty() && self.refusal().is_none();
        if words.is_empty() || names || right - left <= 0.0 {
            return;
        }
        let (style, ink) = if lit {
            (Style::Small, cx.white(1.0))
        } else {
            (
                Style::SmallQuiet,
                cx.white(if cx.glass { 0.7 } else { 0.55 }),
            )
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

    /// The Transfers tab: a card per file sent or received, the newest at the left, as many as fit; or words saying
    /// how to send one.
    fn draw_transfers(&self, cx: &Cx, view: Rect) {
        use crate::transfers::{State, Way};
        if self.transfers.is_empty() {
            let (Some(title), Some(hint)) = (
                cx.line("No transfers yet", Style::Title),
                cx.lines(
                    "Send a file from the Files tab, or share one from your phone",
                    Style::Hint,
                    view.w,
                ),
            ) else {
                return;
            };
            let icon = cx.px(EMPTY_ICON);
            let spacing = cx.px(EMPTY_SPACING);
            let (middle_x, middle_y) = view.middle();
            let mut y = middle_y - (icon + 3.0 * spacing + title.height + hint.height) / 2.0;
            cx.icon(
                "isle-send-symbolic",
                middle_x - icon / 2.0,
                y,
                icon,
                if cx.glass { 0.56 } else { 0.35 },
            );
            y += icon + 2.0 * spacing;
            let _ = title.draw(cx.context, middle_x - title.width / 2.0, y, cx.white(1.0));
            y += title.height + spacing;
            let _ = hint.draw(
                cx.context,
                middle_x - hint.width / 2.0,
                y,
                cx.white(if cx.glass { 0.67 } else { 0.5 }),
            );
            return;
        }
        let pad = cx.px(10.0);
        let gap = cx.px(TILE_SPACING);
        // One beside another, or on a tall tab one under another across it.
        let width = if cx.upright {
            view.w
        } else {
            cx.px(TRANSFER_WIDTH)
        };
        let height = if cx.upright {
            cx.px(UPRIGHT_TRANSFER)
        } else {
            view.h.min(cx.px(TRANSFER_HEIGHT))
        };
        let top = if cx.upright {
            view.y
        } else {
            view.y + (view.h - height) / 2.0
        };
        let (room, each) = if cx.upright {
            (view.h, height)
        } else {
            (view.w, width)
        };
        let fits = (((room + gap) / (each + gap)).floor() as usize).max(1);
        let accent = crate::look::accent();
        for (index, transfer) in self.transfers.iter().take(fits).enumerate() {
            let along = index as f64 * (each + gap);
            let card = if cx.upright {
                Rect::new(view.x, top + along, width, height)
            } else {
                Rect::new(view.x + along, top, width, height)
            };
            let openable = transfer.way == Way::In
                && transfer.state == State::Done
                && !transfer.path.is_empty();
            let fill = if openable {
                cx.hover_fill(card, |hover| cx.white(if hover { 0.12 } else { 0.07 }))
            } else {
                cx.white(0.07)
            };
            cx.pill(card, cx.px(TILE_RADIUS), fill);
            // Its way: a tinted disc with the send or save sign, the other device's name, and when.
            let disc = cx.px(22.0);
            let tint = match (transfer.state, transfer.way) {
                (State::Failed, _) => crate::look::RED,
                (_, Way::In) => crate::look::GREEN,
                (_, Way::Out) => accent,
            };
            let disc_rect = Rect::new(card.x + pad, card.y + pad, disc, disc);
            cx.pill(disc_rect, disc / 2.0, cx.rgba(tint, 0.85));
            let glyph = cx.px(12.0);
            cx.icon(
                if transfer.way == Way::Out {
                    "isle-send-symbolic"
                } else {
                    "isle-save-symbolic"
                },
                disc_rect.x + (disc - glyph) / 2.0,
                disc_rect.y + (disc - glyph) / 2.0,
                glyph,
                1.0,
            );
            let when = cx.line(&transfer_time(transfer.at), Style::SmallQuiet);
            let when_w = when.as_ref().map_or(0.0, |w| w.width);
            if let Some(when) = &when {
                let _ = when.draw(
                    cx.context,
                    card.right() - pad - when_w,
                    disc_rect.y + (disc - when.height) / 2.0,
                    cx.white(0.5),
                );
            }
            let arrow = if transfer.way == Way::Out {
                "\u{2192} "
            } else {
                "\u{2190} "
            };
            let peer_x = disc_rect.right() + cx.px(7.0);
            if let Some(peer) = cx.fitted(
                &format!("{arrow}{}", transfer.peer),
                Style::Small,
                (card.right() - pad - when_w - cx.px(6.0) - peer_x).max(0.0),
            ) {
                let _ = peer.draw(
                    cx.context,
                    peer_x,
                    disc_rect.y + (disc - peer.height) / 2.0,
                    cx.white(0.85),
                );
            }
            // Its name.
            let name_y = disc_rect.bottom() + cx.px(8.0);
            if let Some(name) = cx.fitted(&transfer.name, Style::RowTitle, card.w - 2.0 * pad) {
                let _ = name.draw(cx.context, card.x + pad, name_y, cx.white(1.0));
            }
            // How it stands: a bar and its figures while it goes, else its size and end.
            let bottom = card.bottom() - pad;
            match transfer.state {
                State::Going => {
                    let bar_h = cx.px(4.0);
                    let bar = Rect::new(card.x + pad, bottom - bar_h, card.w - 2.0 * pad, bar_h);
                    cx.pill(bar, bar_h / 2.0, cx.white(0.15));
                    let filled = (bar.w * transfer.fraction()).round();
                    if filled > 0.0 {
                        cx.pill(
                            Rect::new(bar.x, bar.y, filled, bar_h),
                            (bar_h / 2.0).min(filled / 2.0),
                            cx.rgba(tint, 1.0),
                        );
                    }
                    let words = format!(
                        "{} \u{b7} {}",
                        transfer.percent(),
                        if transfer.rate >= 1.0 {
                            format!("{}/s", crate::transfers::size_text(transfer.rate as u64))
                        } else {
                            crate::transfers::size_text(transfer.size)
                        }
                    );
                    if let Some(text) = cx.fitted(&words, Style::SmallQuiet, bar.w) {
                        let _ = text.draw(
                            cx.context,
                            bar.x,
                            bar.y - cx.px(5.0) - text.height,
                            cx.white(0.7),
                        );
                    }
                }
                State::Done | State::Failed => {
                    let (end, ink) = match (transfer.state, transfer.way) {
                        (State::Failed, Way::Out) => ("Not sent", cx.rgba(crate::look::RED, 1.0)),
                        (State::Failed, Way::In) => {
                            ("Not received", cx.rgba(crate::look::RED, 1.0))
                        }
                        (_, Way::Out) => ("Sent", cx.white(0.6)),
                        (_, Way::In) => ("Show in folder", cx.rgba(crate::look::GREEN, 1.0)),
                    };
                    let size = cx.line(
                        &crate::transfers::size_text(transfer.size),
                        Style::SmallQuiet,
                    );
                    let end = cx.fitted(
                        end,
                        Style::Small,
                        card.w - 2.0 * pad - size.as_ref().map_or(0.0, |s| s.width) - cx.px(8.0),
                    );
                    if let Some(size) = &size {
                        let _ = size.draw(
                            cx.context,
                            card.x + pad,
                            bottom - size.height,
                            cx.white(0.5),
                        );
                    }
                    if let Some(end) = &end {
                        let _ = end.draw(
                            cx.context,
                            card.right() - pad - end.width,
                            bottom - end.height,
                            ink,
                        );
                    }
                }
            }
            if openable {
                cx.target(card, Action::Shelf(Ask::Show(transfer.path.clone())));
            }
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
            cx.pill(tile, cx.px(TILE_RADIUS), cx.white(0.1 * lit));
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
        // × always there, its centre a few pixels inside the preview's corner; ↓ mirrored, under the pointer.
        let corner = (TILE_WIDTH - PREVIEW) / 2.0 + PREVIEW - REMOVE + 6.0;
        let remove = Rect::new(
            tile.x + cx.px(corner),
            frame_top,
            cx.px(REMOVE),
            cx.px(REMOVE),
        );
        disc_button(cx, remove, "isle-close-symbolic", 1.0);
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
            if opacity > 0.0 {
                disc_button(cx, save, "isle-save-symbolic", opacity);
            }
            if hover {
                cx.target(save, Action::Shelf(Ask::Save(item.uri.clone())));
            }
        }
        // ➚ under the pointer, at the preview's lower right: to another device.
        if self.sending.is_none() {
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
                disc_button(cx, send, "isle-send-symbolic", opacity);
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
                cx.white(1.0),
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
                    let grey = if cx.glass {
                        cx.white(0.1)
                    } else {
                        cx.rgba([0.173, 0.173, 0.18], 1.0)
                    };
                    cx.pill(square, cx.px(PREVIEW_RADIUS), grey);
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
                cx.icon(
                    "isle-file",
                    mx - size / 2.0,
                    my - size / 2.0,
                    size,
                    FILE_SIGN_OPACITY,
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
        let (Some(title), Some(hint)) = (
            cx.line(title, Style::Title),
            cx.lines(hint, Style::Hint, view.w - cx.px(24.0)),
        ) else {
            return;
        };
        let icon = cx.px(EMPTY_ICON);
        let spacing = cx.px(EMPTY_SPACING);
        let height = icon + spacing + spacing + title.height + spacing + hint.height;
        let (middle_x, middle_y) = view.middle();
        let mut y = middle_y - height / 2.0;
        cx.icon(
            "isle-shelf",
            middle_x - icon / 2.0,
            y,
            icon,
            if cx.glass { 0.56 } else { 0.35 },
        );
        y += icon + spacing + spacing;
        let _ = title.draw(cx.context, middle_x - title.width / 2.0, y, cx.white(1.0));
        y += title.height + spacing;
        let _ = hint.draw(
            cx.context,
            middle_x - hint.width / 2.0,
            y,
            cx.white(if cx.glass { 0.67 } else { 0.5 }),
        );
    }

    /// The drop zone (files.js's `_paintZone`): a rounded area, its fill and the light rising in it, its dashed
    /// outline; at rest only on an empty shelf, and a landing's white flash over files.
    fn draw_zone(&self, cx: &Cx, view: Rect) {
        let landed = self
            .landed_at
            .map(|at| 1.0 - ease_out(progress(cx.now, at, LANDED)))
            .unwrap_or(0.0)
            .max(0.0);
        let zone = self.dropping || self.items.is_empty();
        if !zone && landed <= 0.0 {
            return;
        }
        let refused = self.refused();
        let level = self.light.borrow().motion().1;
        let t = if refused { 0.0 } else { level.min(1.0) };
        let from = if self.dropping { ZONE_NEAR } else { ZONE_IDLE };
        let line = from.0 + (ZONE_OVER.0 - from.0) * t;
        let fill = from.1 + (ZONE_OVER.1 - from.1) * t;
        let inset = 0.5 * cx.scale;
        let radius = (cx.px(ZONE_RADIUS).min(view.w / 2.0).min(view.h / 2.0) - inset).max(0.0);
        let rounded = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: (view.x + inset) as f32,
                top: (view.y + inset) as f32,
                right: (view.right() - inset) as f32,
                bottom: (view.bottom() - inset) as f32,
            },
            radiusX: radius as f32,
            radiusY: radius as f32,
        };
        unsafe {
            if zone {
                if let Ok(brush) = paint::solid(cx.context, cx.white(fill)) {
                    cx.context.FillRoundedRectangle(&rounded, &brush);
                }
                if t > 0.0 {
                    let colors = self.light.borrow().shown_colors();
                    let _ = rising_glow(cx, view, &rounded, [colors[0], colors[2]], t);
                }
            }
            let ink = if refused && self.dropping {
                let [r, g, b, a] = ZONE_REFUSED;
                cx.rgba([r, g, b], a)
            } else {
                cx.white((if zone { line } else { 0.0 }).max(0.9 * landed))
            };
            let _ = dashed(cx, &rounded, ink);
        }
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

/// The chosen segment: a raised pill, lit from above with a soft shadow beneath (`.isle-segment:checked`); on glass
/// a frosted one.
fn segment_checked(cx: &Cx, rect: Rect) {
    let shadow = Rect::new(rect.x, rect.y + cx.px(1.0), rect.w, rect.h);
    cx.pill(
        shadow,
        shadow.h / 2.0,
        cx.rgba([0.0, 0.0, 0.0], if cx.glass { 0.15 } else { 0.3 }),
    );
    if cx.glass {
        cx.pill(rect, rect.h / 2.0, cx.white(0.24));
    } else {
        let _ = paint::gradient_pill(
            cx.context,
            [rect.x, rect.y, rect.w, rect.h],
            rect.h / 2.0,
            cx.rgba(
                [
                    0x4a as f64 / 255.0,
                    0x4a as f64 / 255.0,
                    0x4d as f64 / 255.0,
                ],
                1.0,
            ),
            cx.rgba(
                [
                    0x3a as f64 / 255.0,
                    0x3a as f64 / 255.0,
                    0x3c as f64 / 255.0,
                ],
                1.0,
            ),
        );
    }
}

/// The strip over the files: the file's name, a pill for each device online and each person, and × to close it.
fn draw_sending(cx: &Cx, view: Rect, sending: &Sending, page: usize) {
    // The files dimmed behind it, the whole strip taking clicks (none reach a tile under it).
    cx.pill(view, cx.px(TILE_RADIUS), cx.rgba([0.0, 0.0, 0.0], 0.82));
    cx.target(view, Action::Shelf(Ask::SendCancel));
    let title = format!(
        "{} \u{201C}{}\u{201D}",
        super::super::ru::tr("Send"),
        sending.name
    );
    draw_names(cx, view, &title, &sending.peers, page, None);
    let close = Rect::new(
        view.right() - cx.px(30.0),
        view.y + cx.px(8.0),
        cx.px(22.0),
        cx.px(22.0),
    );
    disc_button(cx, close, "isle-close-symbolic", 1.0);
    cx.target(close, Action::Shelf(Ask::SendCancel));
}

/// `title` over a pill for each of `peers`, in rows that stay within `view`, with a button for the rest; `aimed`
/// lit (the pointer tells nothing of itself during a drag).
fn draw_names(cx: &Cx, view: Rect, title: &str, peers: &[Peer], page: usize, aimed: Option<&Ask>) {
    let title = cx.fitted(title, Style::RowTitle, view.w - cx.px(90.0));
    let pill_h = cx.px(30.0);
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
            cx.white(1.0),
        );
    }
    let mut y = top + title_h + gap;
    let Some(shown) = shown else {
        if let Some(words) = cx.line("No one to send it to now", Style::RowBody) {
            let _ = words.draw(
                cx.context,
                view.x + (view.w - words.width) / 2.0,
                y + (pill_h - words.height) / 2.0,
                cx.white(0.55),
            );
        }
        return;
    };
    let accent = crate::look::accent();
    let pill = |rect: Rect, ask: Ask| {
        let lit = if aimed == Some(&ask) {
            1.0
        } else {
            cx.hover(rect, super::HOVER)
        };
        cx.pill(rect, pill_h / 2.0, cx.rgba(accent, 0.28 + 0.5 * lit));
        cx.target(rect, Action::Shelf(ask));
    };
    for (index, row) in shown.iter().enumerate() {
        let turns = pages.len() > 1 && index + 1 == shown.len();
        let total = row.iter().map(|at| widths[*at]).sum::<f64>()
            + spacing * (row.len() - 1) as f64
            + if turns { spacing + more_w } else { 0.0 };
        let mut x = view.x + ((view.w - total) / 2.0).max(0.0);
        for at in row {
            let rect = Rect::new(x, y, widths[*at], pill_h);
            pill(rect, Ask::SendTo(peers[*at].to.clone()));
            cx.icon(
                peers[*at].icon,
                x + pad,
                y + (pill_h - icon) / 2.0,
                icon,
                1.0,
            );
            if let Some(name) = &names[*at] {
                let _ = name.draw(
                    cx.context,
                    x + pad + icon + inner,
                    y + (pill_h - name.height) / 2.0,
                    cx.white(1.0),
                );
            }
            x += widths[*at] + spacing;
        }
        if turns {
            pill(Rect::new(x, y, more_w, pill_h), Ask::SendMore);
            if let Some(more) = &more {
                let _ = more.draw(
                    cx.context,
                    x + pad,
                    y + (pill_h - more.height) / 2.0,
                    cx.white(1.0),
                );
            }
        }
        y += pill_h + spacing;
    }
}

/// A small round button over a tile's corner (`.isle-shelf-remove`): grey, lighter under the pointer, its icon
/// 10 px, all at `opacity`.
fn disc_button(cx: &Cx, rect: Rect, icon: &'static str, opacity: f64) {
    let grey = |hover: bool| {
        let [r, g, b]: [u8; 3] = if hover {
            [0x5a, 0x5a, 0x5e]
        } else {
            [0x3a, 0x3a, 0x3c]
        };
        cx.rgba(
            [
                f64::from(r) / 255.0,
                f64::from(g) / 255.0,
                f64::from(b) / 255.0,
            ],
            opacity,
        )
    };
    cx.pill(rect, rect.h / 2.0, cx.hover_fill(rect, grey));
    let size = cx.px(REMOVE_ICON);
    let (mx, my) = rect.middle();
    cx.icon(icon, mx - size / 2.0, my - size / 2.0, size, opacity);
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

/// The light rising inside the zone from below its bottom edge, in the light's first colour into its last, `t` as
/// strong.
fn rising_glow(
    cx: &Cx,
    view: Rect,
    rounded: &D2D1_ROUNDED_RECT,
    [inner, outer]: [[f64; 3]; 2],
    t: f64,
) -> windows::core::Result<()> {
    let stop = |position: f32, rgb: [f64; 3], alpha: f64| D2D1_GRADIENT_STOP {
        position,
        color: color(rgb[0], rgb[1], rgb[2], alpha * cx.alpha),
    };
    let stops = [
        stop(0.0, inner, ZONE_GLOW_ALPHA.0 * t),
        stop(0.55, outer, ZONE_GLOW_ALPHA.1 * t),
        stop(1.0, [0.0; 3], 0.0),
    ];
    unsafe {
        let target: ID2D1RenderTarget = cx.context.cast()?;
        let collection =
            target.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let radius = (view.w * 0.55) as f32;
        let brush = cx.context.CreateRadialGradientBrush(
            &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 {
                    x: (view.x + view.w / 2.0) as f32,
                    y: (view.y + view.h * 1.3) as f32,
                },
                gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
                radiusX: radius,
                radiusY: radius,
            },
            None,
            &collection,
        )?;
        cx.context.FillRoundedRectangle(rounded, &brush);
    }
    Ok(())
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
