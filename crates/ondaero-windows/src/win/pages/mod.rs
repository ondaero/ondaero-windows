// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

pub mod apps;
pub mod calendar;
pub mod call;
pub mod devices;
pub mod home;
pub mod mixer;
pub mod music;
pub mod notifications;
pub mod reminders;
pub mod reply;
pub mod shelf;
pub mod timer;
pub mod usage;

use std::cell::RefCell;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext5;

use super::graphics::Graphics;
use super::icons::Icons;
use super::media::Command;
use super::paint::{self, Text, color};
use super::text::{Style, Texts};
use crate::look;

/// The pages, in Isle's own order (`page-order`'s description: home, music, notifications, focus, reminders, shelf,
/// calendar, apps, devices, usage), with their tab's icon and name (expanded.js's TABS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Call,
    Home,
    Music,
    Notifications,
    Timer,
    Reminders,
    Shelf,
    Calendar,
    Apps,
    Devices,
    Usage,
    /// Each app's own volume.
    Mixer,
    /// The answer to a phone's message (only while one is being answered).
    Reply,
}

impl Kind {
    /// Every page, in order.
    pub const ALL: [Kind; 13] = [
        Kind::Reply,
        Kind::Call,
        Kind::Home,
        Kind::Music,
        Kind::Mixer,
        Kind::Notifications,
        Kind::Timer,
        Kind::Reminders,
        Kind::Shelf,
        Kind::Calendar,
        Kind::Apps,
        Kind::Devices,
        Kind::Usage,
    ];

    /// The tab's icon.
    pub fn icon(self) -> &'static str {
        match self {
            Kind::Call => "isle-phone",
            Kind::Home => "isle-home",
            Kind::Music => "isle-music",
            Kind::Notifications => "isle-bell",
            Kind::Timer => "isle-timer",
            Kind::Reminders => "isle-tasks",
            Kind::Shelf => "isle-shelf",
            Kind::Calendar => "isle-calendar",
            Kind::Apps => "isle-apps",
            Kind::Devices => "isle-headphones",
            Kind::Usage => "isle-gauge",
            Kind::Mixer => "isle-output",
            Kind::Reply => "isle-reply",
        }
    }

    /// Its name in Settings' list of pages left out (GNOME's `hidden-pages`), for those that can be.
    pub fn setting(self) -> Option<&'static str> {
        match self {
            Kind::Home => Some("home"),
            Kind::Music => Some("music"),
            Kind::Notifications => Some("notifications"),
            Kind::Timer => Some("focus"),
            Kind::Reminders => Some("reminders"),
            Kind::Shelf => Some("shelf"),
            Kind::Calendar => Some("calendar"),
            Kind::Mixer => Some("mixer"),
            _ => None,
        }
    }

    /// Its name in `page-order` (the Call's tab has none: it comes first, and only during a call).
    pub fn order_name(self) -> Option<&'static str> {
        match self {
            Kind::Call | Kind::Reply => None,
            Kind::Apps => Some("apps"),
            Kind::Devices => Some("devices"),
            Kind::Usage => Some("usage"),
            other => other.setting(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Call => "Call",
            Kind::Home => "Home",
            Kind::Music => "Music",
            Kind::Notifications => "Notifications",
            Kind::Timer => "Timer",
            Kind::Reminders => "Tasks",
            Kind::Shelf => "Shelf",
            Kind::Calendar => "Calendar",
            Kind::Apps => "Apps",
            Kind::Devices => "Devices",
            Kind::Usage => "Usage",
            Kind::Mixer => "Mixer",
            Kind::Reply => "Reply",
        }
    }
}

