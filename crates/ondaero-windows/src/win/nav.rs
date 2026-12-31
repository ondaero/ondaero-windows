// SPDX-License-Identifier: GPL-3.0-or-later

//! What Tasks and Settings draw alike, so Ondaero's one window looks like one app in both: the navigation on the
//! left (its header with the collapse button, its items, section labels and separators, the other half pinned at its
//! foot), the page's title, the cards rows sit in, and an empty page's picture and words. The measures are in pixels
//! at 96 DPI; each window scales them by its own DPI. Where things go is worked out apart from drawing them
//! (`Column`, `foot`, `hit`), so both halves place, draw and hit-test the navigation the same way.

use std::sync::atomic::{AtomicU8, Ordering};

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext5;
use windows::core::Result;

use crate::settings::{WINDOW_COLORS, WindowColor};

use super::graphics::Graphics;
use super::icons::Icons;
use super::paint::{self, Format, Text};
use super::settings_window::{Palette, dark_mode, high_contrast, ring};

pub mod blocks;

/// The window's colour as chosen (`set_color`), one of `settings::WINDOW_COLORS` by its place there.
static COLOR: AtomicU8 = AtomicU8::new(0);

/// The colour both halves of the window take, as Settings has it.
pub fn set_color(color: WindowColor) {
    let at = WINDOW_COLORS.iter().position(|c| *c == color).unwrap_or(0);
    COLOR.store(at as u8, Ordering::Relaxed);
}

/// The colour chosen.
pub fn chosen_color() -> WindowColor {
    WINDOW_COLORS[usize::from(COLOR.load(Ordering::Relaxed)).min(WINDOW_COLORS.len() - 1)]
}

/// `color` as the window shows it, light or dark: dark or light enough to read as words on its cards.
pub fn shown_color(color: WindowColor, dark: bool) -> [f64; 3] {
    let given = match color {
        WindowColor::Ondaero => return rgb(if dark { 0x98_a1_ff } else { 0x46_50_c4 }),
        WindowColor::Windows => {
            let c = super::settings_window::accent_for(dark);
            [c.r, c.g, c.b].map(f64::from)
        }
        _ => rgb(color.rgb().unwrap_or(0x50_5a_ca)),
    };
    readable(given, dark)
}

fn rgb(hex: u32) -> [f64; 3] {
    [hex >> 16 & 255, hex >> 8 & 255, hex & 255].map(|c| f64::from(c) / 255.0)
}

fn mixed(from: [f64; 3], to: [f64; 3], t: f64) -> [f64; 3] {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * t)
}

