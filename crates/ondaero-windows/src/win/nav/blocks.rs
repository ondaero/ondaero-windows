// SPDX-License-Identifier: GPL-3.0-or-later

//! The Island look's parts, which Tasks, Settings and Welcome draw alike: the black island with the navigation,
//! hanging from the window's top edge; the rail's items; solid blocks and black panels; capsule buttons, fields,
//! switches, ticks and property rows; and what lies over the page (menus and dialogs). Where the island's places go
//! is worked out apart from drawing them (`bar`), so drawing and hit-testing agree. Measures are in pixels at 96 DPI.

// Tasks takes some of these and Settings others.
#![allow(dead_code)]

use std::cell::RefCell;

use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

use super::super::paint::{self, Text};
use super::super::settings_window::{Palette, high_contrast, ring};
use super::{Ink, Push, State, contrast_rim, hovered, push_box};

/// The island's height, and where what is under it starts.
pub const ISLAND: f64 = 56.0;
pub const UNDER_ISLAND: f64 = 62.0;
/// Below this window width only the island's chosen place has words.
pub const SHORT: f64 = 1180.0;
/// What the window's own buttons take of its top right corner.
pub const CAPTION: (f64, f64) = (138.0, 32.0);
/// The rail: its width, its left and its items' inner room.
pub const RAIL: f64 = 208.0;
pub const RAIL_LEFT: f64 = 20.0;
pub const RAIL_PAD: f64 = 14.0;
/// An item of the rail or a menu, a button, a choice, a field.
pub const ROW: f64 = 36.0;
/// Corners: a block's, the island's and a black panel's, a menu's, a field's.
pub const BLOCK_RADIUS: f64 = 22.0;
pub const ISLAND_RADIUS: f64 = 26.0;
pub const MENU_RADIUS: f64 = 16.0;
pub const FIELD_RADIUS: f64 = 12.0;
/// A small thing lit (a word, a time); a row of a menu; what is dragged and a row of a block; a part of what is open.
pub const CHIP_RADIUS: f64 = 8.0;
pub const ROW_RADIUS: f64 = 10.0;
pub const DRAG_RADIUS: f64 = 14.0;
pub const SHEET_RADIUS: f64 = 18.0;
/// The sizes of words: what matters less, what is read, a block's heading, an open task's title, a window's, a page's.
pub const SMALL: f64 = 12.0;
pub const BODY: f64 = 14.0;
pub const HEADING: f64 = 16.0;
pub const TASK: f64 = 20.0;
pub const TITLE: f64 = 26.0;
pub const PAGE: f64 = 32.0;
/// What a part of the open task lies on: a little lighter than the black round it.
pub fn sheet() -> D2D1_COLOR_F {
    paint::color(24.0 / 255.0, 25.0 / 255.0, 30.0 / 255.0, 1.0)
}
/// How dark the page is under what is open over it.
pub const SCRIM: f64 = 0.5;
/// The shadow of what lies over the page: how far down, how soft, and how dark in the dark and in the light.
pub(super) const SHADOW: (f64, f64, f64, f64) = (8.0, 28.0, 0.4, 0.14);
/// Icons in the island and beside words.
pub const ICON: f64 = 17.0;
/// A tick's and a person's circle.
pub const TICK: f64 = 18.0;
pub const PERSON: f64 = 22.0;

/// The island's inner room, its mark, and an item's inner room and gap.
const PAD: f64 = 20.0;
const MARK: f64 = 24.0;
const ITEM_PAD: f64 = 13.0;
const TIGHT_PAD: f64 = 9.0;
const ITEM_GAP: f64 = 4.0;
const WORDS_GAP: f64 = 8.0;

/// Where the island's items lead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go {
    /// The rail over the page, in a window too narrow for it beside.
    Drawer,
    MyDay,
    Next7,
    All,
    /// The hot tasks: a place only while there are some.
    Hot,
    Assigned,
    Calendar,
    Search,
    New,
    /// The notifications: a dot on it when some are unread.
    Bell,
    /// The person's own menu.
    Person,
}