/// A rectangle in the island's window, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    /// A square `size` wide round (`cx`, `cy`).
    pub fn around(cx: f64, cy: f64, w: f64, h: f64) -> Self {
        Self::new(cx - w / 2.0, cy - h / 2.0, w, h)
    }

    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    pub fn middle(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// As large again by `by` on every side.
    pub fn grown(&self, by: f64) -> Self {
        Self::new(
            self.x - by,
            self.y - by,
            self.w + 2.0 * by,
            self.h + 2.0 * by,
        )
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// What a click on a page asks for. (The pages still being built ask nothing yet.)
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    DeviceTask(String, u32),
    /// A task's reminder: the task ticked off (or back on), by its id on the hub, else here.
    TaskDone(String, u32, bool),
    /// The reminder told again in SNOOZE_MS.
    TaskLater(String, u32),
    /// A tab: its page.
    Tab(Kind),
    /// The header's gear: Settings.
    Settings,
    /// Files from people: the Tasks window's Files.
    PeopleFiles,
    /// The invitations under the bell in Tasks.
    Invites,
    /// What the assistants ask to do, in Tasks.
    Approvals,
    /// The task this person works on: paused, stopped, or opened in Tasks.
    MyTime(crate::my_time::Do),
    /// Words someone offers, by `people_files::key`: taken onto the clipboard.
    PeopleText(u64),
    Capture,
    /// The alert on show: the page it is about.
    OpenAlert,
    /// An update's alert: download and run the new version's setup.
    Update,
    /// The music: play or pause, the next or previous song, a place in it (a share of the way along).
    Media(Command),
    Seek(f64),
    /// The Music page's lyrics: their toggle, their pin, a line.
    Music(music::Ask),
    Timer(timer::Ask),
    Notifications(notifications::Ask),
    Reminders(reminders::Ask),
    Shelf(shelf::Ask),
    Calendar(calendar::Ask),
    Apps(apps::Ask),
    Devices(devices::Ask),
    Mixer(mixer::Ask),
    Reply(reply::Ask),
    Usage(usage::Ask),
    Call(call::Ask),
    /// The phone's incoming call: declined, through the hub.
    PhoneReject,
    /// The phone's incoming call answered, or its ringing quietened.
    PhoneAnswer,
    PhoneSilence,
    /// A phone message answered: its key on the phone, who it is from, and what they wrote.
    PhoneReply(String, String, String),
    /// A button of the alert on show that asks, by its place (decision.rs: armed, answered, then its own action).
    Decide(usize),
    /// An AI agent's ask answered, its window brought up, its Settings (win/agents).
    Agents(super::agents::Ask),
    /// The assistant: its ✦, its face, field and buttons.
    Assistant(super::voice::Ask),
}

/// What a page draws with, for one frame.
pub struct Cx<'a> {
    pub context: &'a ID2D1DeviceContext5,
    pub graphics: &'a Graphics,
    pub icons: &'a Icons,
    pub texts: &'a Texts,
    pub scale: f64,
    /// Glass (the frosted look): its words and buttons a step brighter, as the GNOME island's `.isle-translucent`.
    pub glass: bool,
    /// How far the page has faded in (it and its slide while the island opens or the tabs switch).
    pub alpha: f64,
    /// The pointer, in the window's pixels, while it is on the island; and whether a button is held.
    pub pointer: Option<(f64, f64)>,
    pub now: Instant,
    /// Where the clickable parts are: only those of a page fully shown.
    pub targets: &'a RefCell<Vec<(Rect, Action)>>,
    /// Whether this page is the one settled on screen (its parts can be clicked).
    pub live: bool,
    /// How far down it is drawn from where it is laid out (window px): the view sliding in or out as the island
    /// changes what it shows. What can be clicked moves with it.
    pub shift: f64,
    /// The pointer's light on what it is over, as it eases in and out.
    pub hovers: &'a RefCell<crate::motion::Hovers>,
    /// Whether the open island is a tall tab at the display's side (`layout::side`): its pages in a column.
    pub upright: bool,
}