/// How far apart two colours are to the eye (WCAG's contrast): 4.5 and more reads as small words.
fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (a, b) = (crate::look::luminance(a), crate::look::luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `color` moved towards black (white in the dark) by as little as makes it read on the window's own colour, a
/// chosen item's tint (`TINT` of it) included.
fn readable(color: [f64; 3], dark: bool) -> [f64; 3] {
    let end = if dark { [1.0; 3] } else { [0.0; 3] };
    let mut t = 0.0;
    loop {
        let now = mixed(color, end, t);
        if t >= 1.0 || contrast(now, mixed(ground(dark), now, TINT)) >= 4.5 {
            return now;
        }
        t += 0.02;
    }
}

/// The ground a colour is hardest to read on: a block in the dark, the window itself in the light.
fn ground(dark: bool) -> [f64; 3] {
    rgb(if dark { 0x212329 } else { 0xf3f3f1 })
}

/// How much of the colour is in what is chosen, over the window's own.
const TINT: f64 = 0.14;

/// What is drawn on black, whatever the theme: `ui`'s accent as the dark window has it.
fn island_colors(ui: &Palette) -> Palette {
    let ink = |c: [f64; 3]| paint::color(c[0], c[1], c[2], 1.0);
    let hex = |hex: u32| ink(rgb(hex));
    let night = window_colors(true);
    Palette {
        background: ui.island,
        surface: ui.island,
        card: ui.island,
        raised: night.raised,
        control: ui.island_field,
        text: ui.island_text,
        muted: ui.island_muted,
        secondary: ui.island_muted,
        line: ui.island_line,
        stroke: ui.island_line,
        separator: ui.island_line,
        solid: ui.island_text,
        on_solid: hex(0x000000),
        accent: night.accent,
        on_nav: night.accent,
        on_accent: night.on_accent,
        success: hex(0x45d19f),
        danger: hex(0xff827d),
        focus: ui.island_text,
        focus_inner: ui.island,
        ..night
    }
}

/// The Island look's surfaces, shared by Tasks, Settings and Welcome. System high contrast takes priority.
pub fn window_colors(dark: bool) -> Palette {
    let mut ui = super::settings_window::palette(dark, super::settings_window::accent());
    if high_contrast() {
        return ui;
    }
    let ink = |hex: u32| {
        paint::color(
            ((hex >> 16) & 255) as f64 / 255.,
            ((hex >> 8) & 255) as f64 / 255.,
            (hex & 255) as f64 / 255.,
            1.,
        )
    };
    let pair = |night, day| ink(if dark { night } else { day });
    let breath = |a: f32| D2D1_COLOR_F {
        a,
        ..pair(0xf4f4f6, 0x141414)
    };
    ui.background = pair(0x17181d, 0xf3f3f1);
    ui.surface = pair(0x212329, 0xffffff);
    ui.raised = pair(0x2b2d35, 0xffffff);
    ui.text = pair(0xf4f4f6, 0x141414);
    ui.muted = pair(0xa6a8b3, 0x605f5b);
    ui.line = pair(0x30323a, 0xdddcd7);
    ui.success = pair(0x45d19f, 0x147956);
    ui.danger = pair(0xff827d, 0xc4281c);
    ui.solid = ui.text;
    ui.on_solid = pair(0x17181d, 0xffffff);
    ui.island = ink(0x000000);
    ui.island_text = ink(0xf4f4f6);
    ui.island_muted = ink(0xb9bac4);
    ui.island_line = ink(0x2a2b31);
    ui.island_field = ink(0x1a1b20);
    ui.card = ui.surface;
    ui.secondary = ui.muted;
    ui.stroke = ui.line;
    ui.separator = ui.line;
    ui.control = pair(0x2b2d35, 0xf3f3f1);
    ui.nav_hover = breath(0.06);
    ui.card_hover = breath(0.06);
    ui.focus = ui.text;
    ui.focus_inner = ui.background;
    let accent = shown_color(chosen_color(), dark);
    let color = |c: [f64; 3]| paint::color(c[0], c[1], c[2], 1.0);
    ui.accent = color(accent);
    ui.on_nav = ui.accent;
    ui.nav_on = D2D1_COLOR_F {
        a: TINT as f32,
        ..ui.accent
    };
    let night = rgb(0x141414);
    ui.on_accent = color(if contrast(accent, [1.0; 3]) >= contrast(accent, night) {
        [1.0; 3]
    } else {
        night
    });
    ui
}

/// The navigation's width, and its width with icons alone (collapsed, or in a narrow window).
pub const WIDTH: f64 = 240.0;
pub const MINI: f64 = 56.0;
/// Below this window width the navigation shows its icons alone.
pub const NARROW: f64 = 820.0;
/// An item: its height, the gap under it, its inset from the navigation's edges, its icon and its corners (a
/// button's and a field's too).
pub const ITEM: f64 = 34.0;
pub const GAP: f64 = 2.0;
pub const INSET: f64 = 8.0;
pub const ICON: f64 = 18.0;
pub const RADIUS: f64 = blocks::FIELD_RADIUS;
/// Where an item's icon and its words start, from its left: every icon's middle is under the collapse button's (28 from
/// the window's edge, collapsed or not), and all words, the header's too, start 50 from it.
const GLYPH: f64 = 11.0;
const WORDS: f64 = 42.0;
/// A button's, a choice's and a field's height in a row or a card.
pub const CONTROL: f64 = blocks::ROW;
/// The header: the collapse button's top, and where the items start under it.
pub const TOP: f64 = 12.0;
pub const FIRST: f64 = 56.0;
/// A section label: the room above it and its own height.
pub const LABEL_ABOVE: f64 = 14.0;
pub const LABEL: f64 = 28.0;

/// The foot, where the window's other half is: a separator and one item.
pub const FOOT: f64 = ITEM + 17.0;

/// The page: its left (after the navigation) and top, its title's and subtitle's place, and its cards.
pub const PAGE_LEFT: f64 = 24.0;
pub const PAGE_TOP: f64 = 16.0;
pub const SUBTITLE_AT: f64 = 48.0;
pub const CARD_RADIUS: f64 = blocks::BLOCK_RADIUS;

/// The theme both halves draw in: 0 as Windows has it, 1 light, 2 dark (Tasks' own Theme preference).
static THEME: AtomicU8 = AtomicU8::new(0);

/// Light or dark as chosen in Tasks (`None`: as Windows has it), for both halves.
pub fn set_dark(dark: Option<bool>) {
    let theme = match dark {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    THEME.store(theme, Ordering::Relaxed);
}

/// Whether the window is drawn dark (never in high contrast, whose colours are the user's own).
pub fn dark() -> bool {
    match THEME.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => dark_mode(),
    }
}

/// The navigation's width in pixels.
pub fn width(mini: bool, s: f64) -> f64 {
    if mini { MINI * s } else { WIDTH * s }
}

/// The collapse button in the header.
pub fn collapse_button(s: f64) -> [f64; 4] {
    [10.0 * s, TOP * s, 36.0 * s, 32.0 * s]
}

/// The part between the header and the foot, where the items scroll (`width` × `height` the navigation's own).
pub fn body(width: f64, height: f64, s: f64) -> [f64; 4] {
    let top = (FIRST - 4.0) * s;
    [0.0, top, width, (height - top - FOOT * s).max(0.0)]
}

/// The foot: its separator, and its item.
pub fn foot(width: f64, height: f64, s: f64) -> ([f64; 4], [f64; 4]) {
    let top = height - FOOT * s;
    (
        [(INSET + 8.0) * s, top, width - 2.0 * (INSET + 8.0) * s, s],
        [INSET * s, top + 8.0 * s, width - 2.0 * INSET * s, ITEM * s],
    )
}

/// The navigation's items, labels and separators placed one under another, from `top`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Column {
    pub y: f64,
    x: f64,
    w: f64,
    s: f64,
}