impl Go {
    /// The island's items, in order (a narrow window may have `Drawer` before them).
    pub const PLACES: [Go; 9] = [
        Go::MyDay,
        Go::Next7,
        Go::All,
        Go::Assigned,
        Go::Calendar,
        Go::Search,
        Go::New,
        Go::Bell,
        Go::Person,
    ];

    /// Those of them there are now, for every half of the window.
    pub fn places() -> Vec<Go> {
        let mut places = Self::PLACES.to_vec();
        if HOT.get() {
            places.insert(3, Go::Hot);
        }
        places
    }

    pub fn icon(self) -> &'static str {
        match self {
            Go::MyDay => "isle-sun-symbolic",
            Go::Next7 => "isle-week",
            Go::All => "isle-all",
            Go::Hot => "isle-flame",
            Go::Assigned => "isle-assigned",
            Go::Calendar => "isle-calendar",
            Go::Search => "isle-search",
            Go::New => "isle-plus-symbolic",
            Go::Drawer => "isle-panel",
            Go::Bell => "isle-bell",
            Go::Person => "isle-user",
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Go::MyDay => "My day",
            Go::Next7 => "7 days",
            Go::All => "All tasks",
            Go::Hot => "Hot",
            Go::Assigned => "Assigned to me",
            Go::Calendar => "Calendar",
            Go::Search => "Search",
            Go::New => "New task",
            Go::Drawer => "Lists",
            Go::Bell => "Notifications",
            Go::Person => "Account",
        }
    }

    /// Whether it is a place to be in, with words when there is room; the rest are tools, icons alone.
    pub fn is_place(self) -> bool {
        matches!(
            self,
            Go::MyDay | Go::Next7 | Go::All | Go::Hot | Go::Assigned | Go::Calendar
        )
    }
}

thread_local! {
    static WHO: RefCell<Option<(String, [f64; 3])>> = const { RefCell::new(None) };
}

/// Whose tasks the window shows: their initials and colour, for the island's last circle; none: a person's icon.
pub fn set_person(who: Option<(String, [f64; 3])>) {
    WHO.with(|slot| *slot.borrow_mut() = who);
}

thread_local! {
    static UNREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HOT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether there is a page of hot tasks.
pub fn set_hot(any: bool) {
    HOT.set(any);
}

/// Whether some notifications are unread, for the island's bell in every half of the window.
pub fn set_unread(unread: bool) {
    UNREAD.set(unread);
}

pub fn unread() -> bool {
    UNREAD.get()
}

/// The island placed, in the window's pixels.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Bar {
    pub body: [f64; 4],
    pub mark: [f64; 4],
    /// The hairline between the places and the tools.
    pub line: [f64; 4],
    /// Each place, where it is pressed, and whether its words show.
    pub items: Vec<(Go, [f64; 4], bool)>,
}

impl Bar {
    /// What is at (`x`, `y`).
    pub fn hit(&self, x: f64, y: f64) -> Option<Go> {
        self.items
            .iter()
            .find(|(_, r, _)| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3])
            .map(|(go, _, _)| *go)
    }

    /// Whether (`x`, `y`) is on the island at all.
    pub fn over(&self, x: f64, y: f64) -> bool {
        let r = self.body;
        x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3]
    }
}