/// `a` turning into `b` as `t` goes from 0 to 1.
pub fn mix(a: D2D1_COLOR_F, b: D2D1_COLOR_F, t: f64) -> D2D1_COLOR_F {
    let t = t.clamp(0.0, 1.0) as f32;
    D2D1_COLOR_F {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

/// How long the pointer's light takes to come and go on a button or a pill (`.isle-button`, `.isle-pill`, the output
/// and call buttons, a day, a tile, a segment, a card), on a tab (`.isle-tab`), and on a reminder's ring.
pub const HOVER: Duration = Duration::from_millis(120);
pub const HOVER_TAB: Duration = Duration::from_millis(150);
pub const HOVER_RING: Duration = Duration::from_millis(160);

/// A capsule's sides, its icon and the room after it; the height of one in a page's head and of a list's row.
pub const CAPSULE_SIDE: f64 = 12.0;
pub const CAPSULE_ICON: f64 = 14.0;
pub const CAPSULE_GAP: f64 = 6.0;
pub const CAPSULE: f64 = 28.0;
/// A switch: its size and its knob.
const SWITCH: (f64, f64) = (32.0, 20.0);
const SWITCH_KNOB: f64 = 14.0;
/// A slider's track and knob.
const SLIDER_TRACK: f64 = 4.0;
const SLIDER_KNOB: f64 = 12.0;
/// The room round the chosen one in a choice's capsule.
const CHOICE_INSET: f64 = 2.0;
/// An empty page's icon and the room under it.
const EMPTY_ICON: f64 = 24.0;
const EMPTY_GAP: f64 = 8.0;

/// Words on one line or more, each centred under the one before (`Cx::lines`).
pub struct Lines {
    lines: Vec<Text>,
    pub width: f64,
    pub height: f64,
}

impl Lines {
    fn of(lines: Vec<Text>) -> Self {
        Self {
            width: lines.iter().map(|line| line.width).fold(0.0, f64::max),
            height: lines.iter().map(|line| line.height).sum(),
            lines,
        }
    }

    pub fn draw(&self, context: &ID2D1DeviceContext5, x: f64, y: f64, ink: D2D1_COLOR_F) {
        let mut y = y;
        for line in &self.lines {
            let _ = line.draw(context, x + (self.width - line.width) / 2.0, y, ink);
            y += line.height;
        }
    }
}

impl Cx<'_> {
    /// `v` CSS pixels in the window's.
    pub fn px(&self, v: f64) -> f64 {
        v * self.scale
    }

    /// White at `opacity`, faded with the page; under a contrast theme words at full strength (`look::strength`),
    /// in its text colour (`paint::shown`).
    pub fn white(&self, opacity: f64) -> D2D1_COLOR_F {
        color(1.0, 1.0, 1.0, crate::look::strength(opacity) * self.alpha)
    }

    pub fn rgba(&self, [r, g, b]: [f64; 3], opacity: f64) -> D2D1_COLOR_F {
        color(r, g, b, opacity * self.alpha)
    }

    /// The island's words, and its quieter lines (4.5:1 on black, on a field and on glass over a white window).
    pub fn text(&self) -> D2D1_COLOR_F {
        self.rgba(look::TEXT, 1.0)
    }

    pub fn muted(&self) -> D2D1_COLOR_F {
        if self.glass || look::contrast().is_some() {
            self.white(look::GLASS_MUTED)
        } else {
            self.rgba(look::MUTED, 1.0)
        }
    }

    /// What groups something, `lit` (0 to 1) by the pointer or chosen among others.
    pub fn field(&self, lit: f64) -> D2D1_COLOR_F {
        if self.glass {
            self.white(0.08 + 0.09 * lit)
        } else {
            mix(self.rgba(look::FIELD, 1.0), self.rgba(look::LINE, 1.0), lit)
        }
    }

    /// The light of the pointer on what has no surface of its own.
    pub fn wash(&self, lit: f64) -> D2D1_COLOR_F {
        self.white(if self.glass { 0.1 } else { 0.08 } * lit)
    }

    /// A hairline between rows that need one, a bar's track, a ring's.
    pub fn hairline(&self) -> D2D1_COLOR_F {
        if self.glass {
            self.white(0.2)
        } else {
            self.rgba(look::LINE, 1.0)
        }
    }

    /// The chosen one's surface and the main button's, `lit` by the pointer, and what is written on it.
    pub fn solid(&self, lit: f64) -> D2D1_COLOR_F {
        mix(
            self.rgba(look::TEXT, 1.0),
            self.rgba(look::TEXT.map(|c| c * 0.88), 1.0),
            lit,
        )
    }

    pub fn on_solid(&self) -> D2D1_COLOR_F {
        self.rgba(look::ON_SOLID, 1.0)
    }

    /// `rgb` (what goes well or wrong, the accent) as words and icons in it read here: lighter on glass.
    pub fn tone(&self, rgb: [f64; 3]) -> D2D1_COLOR_F {
        self.rgba(if self.glass { look::on_glass(rgb) } else { rgb }, 1.0)
    }

    pub fn accent(&self) -> D2D1_COLOR_F {
        self.tone(look::accent())
    }

    /// `name`'s icon in `ink`.
    pub fn icon_in(&self, name: &'static str, x: f64, y: f64, size: f64, ink: D2D1_COLOR_F) {
        self.icons.draw_colored(
            self.context,
            name,
            x,
            y,
            size,
            f64::from(ink.a),
            [ink.r, ink.g, ink.b].map(f64::from),
        );
    }

    /// `text` in the middle of `rect`'s height, from `x`.
    pub fn at(&self, text: &Text, x: f64, rect: Rect, ink: D2D1_COLOR_F) {
        let y = rect.y + (rect.h - text.height) / 2.0;
        let _ = text.draw(self.context, x, y, ink);
    }

    pub fn line(&self, words: &str, style: Style) -> Option<Text> {
        self.texts.line(self.graphics, words, style).ok()
    }

    /// `words` within `width`: on one line where they fit, else on as many as they take.
    pub fn lines(&self, words: &str, style: Style, width: f64) -> Option<Lines> {
        let whole = self.line(words, style)?;
        if whole.width <= width {
            return Some(Lines::of(vec![whole]));
        }
        let words = crate::win::ru::tr(words);
        let mut lines = Vec::new();
        let mut row = String::new();
        for word in words.split_whitespace() {
            let longer = if row.is_empty() {
                word.to_owned()
            } else {
                format!("{row} {word}")
            };
            if !row.is_empty() && self.line(&longer, style)?.width > width {
                lines.push(self.line(&row, style)?);
                row = word.to_owned();
            } else {
                row = longer;
            }
        }
        lines.push(self.fitted(&row, style, width)?);
        Some(Lines::of(lines))
    }

    pub fn fitted(&self, words: &str, style: Style, width: f64) -> Option<Text> {
        self.texts.fitted(self.graphics, words, style, width).ok()
    }

    /// `name`'s white icon at `opacity`; under a contrast theme at full strength, in its text colour
    /// (`Icons::draw`).
    pub fn icon(&self, name: &'static str, x: f64, y: f64, size: f64, opacity: f64) {
        let opacity = crate::look::strength(opacity) * self.alpha;
        self.icons.draw(self.context, name, x, y, size, opacity);
    }

    /// Says `rect` asks for `action` when clicked (only on the page settled on screen).
    pub fn target(&self, rect: Rect, action: Action) {
        if self.live {
            self.targets.borrow_mut().push((
                Rect::new(rect.x, rect.y + self.shift, rect.w, rect.h),
                action,
            ));
        }
    }

    /// How lit `rect` is by the pointer (0 to 1): its background or border eases in and out over `length`, as
    /// GNOME's stylesheet transitions them; what is drawn over it (an icon, words) changes at once.
    pub fn hover(&self, rect: Rect, length: Duration) -> f64 {
        let spot = (
            rect.x.round() as i64,
            rect.y.round() as i64,
            rect.w.round() as i64,
            rect.h.round() as i64,
        );
        self.light(
            spot,
            self.hovered(rect),
            length,
            crate::motion::Curve::InOutQuad,
        )
    }

    /// How lit `spot` is (0 to 1), `on` or not, a change eased over `length` along `curve`: for what is kept by
    /// something other than where it is drawn (a tab, which widens as it opens).
    pub fn light(
        &self,
        spot: crate::motion::Spot,
        on: bool,
        length: Duration,
        curve: crate::motion::Curve,
    ) -> f64 {
        self.hovers
            .borrow_mut()
            .amount(spot, on, length, curve, self.now)
    }

    /// `rect`'s background as the pointer lights it: `fill(false)` turning into `fill(true)` as it eases in, and
    /// back (`.isle-button`'s 120 ms).
    pub fn hover_fill(&self, rect: Rect, fill: impl Fn(bool) -> D2D1_COLOR_F) -> D2D1_COLOR_F {
        mix(fill(false), fill(true), self.hover(rect, HOVER))
    }

    /// Whether the pointer is over `rect`.
    pub fn hovered(&self, rect: Rect) -> bool {
        self.live
            && self
                .pointer
                .is_some_and(|(x, y)| rect.contains(x, y - self.shift))
    }

    /// A small round button over what it is for (a file's corner, the assistant's face): solid enough to be seen on
    /// any picture, turning light under the pointer; all of it at `opacity`.
    pub fn corner_button(&self, rect: Rect, icon: &'static str, icon_size: f64, opacity: f64) {
        let lit = self.hover(rect, HOVER);
        let shown = |c: D2D1_COLOR_F| D2D1_COLOR_F {
            a: c.a * opacity as f32,
            ..c
        };
        let fill = mix(self.rgba(look::LINE, 1.0), self.solid(0.0), lit);
        self.pill(rect, rect.h / 2.0, shown(fill));
        let size = self.px(icon_size);
        let (x, y) = rect.middle();
        let ink = shown(if lit > 0.5 {
            self.on_solid()
        } else {
            self.text()
        });
        self.icon_in(icon, x - size / 2.0, y - size / 2.0, size, ink);
    }

    /// How wide a capsule is: its icon (or none) and its word.
    pub fn capsule_width(&self, icon: bool, word: &str) -> f64 {
        let word = self.line(word, Style::PillSmall).map_or(0.0, |w| w.width);
        let icon = if icon {
            CAPSULE_ICON + CAPSULE_GAP
        } else {
            0.0
        };
        (word + self.px(2.0 * CAPSULE_SIDE + icon)).ceil()
    }

    /// A button with a word: `solid` the one the page is for (or the chosen one), else a field's; grey and still when
    /// not `enabled`.
    #[allow(clippy::too_many_arguments)]
    pub fn capsule(
        &self,
        rect: Rect,
        icon: Option<&'static str>,
        word: &str,
        solid: bool,
        enabled: bool,
        action: Action,
    ) {
        let lit = if enabled {
            self.hover(rect, HOVER)
        } else {
            0.0
        };
        let (fill, ink) = match (solid, enabled) {
            (true, true) => (self.solid(lit), self.on_solid()),
            (_, false) => (self.field(0.0), self.muted()),
            (false, true) => (self.field(lit), self.text()),
        };
        self.pill(rect, rect.h.min(rect.w) / 2.0, fill);
        let size = self.px(CAPSULE_ICON);
        let before = if icon.is_some() {
            size + self.px(CAPSULE_GAP)
        } else {
            0.0
        };
        let room = rect.w - self.px(2.0 * CAPSULE_SIDE) - before;
        let Some(word) = self.fitted(word, Style::PillSmall, room.max(1.0) + 1.0) else {
            return;
        };
        let x = rect.x + (rect.w - before - word.width) / 2.0;
        if let Some(icon) = icon {
            self.icon_in(icon, x, rect.y + (rect.h - size) / 2.0, size, ink);
        }
        self.at(&word, x + before, rect, ink);
        if enabled {
            self.target(rect, action);
        }
    }

    /// How wide a choice of one among `words` is.
    pub fn choice_width(&self, words: &[&str]) -> f64 {
        words
            .iter()
            .filter_map(|word| self.line(word, Style::Segment))
            .map(|word| (word.width + self.px(2.0 * CAPSULE_SIDE)).ceil())
            .sum::<f64>()
            + self.px(2.0 * CHOICE_INSET)
    }

    /// One among a few, in one capsule from (`x`, `y`): the chosen one solid, as the tabs above. Its width.
    pub fn choice(&self, x: f64, y: f64, items: Vec<(&str, bool, Action)>) -> f64 {
        let words: Vec<&str> = items.iter().map(|(word, ..)| *word).collect();
        let inset = self.px(CHOICE_INSET);
        let all = Rect::new(x, y, self.choice_width(&words), self.px(CAPSULE));
        self.pill(all, all.h / 2.0, self.field(0.0));
        let mut x = x + inset;
        for (word, chosen, action) in items {
            let Some(word) = self.line(word, Style::Segment) else {
                continue;
            };
            let width = (word.width + self.px(2.0 * CAPSULE_SIDE)).ceil();
            let rect = Rect::new(x, y + inset, width, all.h - 2.0 * inset);
            let ink = if chosen {
                self.pill(rect, rect.h / 2.0, self.solid(0.0));
                self.on_solid()
            } else {
                let lit = self.hover(rect, HOVER);
                if lit > 0.0 {
                    self.pill(rect, rect.h / 2.0, self.wash(lit));
                }
                if self.hovered(rect) {
                    self.text()
                } else {
                    self.muted()
                }
            };
            self.at(&word, x + (width - word.width) / 2.0, rect, ink);
            if !chosen {
                self.target(rect, action);
            }
            x += width;
        }
        all.w
    }

    /// A share of something as a bar: its track, and `share` of it in `ink` (a round sliver at least).
    pub fn bar(&self, track: Rect, share: f64, ink: D2D1_COLOR_F) {
        let radius = track.h / 2.0;
        self.pill(track, radius, self.hairline());
        if share > 0.0 {
            let filled = (track.w * share.min(1.0)).round().clamp(track.h, track.w);
            self.pill(Rect { w: filled, ..track }, radius, ink);
        }
    }

    /// A level to set from `x0` to `x1` at `middle`: its track, what of it is on in `ink`, its knob; where it takes the
    /// pointer.
    pub fn slider(&self, (x0, x1): (f64, f64), middle: f64, share: f64, ink: D2D1_COLOR_F) -> Rect {
        let track = self.px(SLIDER_TRACK);
        let knob = self.px(SLIDER_KNOB);
        let line = Rect::new(x0, middle - track / 2.0, x1 - x0, track);
        self.pill(line, track / 2.0, self.hairline());
        let at = (x1 - x0) * share.clamp(0.0, 1.0);
        if at > 0.0 {
            self.pill(Rect { w: at, ..line }, track / 2.0, ink);
        }
        let reach = Rect::new(x0, middle, x1 - x0, 0.0).grown(self.px(10.0));
        let knob = knob + self.px(2.0) * self.hover(reach, HOVER);
        self.pill(Rect::around(x0 + at, middle, knob, knob), knob / 2.0, ink);
        reach
    }

    /// Something on or off (none: it can't be told, and not pressed): a row with its icon, its name and a switch, all of
    /// it pressed to flip it.
    pub fn switch_row(
        &self,
        row: Rect,
        icon: Option<&'static str>,
        name: &str,
        on: Option<bool>,
        action: Action,
    ) {
        let lit = if on.is_some() {
            self.hover(row, HOVER)
        } else {
            0.0
        };
        self.pill(row, row.h / 2.0, self.field(lit));
        let mut x = row.x + self.px(14.0);
        if let Some(icon) = icon {
            let size = self.px(16.0);
            let y = row.y + (row.h - size) / 2.0;
            self.icon_in(icon, x, y, size, self.muted());
            x += size + self.px(8.0);
        }
        let ink = if on.is_some() {
            self.text()
        } else {
            self.muted()
        };
        let (width, height) = (self.px(SWITCH.0), self.px(SWITCH.1));
        let track = Rect::new(
            row.right() - self.px(12.0) - width,
            row.y + (row.h - height) / 2.0,
            width,
            height,
        );
        let end = if on.is_some() {
            track.x - self.px(8.0)
        } else {
            row.right() - self.px(14.0)
        };
        if let Some(name) = self.fitted(name, Style::StepperName, (end - x).max(1.0)) {
            self.at(&name, x, row, ink);
        }
        let Some(on) = on else {
            return;
        };
        // Its knob slides as its track fills.
        let spot = (
            track.x.round() as i64,
            track.y.round() as i64,
            track.w.round() as i64,
            -1,
        );
        let slid = self.light(spot, on, HOVER, crate::motion::Curve::InOutQuad);
        self.pill(
            track,
            track.h / 2.0,
            mix(self.wash(0.0), self.solid(0.0), slid),
        );
        if slid < 1.0 {
            let edge = self.muted();
            let edge = D2D1_COLOR_F {
                a: edge.a * (1.0 - slid) as f32,
                ..edge
            };
            let at = [track.x, track.y, track.w, track.h];
            let _ = paint::outline_pill(self.context, at, track.h / 2.0, edge, self.px(1.5));
        }
        let knob = self.px(SWITCH_KNOB);
        let inset = (track.h - knob) / 2.0;
        let travel = track.w - knob - 2.0 * inset;
        self.pill(
            Rect::new(track.x + inset + travel * slid, track.y + inset, knob, knob),
            knob / 2.0,
            mix(self.muted(), self.on_solid(), slid),
        );
        self.target(row, action);
    }

    /// What a page says with nothing on it: its icon, a sentence and what to do about it, one under another in the
    /// middle of `area`; where the next thing may stand under them.
    pub fn empty(
        &self,
        area: Rect,
        icon: &'static str,
        title: &str,
        hint: &str,
        below: f64,
    ) -> f64 {
        let size = self.px(EMPTY_ICON);
        let width = area.w - self.px(24.0);
        let title = self.lines(title, Style::Title, width);
        let hint = (!hint.is_empty())
            .then(|| self.lines(hint, Style::Hint, width))
            .flatten();
        let height = size
            + self.px(EMPTY_GAP)
            + title.as_ref().map_or(0.0, |t| t.height)
            + hint.as_ref().map_or(0.0, |t| t.height + self.px(2.0))
            + below;
        let (middle, _) = area.middle();
        let mut y = (area.y + (area.h - height).max(0.0) / 2.0).round();
        self.icon_in(icon, middle - size / 2.0, y, size, self.muted());
        y += size + self.px(EMPTY_GAP);
        if let Some(title) = title {
            title.draw(self.context, middle - title.width / 2.0, y, self.text());
            y += title.height + self.px(2.0);
        }
        if let Some(hint) = hint {
            hint.draw(self.context, middle - hint.width / 2.0, y, self.muted());
            y += hint.height;
        }
        y
    }

    /// A rounded rectangle filled in `fill`.
    pub fn pill(&self, rect: Rect, radius: f64, fill: D2D1_COLOR_F) {
        let _ = paint::pill(self.context, rect.x, rect.y, rect.w, rect.h, radius, fill);
    }

    /// A round button: a field's surface, lighter under the pointer; its icon in the middle.
    pub fn round_button(&self, rect: Rect, icon: &'static str, icon_size: f64, action: Action) {
        let lit = self.hover(rect, HOVER);
        self.pill(rect, rect.h.min(rect.w) / 2.0, self.field(lit));
        let size = self.px(icon_size);
        let (cx, cy) = rect.middle();
        self.icon_in(icon, cx - size / 2.0, cy - size / 2.0, size, self.text());
        self.target(rect, action);
    }

    /// The same, solid: the one thing the page is for (Play).
    pub fn main_button(&self, rect: Rect, icon: &'static str, icon_size: f64, action: Action) {
        let lit = self.hover(rect, HOVER);
        self.pill(rect, rect.h.min(rect.w) / 2.0, self.solid(lit));
        let size = self.px(icon_size);
        let (cx, cy) = rect.middle();
        self.icon_in(
            icon,
            cx - size / 2.0,
            cy - size / 2.0,
            size,
            self.on_solid(),
        );
        self.target(rect, action);
    }

    /// A flat icon button (`.isle-button-flat`): no fill until the pointer is on it; its icon at `opacity`, white
    /// under the pointer.
    #[allow(clippy::too_many_arguments)]
    pub fn flat_button(
        &self,
        rect: Rect,
        icon: &'static str,
        icon_size: f64,
        opacity: f64,
        enabled: bool,
        action: Action,
    ) {
        let hover = enabled && self.hovered(rect);
        let lit = if enabled {
            self.hover(rect, HOVER)
        } else {
            0.0
        };
        if lit > 0.0 {
            self.pill(rect, rect.h.min(rect.w) / 2.0, self.wash(lit));
        }
        let size = self.px(icon_size);
        let (cx, cy) = rect.middle();
        let opacity = opacity * 0.4;
        let ink = if hover { self.text() } else { self.muted() };
        let ink = D2D1_COLOR_F {
            a: ink.a * if enabled { 1.0 } else { opacity as f32 },
            ..ink
        };
        self.icon_in(icon, cx - size / 2.0, cy - size / 2.0, size, ink);
        if enabled {
            self.target(rect, action);
        }
    }
}