impl Column {
    pub fn new(width: f64, top: f64, s: f64) -> Self {
        Self {
            y: top,
            x: INSET * s,
            w: width - 2.0 * INSET * s,
            s,
        }
    }

    /// The next item's place.
    pub fn item(&mut self) -> [f64; 4] {
        let r = [self.x, self.y, self.w, ITEM * self.s];
        self.y += (ITEM + GAP) * self.s;
        r
    }

    /// The next section label's place (room left above it).
    pub fn label(&mut self) -> [f64; 4] {
        self.y += LABEL_ABOVE * self.s;
        let r = [self.x, self.y, self.w, LABEL * self.s];
        self.y += (LABEL + GAP) * self.s;
        r
    }

    /// Room of `height` pixels for something else (a field, a note): where it starts.
    pub fn room(&mut self, height: f64) -> f64 {
        let at = self.y;
        self.y += height;
        at
    }
}

/// Which of `rects` (`x`, `y`) is on, the last drawn first (as what is drawn over wins).
pub fn hit(rects: &[[f64; 4]], x: f64, y: f64) -> Option<usize> {
    rects
        .iter()
        .rposition(|r| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3])
}

/// What draws the shared parts: the window's context, its graphics and icons, colours, scale and fonts.
pub struct Ink<'a> {
    pub c: &'a ID2D1DeviceContext5,
    pub g: &'a Graphics,
    pub icons: &'a Icons,
    pub ui: Palette,
    pub s: f64,
    pub f: &'a Fonts,
}

/// The fonts of the shared parts (Segoe UI Variable, as Windows 11's own apps).
pub struct Fonts {
    /// A page's title.
    pub title: Format,
    /// A section label, a group's heading.
    pub head: Format,
    /// An item's words, a row's.
    pub body: Format,
    /// A count, a subtitle.
    pub small: Format,
    /// The Island look's page title, a block's heading, what is chosen, a label of the rail, a person's letters.
    pub page: Format,
    pub block: Format,
    pub strong: Format,
    pub label: Format,
    pub initials: Format,
}

impl Fonts {
    pub(super) fn list_glyph(&self, graphics: &Graphics, symbol: &str, scale: f64) -> Option<Text> {
        // Segoe UI Emoji has a wider advance than its em size. At body size
        // the visible glyph lines up with the 18 DIP navigation icons.
        let text = Text::new(graphics, symbol, &self.body, 0.).ok()?;
        (text.width <= (ICON + 4.) * scale).then_some(text)
    }

    pub fn new(graphics: &Graphics, s: f64) -> Result<Self> {
        let font = |size: f64, weight: f32| graphics.system_text((size * s) as f32, weight);
        Ok(Self {
            title: font(22.0, 600.0)?,
            head: font(13.0, 600.0)?,
            body: font(14.0, 400.0)?,
            small: font(12.0, 400.0)?,
            page: graphics.display_text((32.0 * s) as f32, 600.0)?,
            block: font(16.0, 600.0)?,
            strong: font(14.0, 600.0)?,
            label: font(12.0, 600.0)?,
            initials: font(9.0, 600.0)?,
        })
    }
}