/// Where the island goes in a window `width` pixels wide at scale `s`: in the middle, clear of the window's own
/// buttons. All places have words when they fit and the window is `SHORT` wide at least; else the `chosen` one
/// alone, or none. `items` are its items (`Go::PLACES`, or more, or fewer); `count` is the chosen one's; `wide` measures words in pixels (true: as the chosen one's, bold).
pub fn bar(
    width: f64,
    s: f64,
    items: &[Go],
    (chosen, count): (Option<Go>, usize),
    wide: &dyn Fn(&str, bool) -> f64,
) -> Bar {
    let room = width - (CAPTION.0 + 8.0) * s;
    let words = |go: Go| {
        let on = chosen == Some(go);
        let mut w = wide(go.words(), on);
        if on && count > 0 {
            w += WORDS_GAP * s + wide(&count.to_string(), false);
        }
        w
    };
    // In the narrowest window everything stands closer.
    let size = |go: Go, shown: bool, tight: bool| {
        if go == Go::Person {
            return (PERSON + 14.0) * s;
        }
        let words = if shown {
            WORDS_GAP * s + words(go)
        } else {
            0.0
        };
        (2.0 * if tight { TIGHT_PAD } else { ITEM_PAD } + ICON) * s + words
    };
    let line = 17.0 * s;
    let rooms = |tight: bool| if tight { (14.0, 0.0) } else { (PAD, ITEM_GAP) };
    let long = |shows: &dyn Fn(Go) -> bool, tight: bool| {
        let (pad, gap) = rooms(tight);
        let all: f64 = items
            .iter()
            .map(|go| size(*go, shows(*go), tight) + gap * s)
            .sum();
        (2.0 * pad + MARK + 12.0 - 7.0 - gap) * s + all + line
    };
    let all = |go: Go| go.is_place();
    let one = |go: Go| chosen == Some(go);
    let none = |_: Go| false;
    let middle_fits = |w: f64| (width + w) / 2.0 <= room;
    let shows: &dyn Fn(Go) -> bool = if width >= SHORT * s && middle_fits(long(&all, false)) {
        &all
    } else if long(&one, false) + 8.0 * s <= room {
        &one
    } else {
        &none
    };
    let tight = long(shows, false) > room;
    let (pad, gap) = rooms(tight);
    let w = long(shows, tight);
    let left = ((width - w) / 2.0).min(room - w).max(0.0).round();
    let top = (ISLAND - ROW) / 2.0 * s;
    let mut x = left + pad * s;
    let mark = [x, (ISLAND - MARK) / 2.0 * s, MARK * s, MARK * s];
    x += (MARK + 12.0) * s;
    let mut out = Bar {
        body: [left, 0.0, w, ISLAND * s],
        mark,
        ..Bar::default()
    };
    for &go in items {
        if go == Go::Search {
            out.line = [x + 6.0 * s, (ISLAND - 20.0) / 2.0 * s, s, 20.0 * s];
            x += line;
        }
        let shown = shows(go);
        let w = size(go, shown, tight);
        out.items.push((go, [x, top, w, ROW * s], shown));
        x += w + gap * s;
    }
    out
}

/// An item of the rail: its words, and what is at its end.
#[derive(Debug, Clone, Copy, Default)]
pub struct RailItem<'a> {
    pub words: &'a str,
    pub count: usize,
    /// Its count is of what is new (a chat's): in the accent.
    pub fresh: bool,
    /// How deep it sits (a board within a board).
    pub depth: u8,
    /// Before its words, in the rail's foot.
    pub icon: Option<&'static str>,
    /// Its ⋯ in the count's place (under the pointer, or with the focus): how it is itself.
    pub more: Option<State>,
    /// A mark at its end, before the count.
    pub mark: Option<&'static str>,
}

/// Where a rail item's ⋯ goes.
pub fn rail_more(r: [f64; 4], s: f64) -> [f64; 4] {
    [
        r[0] + r[2] - 34.0 * s,
        r[1] + (r[3] - 28.0 * s) / 2.0,
        28.0 * s,
        28.0 * s,
    ]
}

