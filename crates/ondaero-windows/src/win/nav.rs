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
#[cfg(test)]
mod catalogue;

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
const TINT: f64 = 0.135;
/// Over what is under the pointer; the same two on black, where less would not be seen.
const HOVER: f32 = 0.06;
const ISLAND_TINT: f32 = 0.18;
const ISLAND_HOVER: f32 = 0.1;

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
        muted: night.muted,
        secondary: night.muted,
        line: ui.island_line,
        stroke: ui.island_line,
        separator: ui.island_line,
        solid: ui.island_text,
        on_solid: hex(0x141414),
        accent: night.accent,
        on_nav: night.accent,
        on_accent: night.on_accent,
        success: hex(0x45d19f),
        danger: hex(0xff827d),
        nav_on: D2D1_COLOR_F {
            a: ISLAND_TINT,
            ..night.accent
        },
        nav_hover: D2D1_COLOR_F {
            a: ISLAND_HOVER,
            ..ui.island_text
        },
        card_hover: D2D1_COLOR_F {
            a: ISLAND_HOVER,
            ..ui.island_text
        },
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
    ui.nav_hover = breath(HOVER);
    ui.card_hover = breath(HOVER);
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

/// Below this window width the navigation shows its icons alone.
pub const NARROW: f64 = 820.0;
pub const ICON: f64 = 18.0;
pub const RADIUS: f64 = blocks::FIELD_RADIUS;
/// A button's, a choice's and a field's height in a row or a card.
pub const CONTROL: f64 = blocks::ROW;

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
    /// An item's words, a row's.
    pub body: Format,
    /// The Island look's page title, a block's heading, what is chosen, a label of the rail, a person's letters.
    pub page: Format,
    pub block: Format,
    pub strong: Format,
    pub label: Format,
    pub initials: Format,
}

impl Fonts {
    // Only for a test of Tasks' that goes with it.
    #[cfg(test)]
    #[allow(dead_code)]
    pub(super) fn list_glyph(&self, graphics: &Graphics, symbol: &str, scale: f64) -> Option<Text> {
        let text = Text::new(graphics, symbol, &self.body, 0.).ok()?;
        (text.width <= (ICON + 4.) * scale).then_some(text)
    }

    pub fn new(graphics: &Graphics, s: f64) -> Result<Self> {
        let font = |size: f64, weight: f32| graphics.system_text((size * s) as f32, weight);
        Ok(Self {
            body: font(blocks::BODY, 400.0)?,
            page: graphics.display_text((blocks::PAGE * s) as f32, 600.0)?,
            block: font(blocks::HEADING, 600.0)?,
            strong: font(blocks::BODY, 600.0)?,
            label: font(blocks::SMALL, 600.0)?,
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

    fn ring_if(&self, r: [f64; 4], radius: f64, state: State) {
        if state.focus {
            ring(self.c, r, radius, &self.ui, self.s);
        }
    }

    /// A round button with an icon (the collapse button, a page's tools).
    pub fn button(&self, r: [f64; 4], icon: &'static str, state: State) {
        let s = self.s;
        let ink = push_box(self.c, r, Push::Quiet, state, &self.ui, s);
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

/// How thick the edge of what is under the pointer is in high contrast, where no tint can be: more while pressed.
fn contrast_rim(state: State) -> f64 {
    if state.pressed { 3.5 } else { 2.0 }
}

/// The edge of a field, a tick or a switch under the pointer: `usual`, but the accent in high contrast, whose greys
/// are all the text's colour.
fn hovered(usual: D2D1_COLOR_F, ui: &Palette) -> D2D1_COLOR_F {
    if high_contrast() { ui.accent } else { usual }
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
    let rim = contrast_rim(state) * s;
    let (filled, words) = match kind {
        Push::Primary => (ui.solid, ui.on_solid),
        Push::Danger => (ui.danger, ui.background),
        Push::Plain | Push::Quiet => {
            if lit && !contrast {
                fill(ui.lit(state.pressed));
            }
            if contrast && lit {
                edge(ui.accent, rim);
            } else if kind == Push::Plain {
                edge(ui.line, s);
            }
            return ui.text;
        }
    };
    fill(filled);
    if contrast {
        if lit {
            // Where the button is the words' own colour, an edge of it would not be seen.
            edge(
                if kind == Push::Danger {
                    ui.accent
                } else {
                    ui.text
                },
                rim,
            );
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
        (hovered(ui.muted, ui), s)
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
        let edge = if state.hover {
            hovered(ui.text, ui)
        } else {
            ui.muted
        };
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
}