/// How an item or row is: the one chosen, under the pointer, pressed, with the keyboard's focus (its ring showing).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct State {
    pub selected: bool,
    pub hover: bool,
    pub pressed: bool,
    pub focus: bool,
}

/// An item of the navigation.
#[derive(Debug, Clone, Copy)]
pub struct Item<'a> {
    pub icon: &'static str,
    pub words: &'a str,
    /// A count after its words (open tasks); none or 0 shows nothing.
    pub count: Option<usize>,
    /// Its end is kept free for its menu's ⋯.
    pub menu: bool,
    /// How deep it sits (a board within a board).
    pub depth: u8,
}

impl Ink<'_> {
    fn fill(&self, r: [f64; 4], radius: f64, ink: D2D1_COLOR_F) {
        let _ = paint::pill(self.c, r[0], r[1], r[2], r[3], radius, ink);
    }

    /// An icon in `ink` (a line icon, as GNOME's and Windows 11's navigation have).
    pub fn icon(&self, name: &'static str, x: f64, y: f64, size: f64, ink: D2D1_COLOR_F) {
        self.icons.draw_colored(
            self.c,
            name,
            x,
            y,
            size,
            f64::from(ink.a),
            [f64::from(ink.r), f64::from(ink.g), f64::from(ink.b)],
        );
    }

    /// Words from `x`, in the middle of `r`'s height, cut short past `most`; their width.
    pub fn words(
        &self,
        words: &str,
        font: &Format,
        x: f64,
        r: [f64; 4],
        ink: D2D1_COLOR_F,
        most: f64,
    ) -> f64 {
        if most <= 0.0 {
            return 0.0;
        }
        match Text::fitted(self.g, words, font, 0.0, most) {
            Ok(t) => {
                let _ = t.draw(self.c, x, r[1] + (r[3] - t.height) / 2.0, ink);
                t.width.min(most)
            }
            Err(_) => 0.0,
        }
    }

    /// Words ending at `right`, in the middle of `r`'s height.
    /// The room a count's pill takes after the words; none for 0.
    pub fn count_room(&self, count: usize) -> f64 {
        if count == 0 {
            return 0.0;
        }
        let s = self.s;
        Text::new(self.g, &count.to_string(), &self.f.small, 0.0)
            .map_or(0.0, |t| (t.width + 12.0 * s).max(20.0 * s) + 8.0 * s)
    }

    /// The count in its pill, after words that end at `x`.
    pub fn count(&self, count: usize, x: f64, r: [f64; 4], chosen: bool) {
        let (s, ui) = (self.s, &self.ui);
        let room = self.count_room(count);
        if room == 0.0 {
            return;
        }
        let at = [
            x + 8.0 * s,
            r[1] + (r[3] - 20.0 * s) / 2.0,
            room - 8.0 * s,
            20.0 * s,
        ];
        // A grey that shows on the menu, light or dark, and on an item under the pointer.
        let quiet = paint::color(0.5, 0.5, 0.5, 0.2);
        self.fill(at, 10.0 * s, if chosen { ui.accent } else { quiet });
        if let Ok(t) = Text::new(self.g, &count.to_string(), &self.f.small, 0.0) {
            let _ = t.draw(
                self.c,
                at[0] + (at[2] - t.width) / 2.0,
                at[1] + (at[3] - t.height) / 2.0,
                if chosen { ui.on_accent } else { ui.secondary },
            );
        }
    }

    pub fn words_right(
        &self,
        words: &str,
        font: &Format,
        right: f64,
        r: [f64; 4],
        ink: D2D1_COLOR_F,
    ) {
        if let Ok(t) = Text::new(self.g, words, font, 0.0) {
            let _ = t.draw(self.c, right - t.width, r[1] + (r[3] - t.height) / 2.0, ink);
        }
    }

    /// The fill in `r` of what is chosen or pressed, else of what is under the pointer (an item, a button); the ink of
    /// words and icons on it.
    fn lit(&self, r: [f64; 4], radius: f64, state: State) -> D2D1_COLOR_F {
        lit(self.c, r, radius, state, &self.ui, self.s)
    }

    fn ring_if(&self, r: [f64; 4], radius: f64, state: State) {
        if state.focus {
            ring(self.c, r, radius, &self.ui, self.s);
        }
    }

    /// The navigation's ground: its own colour when it comes over the page, and the line at its right.
    pub fn rail(&self, width: f64, height: f64, over: bool) {
        let ui = &self.ui;
        let rail = if high_contrast() {
            ui.background
        } else if over {
            ui.card
        } else if ui.background.r < 0.5 {
            paint::color(0.043, 0.047, 0.063, 1.)
        } else {
            paint::color(0.937, 0.941, 0.961, 1.)
        };
        self.fill([0., 0., width, height], 0., rail);
        self.fill([width - self.s, 0.0, self.s, height], 0.0, ui.separator);
    }

    /// The header: the collapse button (pointing to where it takes the navigation), and unless `mini`, the
    /// half's name and, at the right, `aside` (whose tasks; the version).
    pub fn header(&self, width: f64, mini: bool, title: &str, aside: &str, button: State) {
        let s = self.s;
        let b = collapse_button(s);
        self.button(
            b,
            if mini {
                "isle-chevron-right-symbolic"
            } else {
                "isle-chevron-left-symbolic"
            },
            button,
        );
        if mini {
            return;
        }
        let aside_width = if aside.is_empty() {
            0.0
        } else {
            Text::new(self.g, aside, &self.f.small, 0.0)
                .map_or(0.0, |t| t.width + 8.0 * s)
                .min(width * 0.45)
        };
        self.words(
            title,
            &self.f.head,
            (INSET + WORDS) * s,
            b,
            self.ui.text,
            width - (INSET + WORDS + 20.0) * s - aside_width,
        );
        if !aside.is_empty() {
            self.words_right(aside, &self.f.small, width - 14.0 * s, b, self.ui.secondary);
        }
    }

    /// A round button with an icon (the collapse button, a page's tools).
    pub fn button(&self, r: [f64; 4], icon: &'static str, state: State) {
        let s = self.s;
        let ink = self.lit(
            r,
            r[3] / 2.0,
            State {
                selected: false,
                ..state
            },
        );
        let size = ICON * s;
        self.icon(
            icon,
            r[0] + (r[2] - size) / 2.0,
            r[1] + (r[3] - size) / 2.0,
            size,
            ink,
        );
        self.ring_if(r, r[3] / 2.0, state);
    }

    /// A "more" button (three dots) that opens what something's menu offers.
    pub fn more(&self, r: [f64; 4], state: State) {
        self.button(r, "isle-more", state);
    }

    /// An item: lit when chosen (the accent's mark at its left, its icon in the accent), under the pointer or
    /// pressed; its icon, and unless `mini` its words and count.
    pub fn item(&self, r: [f64; 4], item: Item, mini: bool, state: State) {
        self.item_with_symbol(r, item, mini, state, None);
    }

    pub fn item_with_symbol(
        &self,
        r: [f64; 4],
        item: Item,
        mini: bool,
        state: State,
        symbol: Option<&str>,
    ) {
        let s = self.s;
        let ui = &self.ui;
        // In high contrast the chosen item is the highlight's colour, its words and icon the highlight's text.
        let ink = self.lit(r, RADIUS * s, state);
        if state.selected {
            self.fill(
                [r[0], r[1] + r[3] / 2.0 - 8.0 * s, 3.0 * s, 16.0 * s],
                1.5 * s,
                ui.on_nav,
            );
        }
        let indent = if mini {
            0.0
        } else {
            f64::from(item.depth) * 16.0 * s
        };
        let size = ICON * s;
        let gx = if mini {
            r[0] + (r[2] - size) / 2.0
        } else {
            r[0] + GLYPH * s + indent
        };
        let glyph = if state.selected { ui.on_nav } else { ink };
        // Use the same slot for both kinds of icon, including the collapsed rail.
        let painted = symbol
            .and_then(|value| self.f.list_glyph(self.g, value, s))
            .is_some_and(|text| {
                text.draw(
                    self.c,
                    gx + (size - text.width) / 2.,
                    r[1] + (r[3] - text.height) / 2.,
                    ink,
                )
                .is_ok()
            });
        if !painted {
            self.icon(item.icon, gx, r[1] + (r[3] - size) / 2.0, size, glyph);
        }
        if !mini {
            // The count in a pill right after the words: the row's end stays free for its menu.
            let count = item.count.unwrap_or(0);
            let pill = self.count_room(count);
            let right = if item.menu { 38.0 } else { 10.0 } * s;
            let x = r[0] + WORDS * s + indent;
            let room = r[0] + r[2] - right - x - pill;
            let used = self.words(item.words, &self.f.body, x, r, ink, room);
            self.count(count, x + used, r, state.selected && !high_contrast());
        }
        self.ring_if(r, RADIUS * s, state);
    }

    /// A section label (My lists, a space's name), with its fold's chevron when it folds (`open`); a separator
    /// alone when `mini`.
    pub fn label(&self, r: [f64; 4], words: &str, open: Option<bool>, mini: bool, state: State) {
        let s = self.s;
        let ui = &self.ui;
        let ink = self.lit(
            r,
            RADIUS * s,
            State {
                selected: false,
                ..state
            },
        );
        if mini {
            self.fill(
                [r[0] + 8.0 * s, r[1] + r[3] / 2.0, r[2] - 16.0 * s, s],
                0.0,
                ui.separator,
            );
        } else {
            let chevron = if open.is_some() { 28.0 * s } else { 0.0 };
            self.words(
                words,
                &self.f.head,
                r[0] + 12.0 * s,
                r,
                ink,
                r[2] - 20.0 * s - chevron,
            );
            if let Some(open) = open {
                self.icon(
                    if open {
                        "isle-chevron-down-symbolic"
                    } else {
                        "isle-chevron-right-symbolic"
                    },
                    r[0] + r[2] - 28.0 * s,
                    r[1] + (r[3] - 16.0 * s) / 2.0,
                    16.0 * s,
                    ui.secondary,
                );
            }
        }
        self.ring_if(r, RADIUS * s, state);
    }

    /// A separator's line.
    pub fn separator(&self, r: [f64; 4]) {
        self.fill(r, 0.0, self.ui.separator);
    }

    /// A page's title at (`x`, its top), and its subtitle under it; at most `most` wide.
    pub fn title(&self, x: f64, scroll: f64, title: &str, subtitle: &str, most: f64) {
        let s = self.s;
        let top = [x, PAGE_TOP * s - scroll, most, 0.0];
        if let Ok(t) = Text::fitted(self.g, title, &self.f.title, 0.0, most.max(1.0)) {
            let _ = t.draw(self.c, top[0], top[1], self.ui.text);
        }
        if !subtitle.is_empty()
            && let Ok(t) = Text::fitted(self.g, subtitle, &self.f.small, 0.0, most.max(1.0))
        {
            let _ = t.draw(self.c, x, SUBTITLE_AT * s - scroll, self.ui.secondary);
        }
    }

    /// A group's heading over its card, a count (or other words) at its right.
    pub fn heading(&self, words: &str, x: f64, y: f64, width: f64, aside: &str) {
        let r = [x, y, width, 20.0 * self.s];
        self.words(words, &self.f.head, x, r, self.ui.text, width);
        if !aside.is_empty() {
            self.words_right(
                aside,
                &self.f.small,
                x + width - 4.0 * self.s,
                r,
                self.ui.secondary,
            );
        }
    }

    /// An empty page's picture and words, in the middle of `width` from (`x`, `y`); the height used.
    pub fn empty(
        &self,
        x: f64,
        y: f64,
        width: f64,
        icon: &'static str,
        head: &str,
        line: &str,
    ) -> f64 {
        let s = self.s;
        let ui = &self.ui;
        let mid = x + width / 2.0;
        let _ = paint::circle(self.c, mid, y + 32.0 * s, 32.0 * s, ui.control);
        self.icon(icon, mid - 16.0 * s, y + 16.0 * s, 32.0 * s, ui.secondary);
        for (words, font, top, ink) in [
            (head, &self.f.title, 76.0, ui.text),
            (line, &self.f.body, 110.0, ui.secondary),
        ] {
            if let Ok(t) = Text::fitted(self.g, words, font, 0.0, width.max(1.0)) {
                let w = t.width.min(width);
                let _ = t.draw(self.c, mid - w / 2.0, y + top * s, ink);
            }
        }
        140.0 * s
    }
}