impl Ink<'_> {
    /// The same, drawing on black.
    pub fn on_island(&self) -> Ink<'_> {
        Ink {
            ui: self.ui.on_island(),
            c: self.c,
            g: self.g,
            icons: self.icons,
            s: self.s,
            f: self.f,
        }
    }

    /// How wide `words` are in the island, for `bar`.
    pub fn bar_words(&self, words: &str, bold: bool) -> f64 {
        let font = if bold { &self.f.strong } else { &self.f.body };
        Text::new(self.g, words, font, 0.0).map_or(0.0, |t| t.width)
    }

    /// The island: its mark, its places and tools; `count` after the chosen one's words, a dot on
    /// the bell when something is `unread`.
    pub fn island(&self, bar: &Bar, count: usize, unread: bool, state: &dyn Fn(Go) -> State) {
        let s = self.s;
        let black = self.on_island();
        let ui = &black.ui;
        // Only its lower corners are round: its top is past the window's edge.
        let [x, _, w, h] = bar.body;
        let up = ISLAND_RADIUS * s;
        let body = [x, -up, w, h + up];
        black.fill(body, up, ui.island);
        if high_contrast() {
            let _ = paint::outline_pill(self.c, body, up, ui.line, s);
        }
        self.icon("isle-mark", bar.mark[0], bar.mark[1], bar.mark[2], ui.text);
        black.fill(bar.line, 0.0, ui.line);
        for &(go, r, shown) in &bar.items {
            let state = state(go);
            if go == Go::Person {
                let at = [r[0] + 7.0 * s, r[1] + 7.0 * s, PERSON * s, PERSON * s];
                if state.hover || state.pressed || state.selected {
                    let round = [at[0] - 4.0 * s, at[1] - 4.0 * s, 30.0 * s, 30.0 * s];
                    let _ = paint::outline_pill(self.c, round, 15.0 * s, ui.text, 2.0 * s);
                }
                let who = WHO.with(|slot| slot.borrow().clone());
                match who {
                    Some((letters, color)) => black.person(at, &letters, color),
                    None => {
                        let size = ICON * s;
                        let nudge = (PERSON * s - size) / 2.0;
                        black.icon(
                            go.icon(),
                            at[0] + nudge,
                            at[1] + nudge,
                            size,
                            ui.island_muted,
                        );
                    }
                }
                black.ring_if(r, r[3] / 2.0, state);
                continue;
            }
            let ink = black.capsule_lit(r, state, ui.island_muted);
            let size = ICON * s;
            let gx = if shown {
                r[0] + ITEM_PAD * s
            } else {
                r[0] + (r[2] - size) / 2.0
            };
            let gy = r[1] + (r[3] - size) / 2.0;
            black.icon(go.icon(), gx, gy, size, ink);
            if go == Go::Bell && unread {
                // On a ring of the island's own, so it stands off the bell.
                let (dx, dy) = (gx + size - 3.0 * s, gy + 3.0 * s);
                let _ = paint::circle(self.c, dx, dy, 5.5 * s, ui.island);
                let _ = paint::circle(self.c, dx, dy, 3.5 * s, ui.accent);
            }
            if shown {
                let font = if state.selected {
                    &self.f.strong
                } else {
                    &self.f.body
                };
                let tx = gx + size + WORDS_GAP * s;
                let used = black.words(go.words(), font, tx, r, ink, f64::MAX);
                if state.selected && count > 0 {
                    let at = tx + used + WORDS_GAP * s;
                    black.words(&count.to_string(), &self.f.body, at, r, ink, f64::MAX);
                }
            }
            black.ring_if(r, r[3] / 2.0, state);
        }
    }

    /// The capsule behind what is chosen (solid), or a breath of the words' colour under the pointer or a press; the
    /// ink on it, `rest` when nothing is lit.
    pub fn capsule_lit(&self, r: [f64; 4], state: State, rest: D2D1_COLOR_F) -> D2D1_COLOR_F {
        let ui = &self.ui;
        let radius = r[3] / 2.0;
        if state.selected {
            self.fill(r, radius, ui.solid);
            return ui.on_solid;
        }
        if state.hover || state.pressed {
            self.tint(r, radius, state);
            return ui.text;
        }
        rest
    }

    /// What is under the pointer or pressed, lit: a breath of the words' colour, two when pressed, an outline in high contrast.
    pub fn tint(&self, r: [f64; 4], radius: f64, state: State) {
        if !(state.hover || state.pressed) {
            return;
        }
        if high_contrast() {
            let _ = paint::outline_pill(
                self.c,
                r,
                radius,
                self.ui.accent,
                contrast_rim(state) * self.s,
            );
            return;
        }
        self.fill(r, radius, self.ui.lit(state.pressed));
    }

    /// A person's circle, their letters in it.
    pub fn person(&self, at: [f64; 4], letters: &str, color: [f64; 3]) {
        let radius = at[3] / 2.0;
        self.fill(at, radius, paint::color(color[0], color[1], color[2], 1.0));
        if let Ok(t) = Text::new(self.g, letters, &self.f.initials, 0.0) {
            let (x, y) = (
                at[0] + (at[2] - t.width) / 2.0,
                at[1] + (at[3] - t.height) / 2.0,
            );
            let _ = t.draw(self.c, x, y, paint::WHITE);
        }
    }

    /// A label of the rail (a space's name, My lists).
    pub fn rail_label(&self, r: [f64; 4], words: &str) {
        let pad = RAIL_PAD * self.s;
        let most = r[2] - 2.0 * pad;
        self.words(words, &self.f.label, r[0] + pad, r, self.ui.muted, most);
    }

    /// An item of the rail: words and a count, a solid capsule when chosen.
    pub fn rail_item(&self, r: [f64; 4], item: RailItem, state: State) {
        let s = self.s;
        let ui = &self.ui;
        let ink = self.capsule_lit(r, state, ui.text);
        let mut x = r[0] + (RAIL_PAD + 14.0 * f64::from(item.depth)) * s;
        if let Some(icon) = item.icon {
            let size = 16.0 * s;
            self.icon(icon, x, r[1] + (r[3] - size) / 2.0, size, ink);
            x += size + 10.0 * s;
        }
        let mut end = r[0] + r[2] - RAIL_PAD * s;
        if let Some(more) = item.more {
            let at = rail_more(r, s);
            self.tint(at, at[3] / 2.0, more);
            let size = 16.0 * s;
            let inset = (at[2] - size) / 2.0;
            self.icon("isle-more", at[0] + inset, at[1] + inset, size, ink);
            self.ring_if(at, at[3] / 2.0, more);
            end = at[0];
        } else if item.count > 0
            && let Ok(t) = Text::new(self.g, &item.count.to_string(), &self.f.body, 0.0)
        {
            let quiet = if state.selected {
                ink
            } else if item.fresh {
                ui.accent
            } else {
                ui.muted
            };
            end -= t.width;
            let _ = t.draw(self.c, end, r[1] + (r[3] - t.height) / 2.0, quiet);
            end -= 8.0 * s;
        }
        if let Some(mark) = item.mark {
            let size = 14.0 * s;
            end -= size;
            let ink = if state.selected { ink } else { ui.muted };
            self.icon(mark, end, r[1] + (r[3] - size) / 2.0, size, ink);
            end -= 8.0 * s;
        }
        let font = if state.selected {
            &self.f.strong
        } else {
            &self.f.body
        };
        self.words(item.words, font, x, r, ink, end - x);
        self.ring_if(r, r[3] / 2.0, state);
    }

    /// A solid block (a column, a list, a group of settings).
    pub fn block(&self, r: [f64; 4]) {
        self.fill(r, BLOCK_RADIUS * self.s, self.ui.surface);
        self.edge(r, BLOCK_RADIUS);
    }

    /// A black panel (the open task, the agenda, what is live): what is on it is drawn with `on_island`.
    pub fn black(&self, r: [f64; 4]) {
        self.fill(r, ISLAND_RADIUS * self.s, self.ui.island);
        self.edge(r, ISLAND_RADIUS);
    }

    /// In high contrast a surface is told from the window by its outline.
    fn edge(&self, r: [f64; 4], radius: f64) {
        if high_contrast() {
            let _ = paint::outline_pill(self.c, r, radius * self.s, self.ui.line, self.s);
        }
    }

    /// What lies over the page (a menu, `MENU_RADIUS`; a dialog, `BLOCK_RADIUS`; what is dragged) and its shadow.
    pub fn raised(&self, r: [f64; 4], radius: f64) {
        let s = self.s;
        if !high_contrast() {
            // Laid in thin sheets, its deepest all of them together.
            const SHEETS: i32 = 14;
            let (down, soft, night, day) = SHADOW;
            let dark = self.ui.surface.r < 0.5;
            let deep = if dark { night } else { day };
            let sheet = paint::color(0.0, 0.0, 0.0, deep / f64::from(SHEETS));
            let step = soft / f64::from(SHEETS);
            for i in 0..SHEETS {
                let out = (f64::from(i) * step - soft / 2.0 + 1.0) * s;
                self.fill(
                    [
                        r[0] - out,
                        r[1] - out + down * s,
                        r[2] + 2.0 * out,
                        r[3] + 2.0 * out,
                    ],
                    (radius * s + out).max(2.0 * s),
                    sheet,
                );
            }
        }
        self.fill(r, radius * s, self.ui.raised);
        self.edge(r, radius);
    }

    /// A menu's row: its icon and words, in red when it deletes.
    pub fn menu_row(
        &self,
        r: [f64; 4],
        icon: Option<&'static str>,
        words: &str,
        danger: bool,
        state: State,
    ) {
        let s = self.s;
        self.tint(r, ROW_RADIUS * s, state);
        let ink = if danger { self.ui.danger } else { self.ui.text };
        let mut x = r[0] + 12.0 * s;
        if let Some(icon) = icon {
            let size = 16.0 * s;
            self.icon(icon, x, r[1] + (r[3] - size) / 2.0, size, ink);
            x += size + 10.0 * s;
        }
        self.words(words, &self.f.body, x, r, ink, r[0] + r[2] - 12.0 * s - x);
        self.ring_if(r, ROW_RADIUS * s, state);
    }

    /// How wide a capsule button is.
    pub fn capsule_width(&self, icon: bool, words: &str) -> f64 {
        let words = Text::new(self.g, words, &self.f.body, 0.0).map_or(0.0, |t| t.width);
        words + (32.0 + if icon { 24.0 } else { 0.0 }) * self.s
    }

    /// A capsule button: its icon and words in its middle.
    pub fn capsule(
        &self,
        r: [f64; 4],
        kind: Push,
        icon: Option<&'static str>,
        words: &str,
        state: State,
    ) {
        let s = self.s;
        let ink = push_box(self.c, r, kind, state, &self.ui, s);
        let size = 16.0 * s;
        let before = if icon.is_some() { size + 8.0 * s } else { 0.0 };
        if let Ok(t) = Text::fitted(
            self.g,
            words,
            &self.f.body,
            0.0,
            (r[2] - before - 16.0 * s).max(1.0),
        ) {
            let x = r[0] + (r[2] - before - t.width) / 2.0;
            if let Some(icon) = icon {
                self.icon(icon, x, r[1] + (r[3] - size) / 2.0, size, ink);
            }
            let _ = t.draw(self.c, x + before, r[1] + (r[3] - t.height) / 2.0, ink);
        }
        self.ring_if(r, r[3] / 2.0, state);
    }

    /// A round tick, its middle at (`x`, `y`).
    pub fn tick(&self, (x, y): (f64, f64), on: bool, state: State) {
        let s = self.s;
        let r = TICK / 2.0 * s;
        let at = [x - r, y - r, 2.0 * r, 2.0 * r];
        if on {
            self.fill(at, r, self.ui.success);
            let size = 12.0 * s;
            let ink = if high_contrast() {
                self.ui.on_solid
            } else {
                self.ui.surface
            };
            self.icon(
                "isle-check-symbolic",
                x - size / 2.0,
                y - size / 2.0,
                size,
                ink,
            );
        } else {
            let ink = if state.hover || state.pressed {
                hovered(self.ui.text, &self.ui)
            } else {
                self.ui.muted
            };
            let _ = paint::circle_edge(self.c, x, y, r - 0.75 * s, ink, 1.5 * s);
        }
        self.ring_if(at, r, state);
    }

    /// A property's row: its icon and name, then its value, which is what is pressed (`property_value`).
    pub fn property(&self, r: [f64; 4], icon: &'static str, name: &str, value: &str, state: State) {
        let s = self.s;
        let ui = &self.ui;
        let size = 15.0 * s;
        self.icon(icon, r[0], r[1] + (r[3] - size) / 2.0, size, ui.muted);
        let x = r[0] + 24.0 * s;
        let at = property_value(r, s);
        self.words(name, &self.f.body, x, r, ui.muted, at[0] - x);
        self.tint(at, at[3] / 2.0, state);
        self.words(
            value,
            &self.f.body,
            at[0] + 12.0 * s,
            r,
            ui.text,
            at[2] - 24.0 * s,
        );
        self.ring_if(at, at[3] / 2.0, state);
    }
}