/// What is chosen or pressed filled with the chosen's colour, else what is under the pointer with the pointer's: a
/// hover never hides the choice. In high contrast, where the pointer's fill is the window's own, an outline says it.
/// The ink of what stands on it.
pub(super) fn lit(
    c: &ID2D1DeviceContext5,
    r: [f64; 4],
    radius: f64,
    state: State,
    ui: &Palette,
    s: f64,
) -> D2D1_COLOR_F {
    let contrast = high_contrast();
    if state.selected || state.pressed {
        let _ = paint::pill(c, r[0], r[1], r[2], r[3], radius, ui.nav_on);
        if contrast {
            return ui.on_nav;
        }
    } else if state.hover {
        let _ = paint::pill(c, r[0], r[1], r[2], r[3], radius, ui.nav_hover);
        if contrast {
            let _ = paint::outline_pill(c, r, radius, ui.accent, s);
        }
    }
    ui.text
}

/// What a button is for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Push {
    /// The one thing a screen is for: solid.
    Primary,
    /// Another way on, or a choice: outlined.
    Plain,
    /// One among others, or back: nothing at rest.
    Quiet,
    /// The last step before something is gone, after its question.
    Danger,
}

/// A button's capsule in `r`, or a choice's (its words are the caller's); the ink of its words. Not one that waits:
/// give it the palette `greyed` and no state.
pub(super) fn push_box(
    c: &ID2D1DeviceContext5,
    r: [f64; 4],
    kind: Push,
    state: State,
    ui: &Palette,
    s: f64,
) -> D2D1_COLOR_F {
    let radius = r[3] / 2.0;
    let fill = |ink| {
        let _ = paint::pill(c, r[0], r[1], r[2], r[3], radius, ink);
    };
    let edge = |ink, width: f64| {
        let _ = paint::outline_pill(c, r, radius, ink, width);
    };
    let contrast = high_contrast();
    let lit = state.hover || state.pressed;
    let (filled, words) = match kind {
        Push::Primary => (ui.solid, ui.on_solid),
        Push::Danger => (ui.danger, ui.background),
        Push::Plain | Push::Quiet => {
            if lit && !contrast {
                let a = if state.pressed { 0.12 } else { 0.06 };
                fill(D2D1_COLOR_F { a, ..ui.text });
            }
            if contrast && lit {
                edge(ui.accent, 2.0 * s);
            } else if kind == Push::Plain {
                edge(ui.line, s);
            }
            return ui.text;
        }
    };
    fill(filled);
    if contrast {
        if lit {
            edge(ui.text, 2.0 * s);
        }
    } else if lit {
        // Towards the words' colour a little: they stay clear.
        let a = if state.pressed { 0.24 } else { 0.12 };
        fill(D2D1_COLOR_F { a, ..words });
    }
    words
}

/// A field's box in `r`: outlined, in the accent while typed in, in red when something is wrong with it.
pub(super) fn field_box(
    c: &ID2D1DeviceContext5,
    r: [f64; 4],
    (typing, wrong, hover): (bool, bool, bool),
    ui: &Palette,
    s: f64,
) {
    let radius = RADIUS * s;
    let _ = paint::pill(c, r[0], r[1], r[2], r[3], radius, ui.surface);
    let (ink, width) = if wrong {
        (ui.danger, 2.0 * s)
    } else if typing {
        (ui.accent, 2.0 * s)
    } else if hover {
        (ui.muted, s)
    } else {
        (ui.line, s)
    };
    let _ = paint::outline_pill(c, r, radius, ink, width);
}

/// A switch, its right end at `right` and its middle at `middle`: solid when on; its knob stretches while pressed.
pub(super) fn switch(
    c: &ID2D1DeviceContext5,
    (right, middle): (f64, f64),
    on: bool,
    state: State,
    ui: &Palette,
    s: f64,
) {
    let (w, h) = (SWITCH.0 * s, SWITCH.1 * s);
    let (x, top) = (right - w, middle - h / 2.0);
    let tall = 16.0 * s;
    let long = if state.pressed { 20.0 * s } else { tall };
    let inset = (h - tall) / 2.0;
    let ink = if on {
        let _ = paint::pill(c, x, top, w, h, h / 2.0, ui.solid);
        ui.on_solid
    } else {
        let edge = if state.hover { ui.text } else { ui.muted };
        let _ = paint::outline_pill(c, [x, top, w, h], h / 2.0, edge, 1.5 * s);
        edge
    };
    let at = if on { x + w - inset - long } else { x + inset };
    let _ = paint::pill(c, at, middle - tall / 2.0, long, tall, tall / 2.0, ink);
}