/// Where a property's value is pressed: its words 132 from the row's left.
pub fn property_value(r: [f64; 4], s: f64) -> [f64; 4] {
    let from = 120.0 * s;
    [r[0] + from, r[1] + s, r[2] - from, r[3] - 2.0 * s]
}

impl Palette {
    /// Over what is under the pointer, or pressed.
    pub(crate) fn lit(&self, pressed: bool) -> D2D1_COLOR_F {
        let hover = self.card_hover;
        let a = if pressed { hover.a * 2.0 } else { hover.a };
        D2D1_COLOR_F { a, ..hover }
    }

    /// The palette for what is drawn on black: dark in both themes, the theme's own in high contrast.
    pub(crate) fn on_island(&self) -> Palette {
        if high_contrast() {
            return *self;
        }
        super::island_colors(self)
    }
}

/// A focus ring on a palette of one's own.
pub fn ring_on(ink: &Ink, r: [f64; 4], radius: f64) {
    ring(ink.c, r, radius, &ink.ui, ink.s);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(words: &str, _: bool) -> f64 {
        words.chars().count() as f64 * 7.5
    }

    #[test]
    fn the_island_stays_clear_of_the_window_s_buttons_at_any_width() {
        let items: Vec<Go> = std::iter::once(Go::Drawer).chain(Go::PLACES).collect();
        for s in [1.0, 1.25, 1.5, 2.0] {
            for width in [600, 700, 820, 1000, 1179, 1180, 1440, 2560] {
                for chosen in [None, Some(Go::MyDay), Some(Go::Assigned)] {
                    let w = f64::from(width) * s;
                    let m = |words: &str, bold| wide(words, bold) * s;
                    let bar = bar(w, s, &items, (chosen, 12), &m);
                    let [x, _, long, _] = bar.body;
                    assert!(x >= 0.0 && x + long <= w - CAPTION.0 * s, "{width}@{s}");
                    let places = items.len();
                    // Every place is there, inside it, one after another.
                    assert_eq!(bar.items.len(), places);
                    for pair in bar.items.windows(2) {
                        assert!(pair[0].1[0] + pair[0].1[2] <= pair[1].1[0]);
                    }
                    let last = bar.items.last().unwrap().1;
                    assert!(last[0] + last[2] <= x + long);
                }
            }
        }
    }

    #[test]
    fn a_narrow_window_keeps_the_words_of_the_chosen_place_alone() {
        let words = |width: f64| {
            bar(width, 1.0, &Go::PLACES, (Some(Go::All), 3), &wide)
                .items
                .iter()
                .filter(|(_, _, shown)| *shown)
                .map(|(go, _, _)| *go)
                .collect::<Vec<_>>()
        };
        assert_eq!(words(1440.0).len(), 5);
        assert_eq!(words(1000.0), [Go::All]);
        assert!(words(600.0).is_empty());
        let at = bar(1000.0, 1.0, &Go::PLACES, (Some(Go::All), 3), &wide);
        let r = at.items[4].1;
        assert_eq!(at.hit(r[0] + 1.0, r[1] + 1.0), Some(Go::Calendar));
        assert_eq!(at.hit(at.mark[0], at.mark[1]), None);
        assert!(at.over(at.mark[0], at.mark[1]));
    }
}