/// A switch's width and height.
pub const SWITCH: (f64, f64) = (44.0, 24.0);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_colour_reads_in_light_and_dark() {
        for dark in [false, true] {
            for color in WINDOW_COLORS {
                if color == WindowColor::Windows {
                    continue;
                }
                let accent = shown_color(color, dark);
                assert!(contrast(accent, ground(dark)) >= 4.5, "{color:?}");
                let least = if color == WindowColor::Ondaero {
                    4.0
                } else {
                    4.5
                };
                let chosen = mixed(ground(dark), accent, TINT);
                assert!(contrast(accent, chosen) >= least, "{color:?}");
            }
        }
        // One that reads as it is stays as it is.
        assert_eq!(shown_color(WindowColor::Orange, true), rgb(0xff9f0a));
    }

    #[test]
    fn every_ink_reads_on_every_surface_and_on_black() {
        for dark in [false, true] {
            let ui = window_colors(dark);
            let of = |c: D2D1_COLOR_F| [c.r, c.g, c.b].map(f64::from);
            for ui in [ui, ui.on_island()] {
                for ground in [ui.background, ui.surface, ui.raised] {
                    // As it is, and lit under the pointer.
                    for ground in [of(ground), mixed(of(ground), of(ui.text), 0.06)] {
                        for ink in [ui.text, ui.muted, ui.accent, ui.danger] {
                            let now = contrast(of(ink), ground);
                            assert!(now >= 4.5, "{dark} {:?} {ground:?} {now}", of(ink));
                        }
                    }
                }
                for ground in [ui.background, ui.surface, ui.raised] {
                    assert!(contrast(of(ui.success), of(ground)) >= 4.5, "{dark}");
                }
                assert!(contrast(of(ui.on_solid), of(ui.solid)) >= 7.0);
            }
        }
    }

    #[test]
    fn icons_and_words_stand_on_one_edge() {
        let button = collapse_button(1.0);
        let middle = button[0] + button[2] / 2.0;
        assert_eq!(INSET + GLYPH + ICON / 2.0, middle);
        // Collapsed, an item's icon is in its middle: the same place.
        assert_eq!(MINI / 2.0, middle);
    }

    #[test]
    fn items_labels_and_separators_stack_down_the_navigation() {
        let s = 1.0;
        let mut column = Column::new(WIDTH, FIRST, s);
        let first = column.item();
        assert_eq!(first, [INSET, FIRST, WIDTH - 2.0 * INSET, ITEM]);
        let second = column.item();
        assert_eq!(second[1], FIRST + ITEM + GAP);
        let label = column.label();
        assert_eq!(label[1], second[1] + ITEM + GAP + LABEL_ABOVE);
        assert_eq!(label[3], LABEL);
        let at = column.room(20.0);
        assert_eq!(at, label[1] + LABEL + GAP);
        let after = column.item();
        assert_eq!(after[1], at + 20.0);
        assert_eq!(after[2], WIDTH - 2.0 * INSET);
    }

    #[test]
    fn the_navigation_scales_with_the_display() {
        let (mut one, mut two) = (
            Column::new(WIDTH, FIRST, 1.0),
            Column::new(WIDTH * 2.0, FIRST * 2.0, 2.0),
        );
        one.item();
        two.item();
        let (a, b) = (one.item(), two.item());
        assert_eq!(b, a.map(|v| v * 2.0));
        assert_eq!(width(false, 1.5), WIDTH * 1.5);
        assert_eq!(width(true, 2.0), MINI * 2.0);
        assert_eq!(collapse_button(2.0), collapse_button(1.0).map(|v| v * 2.0));
    }

    #[test]
    fn the_foot_stays_at_the_bottom_under_the_scrolling_body() {
        let (w, h, s) = (WIDTH, 600.0, 1.0);
        let (line, item) = foot(w, h, s);
        assert_eq!(item[1] + item[3], h - (FOOT - 8.0 - ITEM));
        assert!(line[1] < item[1]);
        let body = body(w, h, s);
        assert_eq!(body[1] + body[3], line[1]);
        assert!(body[1] < FIRST);
        // A window too short for any: the body takes nothing.
        assert_eq!(super::body(w, 40.0, s)[3], 0.0);
    }

    #[test]
    fn a_point_hits_the_item_it_is_on_and_nothing_between_them() {
        let mut column = Column::new(WIDTH, FIRST, 1.0);
        let rects = [column.item(), column.item(), column.label()];
        assert_eq!(hit(&rects, 20.0, FIRST + 1.0), Some(0));
        assert_eq!(hit(&rects, 20.0, FIRST + ITEM + GAP + 5.0), Some(1));
        // The gap under an item, and its inset at the edge, are no item's.
        assert_eq!(hit(&rects, 20.0, FIRST + ITEM + 0.5), None);
        assert_eq!(hit(&rects, INSET - 1.0, FIRST + 5.0), None);
        assert_eq!(hit(&rects, WIDTH - INSET, FIRST + 5.0), None);
        assert_eq!(hit(&rects, 20.0, rects[2][1] + 2.0), Some(2));
        // Over one another, the last drawn wins.
        let over = [[0.0, 0.0, 100.0, 100.0], [10.0, 10.0, 10.0, 10.0]];
        assert_eq!(hit(&over, 15.0, 15.0), Some(1));
        assert_eq!(hit(&over, 50.0, 50.0), Some(0));
    }
}
