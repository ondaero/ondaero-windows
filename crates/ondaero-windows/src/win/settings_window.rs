// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::cell::RefCell;
use std::path::Path;

use windows::UI::Composition::{
    CompositionDrawingSurface, CompositionStretch, ContainerVisual, SpriteVisual,
};
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext5;
use windows::Win32::Graphics::Dwm::{
    DWMSBT_MAINWINDOW, DWMWA_CAPTION_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT,
    ClientToScreen, GetMonitorInfoW, GetSysColor, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromPoint, MonitorFromRect, SYS_COLOR_INDEX,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE,
    VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetClientRect, GetCursorPos, GetWindowPlacement,
    MF_CHECKED, MF_STRING, MF_UNCHECKED, SPI_GETHIGHCONTRAST, SW_SHOWMAXIMIZED, SW_SHOWNORMAL,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetWindowPlacement, SystemParametersInfoW, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_TOPALIGN, TrackPopupMenuEx, WINDOWPLACEMENT,
};
use windows::core::{HSTRING, Interface, Result, w};
use windows_numerics::Vector2;

use super::graphics::Graphics;
use super::icons::Icons;
use super::nav;
use super::nav::blocks::{self, Go, RAIL, RAIL_LEFT, UNDER_ISLAND};
use super::pages::{Action, Cx, Rect};
use super::paint::{self, Text, color};
use super::text::Texts;
use crate::onboarding::Entry;
use crate::panel::{self, Control, Key, SECTIONS, Section, Tiles, Value};
use crate::settings::{Look, Settings, Shape};

/// Its measures, in pixels at 96 DPI: the island over all, the sections in the rail's place (their icons alone in a
/// narrow window, or folded), the page beside them, one block a group.
const PAGE_RIGHT: f64 = 32.0;
const PAGE_GAP: f64 = 12.0;
/// The page's title and what is under it.
const TITLE_TOP: f64 = UNDER_ISLAND + 14.0;
const PAGE_HEAD: f64 = TITLE_TOP + 38.0 + 18.0;
/// The rail with icons alone: its width, and its items' left.
const MINI: f64 = 60.0;
const MINI_LEFT: f64 = 12.0;
/// A window lower than this has its sections closer together.
const LOW: f64 = 540.0;
/// The scroll bar: how wide at rest and under the pointer, how far from the window's edge, how near the edge the
/// pointer takes it, and how much of the page stays in view when a click beside the thumb turns a page.
const BAR_THIN: f64 = 2.0;
const BAR_WIDE: f64 = 6.0;
const BAR_EDGE: f64 = 4.0;
const BAR_REACH: f64 = 14.0;
const PAGE_KEPT: f64 = 48.0;

/// The scroll bar's thumb, in pixels: where its track starts, its length, its top now, and how far it travels.
struct Bar {
    track: f64,
    thumb: f64,
    top: f64,
    travel: f64,
}
const MOST_PAGE: f64 = 860.0;
const ROW: f64 = 60.0;
const ROW_PADDING: f64 = 20.0;
/// What is under the pointer or has the focus, lit within its block: how far in, and its corners.
const LIT_INSET: f64 = 8.0;
const LIT_RADIUS: f64 = blocks::DRAG_RADIUS;
/// A block: its heading's top, its rows' (without a heading: `BLOCK_FOOT`), the room under them, and between blocks.
const HEADING_TOP: f64 = 18.0;
const HEADING_ROOM: f64 = 48.0;
const BLOCK_FOOT: f64 = 10.0;
const GROUP_GAP: f64 = 14.0;
/// A picker's row: its words over its tiles (PICKER_HEAD), and room under them.
const PICKER_HEAD: f64 = 58.0;
const PICKER_FOOT: f64 = 16.0;
const ISLAND_TILE: (f64, f64) = (132.0, 84.0);
const ISLAND_GAP: f64 = 14.0;
/// The picture in a tile, its name under it.
const PICTURE: f64 = 60.0;
const BOT_TILE: f64 = 50.0;
const BOT_GAP: f64 = 4.0;
/// A choice's box, as wide at least.
const CHOICE: f64 = 150.0;
/// A choice whose words are long ("Automatic (Claude Code)", a model's own name) is as wide as they need, to this.
const CHOICE_MOST: f64 = 250.0;

/// How wide the box of a choice showing `name` is: `CHOICE`'s width, more for long words (their length taken from
/// their letters, so the box, the room it leaves the row's words and where its menu opens agree without measuring).
fn choice_width(name: &str) -> f64 {
    let letters = super::ru::tr(name).chars().count();
    (letters as f64 * 8.0 + 58.0).clamp(CHOICE, CHOICE_MOST)
}
/// A button is this wide at least.
const BUTTON: f64 = 110.0;
/// A question's two buttons (`draw_answers`): each at least this wide, this far apart.
const ANSWER_WIDTH: f64 = 80.0;
const ANSWER_GAP: f64 = 8.0;
const SLIDER_WIDTH: f64 = 180.0;
/// The room after a slider for its high end's word.
const SLIDER_END: f64 = 44.0;
/// The glass slider moves this much a key press.
const SLIDER_STEP: u8 = 5;
/// Ondaero's window no smaller than this while Settings shows (pixels at 96 DPI; it first opens as big as Tasks).
pub const LEAST: (f64, f64) = (600.0, 440.0);
/// The About page's lines, each this tall.
const ABOUT_LINE: f64 = 32.0;

/// The windows' colours: the Island look's (`nav::window_colors`), or high contrast's.
// What Tasks and Settings don't both take yet.
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub(super) struct Palette {
    /// A block's ground (a column, a list, a group of settings); what lies over the page (a menu, a dialog).
    pub(super) surface: D2D1_COLOR_F,
    pub(super) raised: D2D1_COLOR_F,
    pub(super) muted: D2D1_COLOR_F,
    /// A hairline, a field's and a button's outline.
    pub(super) line: D2D1_COLOR_F,
    pub(super) success: D2D1_COLOR_F,
    /// The main button and what is chosen, and the words on them.
    pub(super) solid: D2D1_COLOR_F,
    pub(super) on_solid: D2D1_COLOR_F,
    /// The island's black and what stands on it, in both themes (`on_island` for a whole palette of it).
    pub(super) island: D2D1_COLOR_F,
    pub(super) island_text: D2D1_COLOR_F,
    pub(super) island_muted: D2D1_COLOR_F,
    pub(super) island_line: D2D1_COLOR_F,
    pub(super) island_field: D2D1_COLOR_F,
    // The names below are the older ones; `card` is `surface`, `secondary` is `muted`, `stroke` and `separator` `line`.
    /// The window's own colour.
    pub(super) background: D2D1_COLOR_F,
    pub(super) text: D2D1_COLOR_F,
    pub(super) secondary: D2D1_COLOR_F,
    pub(super) card: D2D1_COLOR_F,
    /// A row under the pointer, lit inside its card; the hairline between a card's rows.
    pub(super) card_hover: D2D1_COLOR_F,
    pub(super) separator: D2D1_COLOR_F,
    pub(super) stroke: D2D1_COLOR_F,
    pub(super) nav_on: D2D1_COLOR_F,
    pub(super) nav_hover: D2D1_COLOR_F,
    /// What stands on `nav_on` in the accent; in high contrast, all of it, `nav_on` being the highlight's colour.
    pub(super) on_nav: D2D1_COLOR_F,
    pub(super) control: D2D1_COLOR_F,
    pub(super) accent: D2D1_COLOR_F,
    pub(super) on_accent: D2D1_COLOR_F,
    /// What deletes, or went wrong; words on it are `background`'s colour.
    pub(super) danger: D2D1_COLOR_F,
    /// The focus ring's outer and inner lines (Windows 11's: the text's colour, then the window's).
    pub(super) focus: D2D1_COLOR_F,
    pub(super) focus_inner: D2D1_COLOR_F,
}

impl Palette {
    /// A greyed row's (one that can't be changed now, as GTK's insensitive rows): its words and its control faded.
    pub(super) fn greyed(self) -> Palette {
        if high_contrast() {
            // The theme's own colour for what can't be used.
            return Palette {
                text: self.secondary,
                muted: self.secondary,
                accent: self.secondary,
                on_accent: self.background,
                danger: self.secondary,
                stroke: self.secondary,
                line: self.secondary,
                solid: self.secondary,
                on_solid: self.background,
                ..self
            };
        }
        let faded = |c: D2D1_COLOR_F| D2D1_COLOR_F { a: c.a * 0.4, ..c };
        Palette {
            text: faded(self.text),
            secondary: faded(self.secondary),
            accent: faded(self.accent),
            on_accent: faded(self.on_accent),
            danger: faded(self.danger),
            muted: faded(self.muted),
            solid: faded(self.solid),
            ..self
        }
    }
}

pub(super) fn palette(dark: bool, accent: D2D1_COLOR_F) -> Palette {
    if high_contrast() {
        // The user's high-contrast colours, as every window takes them.
        let system = |index: SYS_COLOR_INDEX| {
            let c = unsafe { GetSysColor(index) };
            color(
                f64::from(c & 0xFF) / 255.0,
                f64::from((c >> 8) & 0xFF) / 255.0,
                f64::from((c >> 16) & 0xFF) / 255.0,
                1.0,
            )
        };
        let (window, text) = (system(COLOR_WINDOW), system(COLOR_WINDOWTEXT));
        return Palette {
            surface: window,
            raised: window,
            muted: text,
            line: text,
            success: text,
            solid: system(COLOR_HIGHLIGHT),
            on_solid: system(COLOR_HIGHLIGHTTEXT),
            island: window,
            island_text: text,
            island_muted: text,
            island_line: text,
            island_field: window,
            background: window,
            text,
            secondary: system(COLOR_GRAYTEXT),
            card: window,
            card_hover: window,
            separator: text,
            stroke: text,
            nav_on: system(COLOR_HIGHLIGHT),
            nav_hover: window,
            on_nav: system(COLOR_HIGHLIGHTTEXT),
            control: window,
            accent: system(COLOR_HIGHLIGHT),
            on_accent: system(COLOR_HIGHLIGHTTEXT),
            danger: text,
            focus: text,
            focus_inner: window,
        };
    }
    // The rest is `nav::window_colors`'.
    let (paper, ink) = if dark {
        (color(0.0, 0.0, 0.0, 1.0), color(1.0, 1.0, 1.0, 1.0))
    } else {
        (color(1.0, 1.0, 1.0, 1.0), color(0.0, 0.0, 0.0, 1.0))
    };
    Palette {
        surface: paper,
        raised: paper,
        muted: ink,
        line: ink,
        success: ink,
        solid: ink,
        on_solid: paper,
        island: paper,
        island_text: ink,
        island_muted: ink,
        island_line: ink,
        island_field: paper,
        background: paper,
        text: ink,
        secondary: ink,
        card: paper,
        card_hover: paper,
        separator: ink,
        stroke: ink,
        nav_on: paper,
        nav_hover: paper,
        on_nav: accent,
        control: paper,
        accent,
        on_accent: paper,
        danger: ink,
        focus: ink,
        focus_inner: paper,
    }
}

/// What the pointer or the keyboard is on.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Spot {
    /// One of the island's places: Tasks shows it instead.
    Island(Go),
    /// The rail's fold button.
    Collapse,
    /// Back to Tasks as they were.
    Tasks,
    Section(usize),
    Row(Key),
    /// A picker's tile: its row, and which choice it is.
    Tile(Key, usize),
    /// A tab's arrow: its row, and whether it moves the tab left (up the list) rather than right.
    Arrow(Key, bool),
    /// One of the About page's links, by its place among them.
    Link(usize),
    /// A question's buttons in its row (`asking`): the one that does it (true), or Cancel.
    Answer(Key, bool),
}

/// What a click or a key on Settings asks of Isle.
// Settings is the large one, and only ever one at a time.
#[allow(clippy::large_enum_variant)]
pub enum Asked {
    Nothing,
    /// The window shows Tasks instead.
    Tasks,
    /// Tasks, at one of the island's places.
    Go(Go),
    /// The settings as they are to be (saved and shown at once).
    Settings(Settings),
    StartWithWindows(bool),
    DesktopShortcut(bool),
    /// A file or folder for Tasks, picked in Windows' own dialog.
    Pick(super::tasks_window::Pick),
    /// A link, opened in the browser.
    Open(&'static str),
    /// A row's button: what it does, once Isle is free (it may ask first).
    Press(Key),
    /// A choice's menu, shown once Isle is free (a menu runs its own loop of messages): its names, the one chosen
    /// now, and where on the screen it opens.
    Choose {
        key: Key,
        names: &'static [&'static str],
        now: usize,
        at: (i32, i32),
    },
}

pub struct SettingsWindow {
    pub hwnd: HWND,
    visual: SpriteVisual,
    surface: CompositionDrawingSurface,
    section: usize,
    /// The navigation shows its icons alone (as Tasks' does, the two sharing it).
    collapsed: bool,
    hover: Option<Spot>,
    /// What a press began on: a click is what it is let go on, if the same.
    pressed: Option<Spot>,
    /// What has the keyboard's focus, and whether its ring shows (a key was used since the last click).
    focus: Option<Spot>,
    ringed: bool,
    /// The slider being dragged (the glass's, the top bar's).
    dragging: Option<Key>,
    /// The scroll bar: under the pointer (it shows wider, as Windows 11's does), and while its thumb is dragged, how
    /// far down the thumb it was taken.
    bar_hot: bool,
    bar_held: Option<f64>,
    /// The shortcut being set (a recorder clicked): the next keys pressed are it; what was wrong with the last keys
    /// pressed, shown in its row meanwhile.
    pub recording: Option<Key>,
    /// Each About link's words' width as last drawn: a click counts on the words alone.
    link_widths: RefCell<Vec<f64>>,
    /// The row whose button asks first (`questions.rs`), asking now in its place; its two buttons as last drawn
    /// (the one that does it, then Cancel).
    asking: Option<Key>,
    answers: RefCell<[[f64; 4]; 2]>,
    record_hint: Option<&'static str>,
    /// How tall each row whose words take more than a line is, as last measured (`measure`).
    heights: RefCell<Vec<(Key, f64)>>,
    scroll: f64,
    size: (u32, u32),
    /// What the assistant's tiles are drawn with, as the island draws it.
    icons: Icons,
    texts: Texts,
    targets: RefCell<Vec<(Rect, Action)>>,
    hovers: RefCell<crate::motion::Hovers>,
    /// The island as last drawn.
    bar: RefCell<blocks::Bar>,
    /// The section a screen reader was last told of, and what its rows said of how things stand.
    said_rows: RefCell<(Option<usize>, RowWords)>,
    /// What a screen reader was told last.
    #[cfg(test)]
    spoken: RefCell<Vec<super::spoken::Node>>,
    #[cfg(test)]
    said_news: RefCell<Vec<String>>,
}

/// What rows say, by their keys.
type RowWords = Vec<(Key, String)>;

/// Each section's icon, for a rail too narrow for words.
fn section_icon(section: Section) -> &'static str {
    match section {
        Section::Island => "isle-island",
        Section::Pages => "isle-apps",
        Section::Calendar => "isle-calendar",
        Section::Tasks => "isle-tasks",
        Section::Alerts => "isle-bell",
        Section::Usage => "isle-gauge",
        Section::Assistant => "isle-sparkle-symbolic",
        Section::Devices => "isle-devices",
        Section::About => "isle-info-symbolic",
    }
}

/// The picture before a row's words, where it tells something the words don't: an AI's own logo in its colours (the
/// second: drawn as it is), what kind of device, a tab's icon as the island shows it. The other rows have none.
fn row_icon(key: Key) -> Option<(&'static str, bool)> {
    use crate::panel::Plan;
    let plan = |plan: Plan| match plan {
        Plan::Claude => "isle-claude",
        Plan::Codex => "isle-openai",
        Plan::Agy => "isle-agy",
    };
    Some(match key {
        Key::UsagePlan(p) | Key::UsageOrder(p) => (plan(p), true),
        Key::AgentClaude => ("isle-claude", true),
        Key::AgentCodex => ("isle-openai", true),
        Key::HubDevice(place) => (
            match crate::panel::hub_note()
                .devices
                .get(place)
                .map(|device| device.kind.as_str())
            {
                Some("phone" | "android") => "isle-smartphone-symbolic",
                Some("tablet") => "isle-tablet-symbolic",
                _ => "isle-laptop-symbolic",
            },
            false,
        ),
        Key::AppUsage => ("isle-apps", false),
        Key::DevicesPage => ("isle-headphones", false),
        Key::UsageEnabled => ("isle-gauge", false),
        Key::HomeCard(name) => return row_icon(panel::tab_key(name)),
        Key::PageTab(name) => (
            match name {
                "apps" => "isle-apps",
                "devices" => "isle-headphones",
                "usage" => "isle-gauge",
                "home" => "isle-home",
                "music" => "isle-music",
                "mixer" => "isle-output",
                "notifications" => "isle-bell",
                "focus" => "isle-timer",
                "reminders" => "isle-tasks",
                "shelf" => "isle-shelf",
                _ => "isle-calendar",
            },
            false,
        ),
        _ => return None,
    })
}

/// Where a row's words start in its block (pixels at 96 DPI).
fn words_from(key: Key) -> f64 {
    let icon = if row_icon(key).is_some() {
        ROW_ICON + ROW_ICON_GAP
    } else {
        0.0
    };
    ROW_PADDING + icon
}

/// The hot key id Settings tries a recorded shortcut with (on its own window, let go at once).
const RECORD_TRY: i32 = 0x1700;
/// A shortcut's keys as Windows 11 shows them: each in its own cap.
const KEYCAP_HEIGHT: f64 = 28.0;
const KEYCAP_RADIUS: f64 = 8.0;
const KEYCAP_PADDING: f64 = 9.0;
const KEYCAP_GAP: f64 = 4.0;

/// A row's icon's size, and the room from it to the row's words.
const ROW_ICON: f64 = 18.0;
const ROW_ICON_GAP: f64 = 14.0;

/// A field's width (the Devices page's code and address).
const FIELD_WIDTH: f64 = 200.0;
/// A QR code's module, and the white margin around it that scanners need.
const QR_MODULE: f64 = 4.0;
const QR_QUIET: f64 = 4.0;

fn qr_side(modules: usize) -> f64 {
    (modules as f64 + 2.0 * QR_QUIET) * QR_MODULE
}

/// A tab row's arrows (up, then down), each a small button before its switch, the row's middle at `middle`.
fn arrow_rects(right: f64, middle: f64, room: f64, s: f64) -> [[f64; 4]; 2] {
    let size = nav::CONTROL * s;
    let down = right - (ROW_PADDING + room + 4.0) * s - size;
    let up = down - size;
    [
        [up, middle - size / 2.0, size, size],
        [down, middle - size / 2.0, size, size],
    ]
}

/// The room at a row's right end after its arrows, for the controls that have them.
fn arrows_room(control: &Control) -> Option<f64> {
    match control {
        Control::Ordered => Some(nav::SWITCH.0 + 8.0),
        Control::Listed(_) => Some(BUTTON + 4.0),
        _ => None,
    }
}

/// Nothing typed any more in the field that looks for a city.
fn forget_city() {
    panel::note_hub(|note| {
        note.texts.remove(&Entry::City);
    });
}

/// A window colour's tile: its dot, its name under it.
const COLOR_TILE: (f64, f64) = (84.0, 66.0);

/// A tile's size and the gaps between tiles (across, down) for `tiles`.
fn tile_size(tiles: Tiles) -> ((f64, f64), (f64, f64)) {
    match tiles {
        Tiles::Look
        | Tiles::Shape
        | Tiles::Display
        | Tiles::AutoHide
        | Tiles::Space
        | Tiles::Edge => (ISLAND_TILE, (ISLAND_GAP, ISLAND_GAP)),
        Tiles::WindowColor => (COLOR_TILE, (0.0, 0.0)),
        Tiles::BotShape | Tiles::BotColor => ((BOT_TILE, BOT_TILE), (BOT_GAP, BOT_GAP)),
    }
}

/// Where each of a picker row's `count` tiles goes, its row at `y` in a page from `left` to `right`.
fn tile_rects(tiles: Tiles, count: usize, left: f64, right: f64, y: f64, s: f64) -> Vec<[f64; 4]> {
    let (tile, gap) = tile_size(tiles);
    let room = right - left - 2.0 * ROW_PADDING * s;
    let per_line = (((room + gap.0 * s) / ((tile.0 + gap.0) * s)).floor() as usize).max(1);
    (0..count)
        .map(|i| {
            let (line, at) = (i / per_line, i % per_line);
            [
                left + ROW_PADDING * s + at as f64 * (tile.0 + gap.0) * s,
                y + PICKER_HEAD * s + line as f64 * (tile.1 + gap.1) * s,
                tile.0 * s,
                tile.1 * s,
            ]
        })
        .collect()
}

impl SettingsWindow {
    /// Settings in Ondaero's window `hwnd`, drawn in a visual of its own under `root` (the window's, which Tasks
    /// shares).
    pub fn new(hwnd: HWND, graphics: &Graphics, root: &ContainerVisual) -> Result<Self> {
        extend_frame(hwnd);
        let surface = graphics.surface(1, 1)?;
        let visual = graphics.compositor.CreateSpriteVisual()?;
        let brush = graphics
            .compositor
            .CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        visual.SetBrush(&brush)?;
        root.Children()?.InsertAtTop(&visual)?;
        let mut window = Self {
            hwnd,
            visual,
            surface,
            section: 0,
            collapsed: false,
            hover: None,
            pressed: None,
            focus: Some(Spot::Section(0)),
            ringed: false,
            dragging: None,
            bar_hot: false,
            bar_held: None,
            recording: None,
            link_widths: RefCell::default(),
            asking: None,
            answers: RefCell::default(),
            record_hint: None,
            heights: RefCell::default(),
            scroll: 0.0,
            size: (1, 1),
            icons: Icons::window(),
            texts: Texts::new(1.0),
            targets: RefCell::default(),
            said_rows: RefCell::default(),
            #[cfg(test)]
            spoken: RefCell::default(),
            #[cfg(test)]
            said_news: RefCell::default(),
            hovers: RefCell::default(),
            bar: RefCell::default(),
        };
        window.theme();
        window.resize(graphics)?;
        Ok(window)
    }

    fn scale(&self) -> f64 {
        #[cfg(test)]
        if let Some(scale) = super::graphics::pictures::scale() {
            return scale;
        }
        super::frame::scale(self.hwnd)
    }

    /// The lines laid out so far let go (the language changed: they are made again in the new one).
    pub fn forget_texts(&self) {
        self.texts.trim();
    }

    /// The section on show.
    pub fn section(&self) -> Section {
        SECTIONS[self.section.min(SECTIONS.len() - 1)]
    }

    /// Its title bar and backdrop as Windows has them now: dark or light, Mica or (high contrast, or a Windows
    /// without Mica for apps) its own colour.
    pub fn theme(&mut self) {
        backdrop(self.hwnd);
    }

    /// Its surface as big as its window's inside.
    /// Shown in the window, or kept behind Tasks.
    pub fn set_shown(&self, shown: bool) {
        let _ = self.visual.SetIsVisible(shown);
    }

    pub fn resize(&mut self, graphics: &Graphics) -> Result<()> {
        let mut rect = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rect)? };
        let size = (
            (rect.right - rect.left).max(1) as u32,
            (rect.bottom - rect.top).max(1) as u32,
        );
        if size != self.size {
            self.size = size;
            graphics.resize(&self.surface, size.0, size.1)?;
            self.visual.SetSize(Vector2 {
                x: size.0 as f32,
                y: size.1 as f32,
            })?;
        }
        Ok(())
    }

    /// Whether the navigation shows its icons alone: collapsed, or the window too narrow for it (as Tasks').
    fn mini(&self) -> bool {
        self.collapsed || self.narrow()
    }

    fn narrow(&self) -> bool {
        f64::from(self.size.0) < nav::NARROW * self.scale()
    }

    pub fn collapsed(&self) -> bool {
        self.collapsed
    }

    /// `section`'s page shown, from its top.
    pub fn show_section(&mut self, section: Section) {
        if let Some(i) = SECTIONS.iter().position(|s| *s == section)
            && i != self.section
        {
            self.section = i;
            self.scroll = 0.0;
        }
    }

    /// The navigation collapsed or not, as Tasks' was.
    pub fn set_collapsed(&mut self, collapsed: bool) {
        self.collapsed = collapsed;
    }

    /// How tall `row` is in a page `width` pixels wide at scale `s`: a picker's as tall as its tiles need, the others'
    /// as their words do.
    fn row_height(&self, row: &panel::Row, width: f64, s: f64) -> f64 {
        let words = self
            .heights
            .borrow()
            .iter()
            .find(|(key, _)| *key == row.key)
            .map_or(ROW * s, |(_, height)| *height);
        match row.control {
            Control::Qr(modules) => ((qr_side(modules) + 24.0) * s).max(words),
            Control::Picker(names, tiles) => {
                let (tile, gap) = tile_size(tiles);
                let room = width - 2.0 * ROW_PADDING * s;
                let per_line =
                    (((room + gap.0 * s) / ((tile.0 + gap.0) * s)).floor() as usize).max(1);
                let lines = names.len().div_ceil(per_line);
                (PICKER_HEAD + lines as f64 * tile.1 + (lines - 1) as f64 * gap.1 + PICKER_FOOT) * s
            }
            _ => words,
        }
    }

    /// Measures the rows shown now, for `row_height`.
    fn measure(
        &self,
        graphics: &Graphics,
        settings: &Settings,
        starts_with_windows: bool,
        fonts: &RowFonts,
    ) {
        let s = self.scale();
        let layout = self.layout(settings);
        let width = layout.right - layout.left;
        let mut heights = Vec::new();
        for (row, _) in layout.groups.iter().flat_map(|(_, _, rows)| rows) {
            let value = panel::value(row.key, settings, starts_with_windows);
            let words = row_words(graphics, row, self.hint(row), &value, width, s, fonts);
            if let Some((title, sub)) = words {
                let height = title.height + sub.height + (WORDS_GAP + 2.0 * ROW_ABOVE) * s;
                if height > ROW * s {
                    heights.push((row.key, height.ceil()));
                }
            }
        }
        self.heights.replace(heights);
    }

    /// What `row` says in place of its subtitle while it is typed in or waits for a shortcut's keys.
    fn hint(&self, row: &panel::Row) -> Option<&'static str> {
        (self.recording == Some(row.key)).then(|| {
            if row.key == Key::Entry(Entry::City) {
                "Type a city \u{2022} Enter adds the first one found"
            } else if matches!(row.control, Control::Field(_)) {
                "Type, or Ctrl+V to paste \u{2022} Enter when done"
            } else {
                self.record_hint
                    .unwrap_or("Press the new keys \u{2022} Esc cancels \u{2022} Backspace clears")
            }
        })
    }

    /// Where each part is, in the window's pixels, for drawing, clicks and keys alike.
    fn layout(&self, settings: &Settings) -> Layout {
        let s = self.scale();
        let width = f64::from(self.size.0);
        let mini = self.mini();
        let left = if mini { MINI } else { RAIL } * s + PAGE_GAP * s;
        let right = (width - PAGE_RIGHT * s)
            .min(left + MOST_PAGE * s)
            .max(left + 200.0 * s);
        // Down the rail: back to Tasks with the fold button beside it, then the sections.
        let (x, wide) = if mini {
            (MINI_LEFT * s, blocks::ROW * s)
        } else {
            (RAIL_LEFT * s, (RAIL - RAIL_LEFT) * s)
        };
        let low = f64::from(self.size.1) < LOW * s;
        let tall = if low { 32.0 } else { blocks::ROW } * s;
        let gap = if low { 0.0 } else { 2.0 } * s;
        let mut at = TITLE_TOP * s;
        let square = tall;
        let (tasks, fold) = if mini {
            let tasks = [x, at, wide, tall];
            at += tall + gap;
            let fold = [x, at, wide, tall];
            if !self.narrow() {
                at += tall + gap;
            }
            (tasks, fold)
        } else {
            let y = at;
            at += tall + gap;
            (
                [x, y, wide - square - 4.0 * s, tall],
                [x + wide - square, y, square, tall],
            )
        };
        let label = (!mini && !low).then(|| {
            at += 8.0 * s;
            let r = [x, at, wide, 28.0 * s];
            at += 30.0 * s;
            r
        });
        if label.is_none() {
            at += 8.0 * s;
        }
        let sections: Vec<[f64; 4]> = SECTIONS
            .iter()
            .map(|_| {
                let r = [x, at, wide, tall];
                at += tall + gap;
                r
            })
            .collect();
        let rail_end = at;
        let section = SECTIONS[self.section.min(SECTIONS.len() - 1)];
        let mut y = PAGE_HEAD * s - self.scroll;
        let mut groups = Vec::new();
        for group in panel::groups(section, settings) {
            let top = y;
            y += if group.title.is_empty() {
                BLOCK_FOOT
            } else {
                HEADING_ROOM
            } * s;
            let mut rows = Vec::new();
            for mut row in group.rows {
                // The row asking its question has its words, and its two buttons for its own.
                if self.asking == Some(row.key)
                    && let Some(asked) = crate::questions::question(row.key)
                {
                    row.title = asked.title;
                    row.subtitle = asked.subtitle;
                    row.control = Control::Asking(asked.action);
                }
                let height = self.row_height(&row, right - left, s);
                rows.push((row, y));
                y += height;
            }
            y += BLOCK_FOOT * s;
            groups.push((group.title, [left, top, right - left, y - top], rows));
            y += GROUP_GAP * s;
        }
        // The About page's lines after its groups, never over them.
        let mut about = Vec::new();
        if section == Section::About {
            y += BLOCK_FOOT * s;
            for (words, link) in ABOUT {
                about.push((y, words, link));
                y += ABOUT_LINE * s;
            }
            y += BLOCK_FOOT * s;
        }
        Layout {
            left,
            right,
            tasks,
            fold,
            label,
            sections,
            rail_end,
            groups,
            about,
            bottom: y + self.scroll,
        }
    }

    /// Where a menu for `key`'s row opens, on the screen: under its button's left end (as a choice's does).
    pub fn menu_place(&self, key: Key, settings: &Settings) -> Option<(i32, i32)> {
        let layout = self.layout(settings);
        let (row, row_y) = layout
            .groups
            .iter()
            .flat_map(|(_, _, rows)| rows)
            .find(|(row, _)| row.key == key)?;
        let s = self.scale();
        let mut at = POINT {
            x: (layout.right - (ROW_PADDING + BUTTON) * s) as i32,
            y: (row_y
                + (self.row_height(row, layout.right - layout.left, s) + nav::CONTROL * s) / 2.0)
                as i32,
        };
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut at);
        }
        Some((at.x, at.y))
    }

    /// How far the page can scroll.
    fn most_scroll(&self, layout: &Layout) -> f64 {
        (layout.bottom - f64::from(self.size.1) + 24.0 * self.scale()).max(0.0)
    }

    /// The scroll bar when the page is longer than the window: its thumb's top and length along its track, and
    /// how far the thumb travels for the whole of the page (`most`).
    fn bar(&self, most: f64) -> Option<Bar> {
        if most <= 0.0 {
            return None;
        }
        let s = self.scale();
        let height = f64::from(self.size.1);
        let track = (UNDER_ISLAND * s + 8.0 * s, height - 8.0 * s);
        let length = track.1 - track.0;
        let seen = height - UNDER_ISLAND * s;
        let thumb = (length * seen / (seen + most)).max(24.0 * s);
        let travel = (length - thumb).max(1.0);
        Some(Bar {
            track: track.0,
            thumb,
            top: track.0 + travel * self.scroll / most,
            travel,
        })
    }

    /// Whether (`x`, any height) is on the scroll bar: the window's last pixels, wider than the bar is drawn so it
    /// is easy to take.
    fn on_bar(&self, x: f64) -> bool {
        x >= f64::from(self.size.0) - BAR_REACH * self.scale()
    }

    /// Draws it all as it is now.
    pub fn draw(
        &mut self,
        graphics: &Graphics,
        settings: &Settings,
        starts_with_windows: bool,
    ) -> Result<()> {
        let s = self.scale();
        let text = |size: f64, weight: f32| graphics.system_text((size * s) as f32, weight);
        let fonts = RowFonts {
            row: text(blocks::BODY, 500.0)?,
            control: text(blocks::BODY, 400.0)?,
            sub: text(blocks::SMALL, 400.0)?,
        };
        self.measure(graphics, settings, starts_with_windows, &fonts);
        // Rows come and go, and the window changes size: the page never scrolled past its end.
        let most = self.most_scroll(&self.layout(settings));
        self.scroll = self.scroll.clamp(0.0, most);
        let dark = nav::dark();
        let ui = nav::window_colors(dark);
        let nav_fonts = nav::Fonts::new(graphics, s)?;
        let mini = self.mini();
        let narrow = self.narrow();
        let bar_at = &self.bar;
        let pressed = self.pressed;
        let layout = self.layout(settings);
        let section = SECTIONS[self.section.min(SECTIONS.len() - 1)];
        let (tile_font, tile_clock) = (
            (text(blocks::SMALL, 400.0)?, text(blocks::SMALL, 600.0)?),
            text(9.5, 600.0)?,
        );
        let (icons, texts, targets, hovers) =
            (&self.icons, &self.texts, &self.targets, &self.hovers);
        let hover = self.hover;
        let selected = self.section;
        let focus = self.focus.filter(|_| self.ringed);
        let (size, scroll) = (self.size, self.scroll);
        let bar = self.bar(most);
        let bar_wide = self.bar_hot || self.bar_held.is_some();
        if cfg!(test) || super::spoken::wanted(self.hwnd) {
            super::spoken::listen();
        }
        graphics.draw(&self.surface, |context| {
            {
                let _ = paint::pill(
                    context,
                    0.0,
                    0.0,
                    f64::from(size.0),
                    f64::from(size.1),
                    0.0,
                    ui.background,
                );
            }
            let ink = nav::Ink {
                c: context,
                g: graphics,
                icons,
                ui,
                s,
                f: &nav_fonts,
            };
            let state = |spot: Spot, selected: bool| nav::State {
                selected,
                hover: hover == Some(spot),
                pressed: pressed == Some(spot),
                focus: focus == Some(spot),
            };
            let height = f64::from(size.1);
            // The rail: back to Tasks, and the sections.
            if mini {
                ink.button(
                    layout.tasks,
                    "isle-chevron-left-symbolic",
                    state(Spot::Tasks, false),
                );
            } else {
                let back = state(Spot::Tasks, false);
                let r = layout.tasks;
                let lit = ink.capsule_lit(r, back, ui.text);
                let size = 16.0 * s;
                let gx = r[0] + 10.0 * s;
                ink.icon(
                    "isle-chevron-left-symbolic",
                    gx,
                    r[1] + (r[3] - size) / 2.0,
                    size,
                    lit,
                );
                let x = gx + size + 6.0 * s;
                ink.words("Tasks", &nav_fonts.body, x, r, lit, r[0] + r[2] - x);
                if back.focus {
                    ring(context, r, r[3] / 2.0, &ui, s);
                }
            }
            if !narrow {
                ink.button(layout.fold, "isle-panel", state(Spot::Collapse, false));
            }
            if let Some(label) = layout.label {
                ink.rail_label(label, "Settings");
            }
            for (i, (r, section)) in layout.sections.iter().zip(SECTIONS).enumerate() {
                let state = state(Spot::Section(i), i == selected);
                if mini {
                    let lit = ink.capsule_lit(*r, state, ui.muted);
                    let size = blocks::ICON * s;
                    ink.icon(
                        section_icon(section),
                        r[0] + (r[2] - size) / 2.0,
                        r[1] + (r[3] - size) / 2.0,
                        size,
                        lit,
                    );
                    if state.focus {
                        ring(context, *r, r[3] / 2.0, &ui, s);
                    }
                } else {
                    let item = blocks::RailItem {
                        words: section.name(),
                        ..Default::default()
                    };
                    ink.rail_item(*r, item, state);
                }
            }
            let foot = [
                RAIL_LEFT * s,
                height - 44.0 * s,
                (RAIL - RAIL_LEFT) * s,
                28.0 * s,
            ];
            if !mini && foot[1] > layout.rail_end {
                let version = concat!("Version ", env!("CARGO_PKG_VERSION"));
                let x = foot[0] + blocks::RAIL_PAD * s;
                ink.words(version, &fonts.sub, x, foot, ui.muted, foot[2]);
            }
            // The page goes under the island as it scrolls.
            unsafe {
                context.PushAxisAlignedClip(
                    &windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F {
                        left: 0.0,
                        top: (UNDER_ISLAND * s).round() as f32,
                        right: size.0 as f32,
                        bottom: size.1 as f32,
                    },
                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
            }
            super::spoken::within([
                0.0,
                UNDER_ISLAND * s,
                f64::from(size.0),
                height - UNDER_ISLAND * s,
            ]);
            if let Ok(title) = Text::new(graphics, section.name(), &nav_fonts.page, -0.64 * s) {
                let top = TITLE_TOP * s - scroll + (38.0 * s - title.height) / 2.0;
                let _ = title.draw(context, layout.left, top, ui.text);
            }
            for (heading, block, rows) in &layout.groups {
                ink.block(*block);
                if let Ok(heading) = Text::new(graphics, heading, &nav_fonts.block, 0.0) {
                    let _ = heading.draw(
                        context,
                        block[0] + ROW_PADDING * s,
                        block[1] + HEADING_TOP * s,
                        ui.text,
                    );
                }
                for (row, y) in rows {
                    let enabled = panel::enabled(row.key, settings);
                    let height = self.row_height(row, layout.right - layout.left, s);
                    let spot = Spot::Row(row.key);
                    let state = nav::State {
                        hover: enabled && hover == Some(spot),
                        pressed: enabled && pressed == Some(spot),
                        ..Default::default()
                    };
                    draw_row(
                        context,
                        graphics,
                        row,
                        *y,
                        &layout,
                        s,
                        &if enabled { ui } else { ui.greyed() },
                        state,
                        height,
                        panel::value(row.key, settings, starts_with_windows),
                        &fonts,
                        icons,
                        self.hint(row),
                    );
                    if let Control::Asking(action) = row.control {
                        let answer = |does| {
                            let spot = Some(Spot::Answer(row.key, does));
                            nav::State {
                                hover: hover == spot,
                                pressed: pressed == spot,
                                ..Default::default()
                            }
                        };
                        let rects = draw_answers(
                            context,
                            graphics,
                            (row.key, action),
                            (layout.right, y + height / 2.0),
                            s,
                            &ui,
                            &fonts.control,
                            [answer(true), answer(false)],
                        );
                        for (rect, does) in rects.iter().zip([true, false]) {
                            if focus == Some(Spot::Answer(row.key, does)) {
                                ring(context, *rect, rect[3] / 2.0, &ui, s);
                            }
                        }
                        *self.answers.borrow_mut() = rects;
                    }
                    if let Some(room) = arrows_room(&row.control) {
                        // Up the list moves the tab left, down moves it right; neither past an end.
                        let [up, down] = arrow_rects(layout.right, y + height / 2.0, room, s);
                        for (rect, is_up, icon) in [
                            (up, true, "isle-chevron-up-symbolic"),
                            (down, false, "isle-chevron-down-symbolic"),
                        ] {
                            let step = if is_up { -1 } else { 1 };
                            let can = panel::tab_can_move(settings, row.key, step);
                            let spot = Spot::Arrow(row.key, is_up);
                            let state = nav::State {
                                hover: can && hover == Some(spot),
                                pressed: can && pressed == Some(spot),
                                ..Default::default()
                            };
                            let lit = ink.capsule_lit(rect, state, ui.muted);
                            let glyph = if can { lit } else { ui.greyed().text };
                            let size = 16.0 * s;
                            ink.icon(
                                icon,
                                rect[0] + (rect[2] - size) / 2.0,
                                rect[1] + (rect[3] - size) / 2.0,
                                size,
                                glyph,
                            );
                        }
                    }
                    if let Control::Picker(names, tiles) = row.control {
                        let value = panel::value(row.key, settings, starts_with_windows);
                        let chosen = match value {
                            Value::Chosen(i) => i,
                            _ => usize::MAX,
                        };
                        let rects =
                            tile_rects(tiles, names.len(), layout.left, layout.right, *y, s);
                        let bot = Cx {
                            context,
                            graphics,
                            icons,
                            texts,
                            scale: s,
                            glass: false,
                            alpha: 1.0,
                            pointer: None,
                            now: std::time::Instant::now(),
                            targets,
                            live: false,
                            shift: 0.0,
                            hovers,
                            upright: false,
                        };
                        for (i, rect) in rects.iter().enumerate() {
                            draw_tile(
                                &bot,
                                (tiles, i, names[i]),
                                *rect,
                                settings,
                                &ui,
                                (i == chosen, hover == Some(Spot::Tile(row.key, i))),
                                (&tile_font.0, &tile_font.1),
                                &tile_clock,
                            );
                            if focus == Some(Spot::Row(row.key)) && i == chosen {
                                ring(
                                    context,
                                    picture_of(tiles, *rect, s),
                                    blocks::FIELD_RADIUS * s,
                                    &ui,
                                    s,
                                );
                            }
                        }
                    } else if focus == Some(Spot::Row(row.key)) {
                        ring(
                            context,
                            [
                                layout.left + LIT_INSET * s,
                                y + 2.0 * s,
                                layout.right - layout.left - 2.0 * LIT_INSET * s,
                                height - 4.0 * s,
                            ],
                            LIT_RADIUS * s,
                            &ui,
                            s,
                        );
                    }
                }
            }
            if let (Some(first), Some(last)) = (layout.about.first(), layout.about.last()) {
                let top = first.0 - BLOCK_FOOT * s;
                let end = last.0 + (ABOUT_LINE + BLOCK_FOOT - 4.0) * s;
                ink.block([layout.left, top, layout.right - layout.left, end - top]);
            }
            let mut link = 0;
            let about_left = layout.left + ROW_PADDING * s;
            for &(y, words, target) in &layout.about {
                let font = if target.is_some() {
                    &fonts.control
                } else {
                    &fonts.sub
                };
                if let Ok(text) = Text::new(graphics, words, font, 0.0) {
                    let lit = target.is_some() && hover == Some(Spot::Link(link));
                    let ink = if target.is_some() {
                        ui.accent
                    } else if words.starts_with("Ondaero") {
                        ui.text
                    } else {
                        ui.secondary
                    };
                    let _ = text.draw(context, about_left, y + 2.0 * s, ink);
                    if target.is_some() {
                        // Its words' width, the only place a click on it counts.
                        let mut widths = self.link_widths.borrow_mut();
                        if widths.len() <= link {
                            widths.resize(link + 1, 0.0);
                        }
                        widths[link] = text.width;
                    }
                    if lit {
                        // A link's underline under the pointer, as Windows' hyperlinks have.
                        let _ = paint::pill(
                            context,
                            about_left,
                            y + text.baseline + 4.0 * s,
                            text.width,
                            s,
                            0.0,
                            ink,
                        );
                    }
                    if target.is_some() && focus == Some(Spot::Link(link)) {
                        ring(
                            context,
                            [
                                about_left - 4.0 * s,
                                y,
                                text.width + 8.0 * s,
                                text.height + 4.0 * s,
                            ],
                            4.0 * s,
                            &ui,
                            s,
                        );
                    }
                }
                if target.is_some() {
                    link += 1;
                }
            }
            // The page's place along it, when it is longer than the window: Windows 11's scroll bar, thin at rest
            // and wider under the pointer or while dragged.
            if let Some(bar) = &bar {
                let width = if bar_wide { BAR_WIDE } else { BAR_THIN } * s;
                let _ = paint::pill(
                    context,
                    f64::from(size.0) - BAR_EDGE * s - width,
                    bar.top,
                    width,
                    bar.thumb,
                    width / 2.0,
                    ui.muted,
                );
            }
            unsafe { context.PopAxisAlignedClip() };
            super::spoken::outside();
            // The island over it all, the same one Tasks has: its places lead there.
            let bar = blocks::bar(
                f64::from(size.0),
                s,
                &Go::places(),
                (None, 0),
                &|words, bold| ink.bar_words(words, bold),
            );
            ink.island(&bar, 0, blocks::unread(), &|go| {
                state(Spot::Island(go), false)
            });
            *bar_at.borrow_mut() = bar;
        })?;
        if let Some(log) = super::spoken::heard() {
            self.say(log, settings, starts_with_windows);
        }
        Ok(())
    }

    /// What can be pressed on the page, in its order.
    fn spots(&self, settings: &Settings) -> Vec<([f64; 4], Spot)> {
        let s = self.scale();
        let layout = self.layout(settings);
        let places = self.bar.borrow();
        let mut all: Vec<([f64; 4], Spot)> = places
            .items
            .iter()
            .map(|(go, r, _)| (*r, Spot::Island(*go)))
            .collect();
        all.push((layout.tasks, Spot::Tasks));
        if !self.narrow() {
            all.push((layout.fold, Spot::Collapse));
        }
        let sections = layout.sections.iter().enumerate();
        all.extend(sections.map(|(i, r)| (*r, Spot::Section(i))));
        for (row, y) in layout.groups.iter().flat_map(|(_, _, rows)| rows) {
            let height = self.row_height(row, layout.right - layout.left, s);
            let whole = [layout.left, *y, layout.right - layout.left, height];
            match &row.control {
                Control::Note | Control::Qr(_) => {}
                Control::Picker(names, tiles) => {
                    let rects = tile_rects(*tiles, names.len(), layout.left, layout.right, *y, s);
                    let tiles = rects.iter().enumerate();
                    all.extend(tiles.map(|(i, r)| (*r, Spot::Tile(row.key, i))));
                }
                Control::Asking(_) => {
                    let answers = self.answers.borrow();
                    let both = answers.iter().zip([true, false]);
                    all.extend(both.map(|(r, does)| (*r, Spot::Answer(row.key, does))));
                }
                control => {
                    all.push((whole, Spot::Row(row.key)));
                    if let Some(room) = arrows_room(control) {
                        let [up, down] = arrow_rects(layout.right, y + height / 2.0, room, s);
                        all.push((up, Spot::Arrow(row.key, true)));
                        all.push((down, Spot::Arrow(row.key, false)));
                    }
                }
            }
        }
        let links = layout.about.iter().filter(|(_, _, link)| link.is_some());
        let widths = self.link_widths.borrow();
        for (i, &(top, _, _)) in links.enumerate() {
            let width = widths.get(i).copied().unwrap_or(260.0 * s);
            let from = layout.left + ROW_PADDING * s;
            all.push(([from, top, width, 24.0 * s], Spot::Link(i)));
        }
        all
    }

    /// The page told to a screen reader.
    fn say(&self, log: Vec<super::spoken::Said>, settings: &Settings, starts_with_windows: bool) {
        use super::spoken::{self, Kind, Target};
        let tr = |words: &str| super::ru::tr(words).into_owned();
        let layout = self.layout(settings);
        let all = self.spots(settings);
        let rects: Vec<[f64; 4]> = all.iter().map(|(r, _)| *r).collect();
        let row_of = |key| {
            let rows = layout.groups.iter().flat_map(|(_, _, rows)| rows);
            rows.map(|(row, _)| row).find(|row| row.key == key)
        };
        let links: Vec<&str> = (layout.about.iter())
            .filter(|(_, _, link)| link.is_some())
            .map(|(_, words, _)| *words)
            .collect();
        let target = |rect: [f64; 4], spot: Spot| {
            let mut help = String::new();
            let mut enabled = true;
            let (name, kind) = match spot {
                Spot::Island(go) => (Some(tr(go.words())), Kind::Button),
                Spot::Tasks => (Some(tr("Tasks")), Kind::Button),
                Spot::Collapse => (Some(tr("Show or hide the sections")), Kind::Button),
                Spot::Section(i) => (Some(tr(SECTIONS[i].name())), Kind::Pick(i == self.section)),
                Spot::Link(_) => (None, Kind::Link),
                Spot::Answer(..) => (None, Kind::Button),
                Spot::Arrow(key, up) => {
                    let way = tr(if up { "Move up" } else { "Move down" });
                    enabled = panel::tab_can_move(settings, key, if up { -1 } else { 1 });
                    let whose = row_of(key).map_or_else(String::new, |row| tr(row.title));
                    (Some(format!("{way}: {whose}")), Kind::Button)
                }
                Spot::Tile(key, i) => {
                    enabled = panel::enabled(key, settings);
                    let now = panel::value(key, settings, starts_with_windows);
                    let row = row_of(key);
                    let name = match row.map(|row| (&row.control, row.title)) {
                        Some((Control::Picker(names, _), title)) => {
                            format!("{}: {}", tr(title), tr(names[i]))
                        }
                        _ => String::new(),
                    };
                    (Some(name), Kind::Pick(now == Value::Chosen(i)))
                }
                Spot::Row(key) => {
                    enabled = panel::enabled(key, settings);
                    let row = row_of(key);
                    let title = row.map_or_else(String::new, |row| tr(row.title));
                    help = row.map_or_else(String::new, |row| tr(row.subtitle));
                    let control = row.map(|row| &row.control);
                    let with = |words: &str| Some(format!("{title}: {}", tr(words)));
                    match (control, panel::value(key, settings, starts_with_windows)) {
                        (Some(Control::Switch | Control::Ordered), Value::On(on)) => {
                            (Some(title), Kind::Check(on))
                        }
                        (Some(Control::Choice(names)), Value::Chosen(i)) => {
                            (with(names.get(i).copied().unwrap_or("")), Kind::Button)
                        }
                        (Some(Control::Slider(..)), Value::Level(n)) => {
                            (Some(title), Kind::Slider(n))
                        }
                        (Some(Control::Button(word) | Control::Listed(word)), _) => {
                            (with(word), Kind::Button)
                        }
                        (Some(Control::Recorder), Value::Shortcut(keys)) => {
                            let keys = if keys.is_empty() { tr("None") } else { keys };
                            (Some(format!("{title}: {keys}")), Kind::Button)
                        }
                        (Some(Control::Field(_)), Value::Text(words)) => {
                            (Some(title), Kind::Field(words, true))
                        }
                        _ => (Some(title), Kind::Button),
                    }
                }
            };
            Target {
                id: spoken::id(spot),
                name,
                label: None,
                spare: match spot {
                    Spot::Link(i) => links.get(i).map(|words| tr(words)),
                    _ => None,
                },
                help,
                kind,
                rect,
                enabled,
            }
        };
        let log = spoken::among(log, &rects);
        let nodes = spoken::compose(&log, |i| all.get(i).map(|(r, spot)| target(*r, *spot)));
        // A picker's focus is on the one chosen.
        let focus = self.focus.map(|spot| match spot {
            Spot::Row(key)
                if row_of(key).is_some_and(|row| matches!(row.control, Control::Picker(..))) =>
            {
                match panel::value(key, settings, starts_with_windows) {
                    Value::Chosen(i) => Spot::Tile(key, i),
                    _ => spot,
                }
            }
            _ => spot,
        });
        spoken::tell(self.hwnd, nodes.clone(), focus.map(spoken::id), None);
        for words in self.rows_news(&layout) {
            #[cfg(test)]
            self.said_news.borrow_mut().push(words.clone());
            spoken::announce(self.hwnd, words);
        }
        #[cfg(test)]
        self.spoken.replace(nodes);
    }

    /// What the rows say anew while their section is open: a question a row asks, how what was pressed goes or why it
    /// did not.
    fn rows_news(&self, layout: &Layout) -> Vec<String> {
        let tr = |words: &str| super::ru::tr(words).into_owned();
        let rows = layout.groups.iter().flat_map(|(_, _, rows)| rows);
        let now: RowWords = rows
            .filter_map(|(row, _)| {
                let asks = matches!(row.control, Control::Asking(_));
                let hint = self.record_hint.filter(|_| self.recording == Some(row.key));
                let both = || {
                    let both = [row.title, row.subtitle].map(tr);
                    let both = both.iter().filter(|words| !words.is_empty());
                    both.cloned().collect::<Vec<_>>().join(". ")
                };
                let words = match (hint, row.key) {
                    (Some(hint), _) => tr(hint),
                    _ if asks => format!("{} {}", tr(row.title), tr(row.subtitle)),
                    // (Not the devices, whose times change by themselves.)
                    (_, Key::Do(_) | Key::Say(_) | Key::Entry(_)) => both(),
                    (_, Key::HubState | Key::DeleteAccount) => both(),
                    _ => String::new(),
                };
                (!words.is_empty()).then_some((row.key, words))
            })
            .collect();
        let before = (self.said_rows).replace((Some(self.section), now.clone()));
        if before.0 != Some(self.section) {
            return Vec::new();
        }
        let new = now.into_iter().filter(|(key, words)| {
            let was = before.1.iter().find(|(other, _)| other == key);
            match was {
                // Its question taken back, the row is only what it was.
                Some((_, was)) => {
                    let asked = crate::questions::question(*key);
                    was != words && !asked.is_some_and(|q| was.starts_with(&tr(q.title)))
                }
                // A button or a field come with what was pressed are for Tab; a word said is for now.
                None => !matches!(
                    key,
                    Key::Do(_) | Key::Entry(_) | Key::HubState | Key::DeleteAccount
                ),
            }
        });
        new.map(|(_, words)| words).collect()
    }

    /// What a screen reader asked of something on the page.
    pub fn obey(
        &mut self,
        ask: super::spoken::Ask,
        settings: &Settings,
        starts_with_windows: bool,
    ) -> Asked {
        use super::spoken::{self, Ask};
        let (Ask::Press(id) | Ask::Focus(id) | Ask::Write(id, _)) = &ask;
        let all = self.spots(settings);
        let Some((_, spot)) = all.into_iter().find(|(_, spot)| spoken::id(spot) == *id) else {
            return Asked::Nothing;
        };
        self.ringed = true;
        let field = matches!(spot, Spot::Row(Key::Entry(_)));
        self.focus = Some(match spot {
            Spot::Tile(key, _) | Spot::Arrow(key, _) => Spot::Row(key),
            _ => spot,
        });
        let asked = match &ask {
            Ask::Press(_) => self.activate(spot, settings, starts_with_windows),
            Ask::Focus(_) if field => self.activate(spot, settings, starts_with_windows),
            Ask::Focus(_) => Asked::Nothing,
            Ask::Write(_, words) => match spot {
                Spot::Row(key @ Key::Entry(entry)) => {
                    self.recording = Some(key);
                    panel::note_hub(|note| note.texts.entry(entry).or_default().clear());
                    words.chars().for_each(|c| self.typed(c));
                    Asked::Nothing
                }
                Spot::Row(key) if self.is_slider(key, settings) => match words.parse() {
                    Ok(level) => Asked::Settings(panel::set(settings, key, Value::Level(level))),
                    Err(_) => Asked::Nothing,
                },
                _ => Asked::Nothing,
            },
        };
        self.show_focus(settings);
        asked
    }

    /// Whether nothing of the page is at (`x`, `y`) of the window's top: the window is moved by it.
    pub(super) fn free_at(&self, x: f64, y: f64) -> bool {
        y < UNDER_ISLAND * self.scale() && self.bar.borrow().hit(x, y).is_none()
    }

    /// The pointer moved to (`x`, `y`): what is under it lit; the slider follows it while held.
    pub fn pointer(&mut self, x: i32, y: i32, settings: &Settings) -> Option<Asked> {
        // The thumb held: the page follows the pointer, from where the thumb was taken.
        if let Some(held) = self.bar_held {
            let most = self.most_scroll(&self.layout(settings));
            if let Some(bar) = self.bar(most) {
                let along = (f64::from(y) - held - bar.track) / bar.travel;
                self.scroll = (along * most).clamp(0.0, most);
            }
            return Some(Asked::Nothing);
        }
        let hot = self.on_bar(f64::from(x)) && self.dragging.is_none();
        let lit = std::mem::replace(&mut self.bar_hot, hot) != hot;
        let spot = self.spot(f64::from(x), f64::from(y), settings);
        let mut asked = None;
        if let Some(key) = self.dragging {
            asked = self.slide(f64::from(x), key, settings).map(Asked::Settings);
        }
        if lit && spot == self.hover && asked.is_none() {
            return Some(Asked::Nothing);
        }
        if spot != self.hover || asked.is_some() {
            self.hover = spot;
            return Some(asked.unwrap_or(Asked::Nothing));
        }
        None
    }

    /// A press: what it is on is kept for the click; the slider starts following the pointer.
    pub fn press(&mut self, x: i32, y: i32, settings: &Settings) -> Option<Asked> {
        // On the scroll bar: its thumb is taken; beside the thumb, the page moves a window's height that way.
        let most = self.most_scroll(&self.layout(settings));
        if self.on_bar(f64::from(x))
            && let Some(bar) = self.bar(most)
        {
            let y = f64::from(y);
            self.pressed = None;
            if (bar.top..bar.top + bar.thumb).contains(&y) {
                self.bar_held = Some(y - bar.top);
            } else {
                let page = f64::from(self.size.1) - (UNDER_ISLAND + PAGE_KEPT) * self.scale();
                let by = if y < bar.top { -page } else { page };
                self.scroll = (self.scroll + by).clamp(0.0, most);
            }
            return None;
        }
        let spot = self.spot(f64::from(x), f64::from(y), settings);
        self.pressed = spot;
        // A click puts the focus where it is, its ring hidden until a key is used (as Windows does).
        self.ringed = false;
        if spot.is_some() {
            self.focus = spot;
        }
        if let Some(Spot::Row(key)) = spot
            && self.is_slider(key, settings)
        {
            self.dragging = Some(key);
            return self.slide(f64::from(x), key, settings).map(Asked::Settings);
        }
        None
    }

    /// A click (a press let go) at (`x`, `y`), on what the press began on: a section opens; a switch turns; a
    /// choice offers its menu; a link opens.
    pub fn click(
        &mut self,
        x: i32,
        y: i32,
        settings: &Settings,
        starts_with_windows: bool,
    ) -> Asked {
        let pressed = self.pressed.take();
        if self.dragging.take().is_some() || self.bar_held.take().is_some() {
            return Asked::Nothing;
        }
        let spot = self.spot(f64::from(x), f64::from(y), settings);
        match spot {
            Some(hit) if spot == pressed => self.activate(hit, settings, starts_with_windows),
            Some(_) => Asked::Nothing,
            None => {
                // Clicked away: the shortcut stays as it was.
                self.recording = None;
                Asked::Nothing
            }
        }
    }

    /// What using `spot` does (a click on it, or Space or Enter while it has the focus).
    fn activate(&mut self, spot: Spot, settings: &Settings, starts_with_windows: bool) -> Asked {
        // Anything else used, the shortcut being set stays as it was; its own row again stops it. A question asked
        // in a row goes too, unanswered (as a click away from Windows' own does), unless it is its own row.
        let recorded = self.recording.take();
        let asked = self.asking.take();
        match spot {
            Spot::Answer(key, does) => {
                self.focus = Some(Spot::Row(key));
                if does {
                    Asked::Press(key)
                } else {
                    Asked::Nothing
                }
            }
            Spot::Row(key) if asked == Some(key) => {
                self.asking = asked;
                Asked::Nothing
            }
            Spot::Tasks => Asked::Tasks,
            Spot::Island(go) => Asked::Go(go),
            Spot::Collapse => {
                if !self.narrow() {
                    self.collapsed = !self.collapsed;
                }
                self.focus = Some(Spot::Collapse);
                Asked::Nothing
            }
            Spot::Section(i) => {
                if i != self.section {
                    self.section = i;
                    // The Assistant page shows the AIs as they are now (looked for off this thread).
                    if SECTIONS[i] == Section::Assistant {
                        crate::ai::lookup::stale();
                    }
                    self.scroll = 0.0;
                }
                self.focus = Some(Spot::Section(i));
                Asked::Nothing
            }
            Spot::Arrow(key, up) => {
                let step = if up { -1 } else { 1 };
                if panel::tab_can_move(settings, key, step) {
                    Asked::Settings(panel::move_tab(settings, key, step))
                } else {
                    Asked::Nothing
                }
            }
            Spot::Tile(key, i) => {
                self.focus = Some(Spot::Row(key));
                if panel::asks_colour(key, i) {
                    Asked::Press(key)
                } else if panel::value(key, settings, starts_with_windows) == Value::Chosen(i) {
                    Asked::Nothing
                } else {
                    Asked::Settings(panel::set(settings, key, Value::Chosen(i)))
                }
            }
            Spot::Link(i) => self
                .layout(settings)
                .about
                .iter()
                .filter_map(|(_, _, link)| *link)
                .nth(i)
                .map_or(Asked::Nothing, Asked::Open),
            // A greyed row (a Home card without its tab) takes no click and no key.
            Spot::Row(key) if !panel::enabled(key, settings) => Asked::Nothing,
            Spot::Row(key) => {
                let layout = self.layout(settings);
                let Some((row, row_y)) = layout
                    .groups
                    .iter()
                    .flat_map(|(_, _, rows)| rows)
                    .find(|(row, _)| row.key == key)
                else {
                    return Asked::Nothing;
                };
                match (
                    &row.control,
                    panel::value(key, settings, starts_with_windows),
                ) {
                    (Control::Switch | Control::Ordered, Value::On(on)) => {
                        if key == Key::StartWithWindows {
                            Asked::StartWithWindows(!on)
                        } else if key == Key::DesktopShortcut {
                            Asked::DesktopShortcut(!on)
                        } else {
                            Asked::Settings(panel::set(settings, key, Value::On(!on)))
                        }
                    }
                    (Control::Choice(names), Value::Chosen(now)) => {
                        let s = self.scale();
                        let wide = choice_width(names.get(now).copied().unwrap_or(""));
                        let mut at = POINT {
                            x: (layout.right - (ROW_PADDING + wide) * s) as i32,
                            y: (row_y
                                + (self.row_height(row, layout.right - layout.left, s)
                                    + nav::CONTROL * s)
                                    / 2.0) as i32,
                        };
                        unsafe {
                            let _ = ClientToScreen(self.hwnd, &mut at);
                        }
                        Asked::Choose {
                            key,
                            names,
                            now,
                            at: (at.x, at.y),
                        }
                    }
                    // The arrows go from tile to tile; Space or Enter asks for a colour of one's own.
                    (Control::Picker(names, _), _) if panel::asks_colour(key, names.len() - 1) => {
                        Asked::Press(key)
                    }
                    (Control::Recorder, _) => {
                        if recorded != Some(key) {
                            self.recording = Some(key);
                            self.record_hint = None;
                        }
                        Asked::Nothing
                    }
                    (Control::Field(_), _) => {
                        self.recording = Some(key);
                        Asked::Nothing
                    }
                    // Buttons that only change a setting: done at once.
                    (Control::Button(_), _)
                        if matches!(key, Key::ResetPageOrder | Key::IgnoredApp(_)) =>
                    {
                        Asked::Settings(panel::set(settings, key, Value::On(true)))
                    }
                    (Control::Listed(_), _) => {
                        self.focus = None;
                        Asked::Settings(panel::set(settings, key, Value::On(true)))
                    }
                    // The city goes up into the list; the field is empty for another.
                    (Control::Button(_), _) if matches!(key, Key::CityFound(_)) => {
                        let next = panel::set(settings, key, Value::On(true));
                        self.focus = Some(Spot::Row(Key::Entry(Entry::City)));
                        forget_city();
                        Asked::Settings(next)
                    }
                    // One that can't be undone: the row asks first, Cancel the button with the focus.
                    (Control::Button(_), _) if crate::questions::question(key).is_some() => {
                        self.asking = Some(key);
                        self.focus = Some(Spot::Answer(key, false));
                        Asked::Nothing
                    }
                    (Control::Button(_), _) => Asked::Press(key),
                    _ => Asked::Nothing,
                }
            }
        }
    }

    /// A key pressed (`virtual_key`, Shift held or not): the focus moves, the page scrolls, or what has the focus
    /// is used. `None` for a key Settings leaves to Windows.
    pub fn key(
        &mut self,
        virtual_key: u16,
        shift: bool,
        settings: &Settings,
        starts_with_windows: bool,
    ) -> Option<Asked> {
        if let Some(key) = self.recording
            && matches!(key, Key::Entry(_))
        {
            // Enter in the city field adds the first one found, as its own Add would.
            if key == Key::Entry(Entry::City) && virtual_key == VK_RETURN.0 {
                let next = panel::set(settings, Key::CityFound(0), Value::On(true));
                if next != *settings {
                    self.recording = None;
                    forget_city();
                    return Some(Asked::Settings(next));
                }
                return Some(Asked::Nothing);
            }
            return Some(self.type_key(key, virtual_key));
        }
        if let Some(key) = self.recording {
            return Some(self.record(key, virtual_key, settings));
        }
        if let Some(key) = self.asking {
            return Some(self.answer_key(key, virtual_key, settings, starts_with_windows));
        }
        let layout = self.layout(settings);
        // The rows and links in order: what Tab and the arrows go through after the list of sections (not a row
        // that only says something: nothing there to press).
        let mut stops: Vec<Spot> = layout
            .groups
            .iter()
            .flat_map(|(_, _, rows)| rows.iter())
            .filter(|(row, _)| row.control != Control::Note)
            .map(|(row, _)| Spot::Row(row.key))
            .collect();
        let links = layout.about.iter().filter(|(_, _, link)| link.is_some());
        stops.extend((0..links.count()).map(Spot::Link));
        let at = self
            .focus
            .and_then(|focus| stops.iter().position(|&stop| stop == focus));
        let page = f64::from(self.size.1) - (UNDER_ISLAND + 60.0) * self.scale();
        let asked =
            match virtual_key {
                k if k == VK_TAB.0 => {
                    // The island as one stop, then back to Tasks, the fold button and the sections as one stop (the
                    // arrows move within these, as in Windows' own); then the page.
                    let island = match self.focus {
                        Some(island @ Spot::Island(_)) => island,
                        _ => Spot::Island(Go::PLACES[0]),
                    };
                    let collapse = (!self.narrow()).then_some(Spot::Collapse);
                    let all: Vec<Spot> = [island, Spot::Tasks]
                        .into_iter()
                        .chain(collapse)
                        .chain([Spot::Section(self.section)])
                        .chain(stops.iter().copied())
                        .collect();
                    let now = self
                        .focus
                        .and_then(|focus| all.iter().position(|&stop| stop == focus));
                    let next = match now {
                        Some(now) if shift => (now + all.len() - 1) % all.len(),
                        Some(now) => (now + 1) % all.len(),
                        None if shift => all.len() - 1,
                        None => 0,
                    };
                    self.focus = Some(all[next]);
                    Asked::Nothing
                }
                k if k == VK_UP.0 || k == VK_DOWN.0 => {
                    let down = k == VK_DOWN.0;
                    match self.focus {
                        // In the list, the section turns as the focus moves (Windows' Settings does the same).
                        Some(Spot::Section(i)) => {
                            let next = if down {
                                (i + 1).min(SECTIONS.len() - 1)
                            } else {
                                i.saturating_sub(1)
                            };
                            if next != self.section {
                                self.section = next;
                                self.scroll = 0.0;
                                if SECTIONS[next] == Section::Assistant {
                                    crate::ai::lookup::stale();
                                }
                            }
                            self.focus = Some(Spot::Section(next));
                        }
                        _ => match at {
                            Some(at) => {
                                let next = if down {
                                    (at + 1).min(stops.len() - 1)
                                } else {
                                    at.saturating_sub(1)
                                };
                                self.focus = Some(stops[next]);
                            }
                            None => self.focus = stops.first().copied(),
                        },
                    }
                    Asked::Nothing
                }
                k if k == VK_LEFT.0 || k == VK_RIGHT.0 => match self.focus {
                    Some(Spot::Island(go)) => {
                        let all = Go::places();
                        let at = all.iter().position(|g| *g == go).unwrap_or(0);
                        let next = if k == VK_RIGHT.0 {
                            (at + 1).min(all.len() - 1)
                        } else {
                            at.saturating_sub(1)
                        };
                        self.focus = Some(Spot::Island(all[next]));
                        Asked::Nothing
                    }
                    Some(Spot::Row(key)) if self.is_slider(key, settings) => {
                        self.step(key, k == VK_RIGHT.0, settings)
                    }
                    // A city moved up (Left) or down (Right) its list, the focus with it.
                    Some(Spot::Row(key @ Key::City(place))) => {
                        let step = if k == VK_RIGHT.0 { 1 } else { -1 };
                        if panel::tab_can_move(settings, key, step) {
                            self.focus = place
                                .checked_add_signed(step as isize)
                                .map(|to| Spot::Row(Key::City(to)));
                            Asked::Settings(panel::move_tab(settings, key, step))
                        } else {
                            Asked::Nothing
                        }
                    }
                    // A tab, a card or an assistant moved up or down its list, as its two arrows do.
                    Some(Spot::Row(key))
                        if (layout.groups.iter().flat_map(|(_, _, rows)| rows))
                            .any(|(row, _)| row.key == key && row.control == Control::Ordered) =>
                    {
                        let step = if k == VK_RIGHT.0 { 1 } else { -1 };
                        if panel::tab_can_move(settings, key, step) {
                            Asked::Settings(panel::move_tab(settings, key, step))
                        } else {
                            Asked::Nothing
                        }
                    }
                    Some(Spot::Row(key)) => {
                        let picker = layout.groups.iter().flat_map(|(_, _, rows)| rows).find_map(
                            |(row, _)| match row.control {
                                Control::Picker(names, _) if row.key == key => Some(names.len()),
                                _ => None,
                            },
                        );
                        let (Some(count), Value::Chosen(now)) =
                            (picker, panel::value(key, settings, starts_with_windows))
                        else {
                            return None;
                        };
                        let next = if k == VK_RIGHT.0 {
                            (now + 1).min(count - 1)
                        } else {
                            now.saturating_sub(1)
                        };
                        if next == now {
                            Asked::Nothing
                        } else {
                            Asked::Settings(panel::set(settings, key, Value::Chosen(next)))
                        }
                    }
                    _ => return None,
                },
                k if k == VK_SPACE.0 || k == VK_RETURN.0 => {
                    self.activate(self.focus?, settings, starts_with_windows)
                }
                k if k == VK_PRIOR.0 || k == VK_NEXT.0 => {
                    let by = if k == VK_NEXT.0 { page } else { -page };
                    self.scroll = (self.scroll + by).clamp(0.0, self.most_scroll(&layout));
                    Asked::Nothing
                }
                k if k == VK_HOME.0 || k == VK_END.0 => {
                    if k == VK_HOME.0 {
                        self.scroll = 0.0;
                        self.focus = stops.first().copied().or(self.focus);
                    } else {
                        self.scroll = self.most_scroll(&layout);
                        self.focus = stops.last().copied().or(self.focus);
                    }
                    Asked::Nothing
                }
                _ => return None,
            };
        self.ringed = true;
        self.show_focus(settings);
        Some(asked)
    }

    /// The page scrolled so the row or link with the focus is in sight.
    fn show_focus(&mut self, settings: &Settings) {
        let s = self.scale();
        let layout = self.layout(settings);
        let place = match self.focus {
            Some(Spot::Row(key)) => layout
                .groups
                .iter()
                .flat_map(|(_, _, rows)| rows)
                .find(|(row, _)| row.key == key)
                .map(|(row, y)| (*y, self.row_height(row, layout.right - layout.left, s))),
            Some(Spot::Link(i)) => layout
                .about
                .iter()
                .filter(|(_, _, link)| link.is_some())
                .nth(i)
                .map(|&(y, _, _)| (y, ABOUT_LINE * s)),
            _ => None,
        };
        let Some((y, height)) = place else {
            return;
        };
        let (top, bottom) = ((UNDER_ISLAND + 12.0) * s, f64::from(self.size.1) - 16.0 * s);
        let by = if y < top {
            y - top
        } else if y + height > bottom {
            (y + height - bottom).min(y - top)
        } else {
            0.0
        };
        self.scroll = (self.scroll + by).clamp(0.0, self.most_scroll(&layout));
    }

    /// The wheel turned: the page scrolls, never past its ends.
    pub fn wheel(&mut self, delta: i32, settings: &Settings) -> bool {
        self.scroll_by(f64::from(delta) / 120.0 * 48.0 * self.scale(), settings)
    }

    /// The page moved down by `step` pixels (up, if less than none).
    pub fn scroll_by(&mut self, step: f64, settings: &Settings) -> bool {
        let before = self.scroll;
        let most = self.most_scroll(&self.layout(settings));
        self.scroll = (self.scroll - step).clamp(0.0, most);
        self.scroll != before
    }

    /// Whether a finger dragged from here moves the page: the scroll bar and a slider go with it themselves.
    pub fn finger_pans(&self, x: i32, y: i32, settings: &Settings) -> bool {
        let (x, y) = (f64::from(x), f64::from(y));
        !self.on_bar(x)
            && !matches!(self.spot(x, y, settings), Some(Spot::Row(key)) if self.is_slider(key, settings))
    }

    /// Whether the pointer is over a link (its cursor the hand, as Windows' links have).
    pub fn over_link(&self) -> bool {
        matches!(self.hover, Some(Spot::Link(_)))
    }

    /// The pointer left the window.
    pub fn leave(&mut self) -> bool {
        let lit = std::mem::take(&mut self.bar_hot) && self.bar_held.is_none();
        self.hover.take().is_some() || lit
    }

    /// The window lost the keyboard (another window in front): its ring goes, the focus stays where it was.
    pub fn blur(&mut self) -> bool {
        self.dragging = None;
        self.bar_held = None;
        self.pressed = None;
        let recorded = self.recording.take().is_some();
        // A question goes unanswered once another window is used, as Windows' own flyouts close.
        let asked = self.asking.take().is_some();
        std::mem::take(&mut self.ringed) || recorded || asked
    }

    /// A key pressed while a row asks its question (`asking`): Tab and the arrows go between its two buttons, Space and
    /// Enter press the one with the focus (Cancel, until another is chosen), Esc cancels.
    fn answer_key(
        &mut self,
        key: Key,
        virtual_key: u16,
        settings: &Settings,
        starts_with_windows: bool,
    ) -> Asked {
        let on = match self.focus {
            Some(Spot::Answer(asked, does)) if asked == key => does,
            _ => false,
        };
        self.ringed = true;
        match virtual_key {
            k if k == VK_ESCAPE.0 => {
                self.asking = None;
                self.focus = Some(Spot::Row(key));
                Asked::Nothing
            }
            k if [VK_TAB.0, VK_LEFT.0, VK_RIGHT.0, VK_UP.0, VK_DOWN.0].contains(&k) => {
                self.focus = Some(Spot::Answer(key, !on));
                Asked::Nothing
            }
            k if k == VK_SPACE.0 || k == VK_RETURN.0 => {
                self.activate(Spot::Answer(key, on), settings, starts_with_windows)
            }
            _ => Asked::Nothing,
        }
    }

    /// A key pressed while a field is typed in: Backspace takes the last letter, Enter ends it (and presses the
    /// button its step goes on with), Esc and Tab end it, Ctrl+V pastes; letters come as WM_CHAR (`typed`), in the
    /// keyboard's own layout.
    fn type_key(&mut self, key: Key, virtual_key: u16) -> Asked {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_BACK, VK_CONTROL};
        let Key::Entry(entry) = key else {
            return Asked::Nothing;
        };
        match virtual_key {
            k if k == VK_BACK.0 => {
                panel::note_hub(|note| {
                    let text = note.texts.entry(entry).or_default();
                    text.pop();
                    // A code's dash goes with the letter before it.
                    if text.ends_with('-') {
                        text.pop();
                    }
                });
                Asked::Nothing
            }
            k if k == VK_RETURN.0 => {
                self.recording = None;
                entry
                    .submit()
                    .map_or(Asked::Nothing, |act| Asked::Press(Key::Do(act)))
            }
            k if k == VK_ESCAPE.0 || k == VK_TAB.0 => {
                self.recording = None;
                Asked::Nothing
            }
            k if super::field::copy_key(k).is_some() => {
                // Ctrl+C and Ctrl+X: the field's words, all of them (a cut empties it).
                let cut = super::field::copy_key(k) == Some(true);
                let mut words = String::new();
                panel::note_hub(|note| {
                    let text = note.texts.entry(entry).or_default();
                    words.clone_from(text);
                    if cut {
                        text.clear();
                    }
                });
                if !words.is_empty() {
                    super::field::set_clipboard(self.hwnd, &words);
                }
                Asked::Nothing
            }
            0x56 if unsafe { GetKeyState(i32::from(VK_CONTROL.0)) } < 0 => {
                let pasted = super::selection::clipboard_text();
                super::onboarding::paste(entry, &pasted);
                Asked::Nothing
            }
            _ => Asked::Nothing,
        }
    }

    /// Whether letters typed now go into a field (WM_CHAR is then taken).
    pub fn typing(&self) -> bool {
        matches!(self.recording, Some(Key::Entry(_)))
    }

    /// A letter typed into the field being typed in, if it takes it (`Entry::type_char`).
    pub fn typed(&mut self, c: char) {
        let Some(Key::Entry(entry)) = self.recording else {
            return;
        };
        panel::note_hub(|note| entry.type_char(note.texts.entry(entry).or_default(), c));
    }

    /// A key pressed while a shortcut is being set (`recording`): with Ctrl, Alt or the Windows key it is the
    /// shortcut, unless Isle or another app has it already; Esc leaves it as it was, Backspace or Delete clears it.
    fn record(&mut self, key: Key, virtual_key: u16, settings: &Settings) -> Asked {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetKeyState, HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
            VK_BACK, VK_CONTROL, VK_DELETE, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
        };
        let vk = u32::from(virtual_key);
        // Shift, Ctrl, Alt and the Windows keys, left, right or either: still waiting for the key itself.
        if matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5) {
            return Asked::Nothing;
        }
        if virtual_key == VK_ESCAPE.0 {
            self.recording = None;
            return Asked::Nothing;
        }
        if virtual_key == VK_BACK.0 || virtual_key == VK_DELETE.0 {
            self.recording = None;
            return Asked::Settings(panel::set(settings, key, Value::Shortcut(String::new())));
        }
        let held = |k: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY| unsafe {
            GetKeyState(i32::from(k.0)) < 0
        };
        let modifiers = u32::from(held(VK_MENU))
            | u32::from(held(VK_CONTROL)) << 1
            | u32::from(held(VK_SHIFT)) << 2
            | u32::from(held(VK_LWIN) || held(VK_RWIN)) << 3;
        let Some(name) = crate::voice::shortcut_name(modifiers, vk) else {
            self.record_hint = Some(if modifiers & 0b1011 == 0 {
                "Hold Ctrl, Alt or the Windows key with it \u{2022} Esc cancels"
            } else {
                "Use a letter, a number, Space or F1 to F12 \u{2022} Esc cancels"
            });
            return Asked::Nothing;
        };
        // Another of Ondaero's own already.
        let mine = (key != Key::VoiceShortcut && settings.voice_shortcut == name)
            || settings.shortcuts.iter().any(|(page, text)| {
                *text == name && !matches!(key, Key::PageShortcut(p) if p == page)
            });
        if mine {
            self.record_hint =
                Some("Ondaero uses this one already \u{2022} press another, Esc cancels");
            return Asked::Nothing;
        }
        // Another app's: Windows gives a hot key to one app alone (Isle's own are let go while it records).
        let free = unsafe {
            let ok = RegisterHotKey(
                Some(self.hwnd),
                RECORD_TRY,
                HOT_KEY_MODIFIERS(modifiers) | MOD_NOREPEAT,
                vk,
            )
            .is_ok();
            if ok {
                let _ = UnregisterHotKey(Some(self.hwnd), RECORD_TRY);
            }
            ok
        };
        if !free {
            self.record_hint =
                Some("Another app uses this one \u{2022} press another, Esc cancels");
            return Asked::Nothing;
        }
        self.recording = None;
        Asked::Settings(panel::set(settings, key, Value::Shortcut(name)))
    }

    fn spot(&self, x: f64, y: f64, settings: &Settings) -> Option<Spot> {
        let s = self.scale();
        let layout = self.layout(settings);
        if let Some(go) = self.bar.borrow().hit(x, y) {
            return Some(Spot::Island(go));
        }
        // The page is out of sight under the island's strip.
        if y < UNDER_ISLAND * s {
            return None;
        }
        if !self.narrow() && nav::hit(&[layout.fold], x, y).is_some() {
            return Some(Spot::Collapse);
        }
        if nav::hit(&[layout.tasks], x, y).is_some() {
            return Some(Spot::Tasks);
        }
        if let Some(i) = nav::hit(&layout.sections, x, y) {
            return Some(Spot::Section(i));
        }
        for (_, _, rows) in &layout.groups {
            for (row, ry) in rows {
                let height = self.row_height(row, layout.right - layout.left, s);
                if !(x >= layout.left && x <= layout.right && y >= *ry && y <= ry + height) {
                    continue;
                }
                if let Control::Picker(names, tiles) = row.control {
                    let rects = tile_rects(tiles, names.len(), layout.left, layout.right, *ry, s);
                    return rects
                        .iter()
                        .position(|[tx, ty, tw, th]| {
                            x >= *tx && x <= tx + tw && y >= *ty && y <= ty + th
                        })
                        .map(|i| Spot::Tile(row.key, i));
                }
                if let Control::Asking(_) = row.control {
                    let answers = self.answers.borrow();
                    for (rect, does) in answers.iter().zip([true, false]) {
                        let [bx, by, bw, bh] = *rect;
                        if x >= bx && x <= bx + bw && y >= by && y <= by + bh {
                            return Some(Spot::Answer(row.key, does));
                        }
                    }
                }
                if let Some(room) = arrows_room(&row.control) {
                    let [up, down] = arrow_rects(layout.right, ry + height / 2.0, room, s);
                    for (rect, is_up) in [(up, true), (down, false)] {
                        let [ax, ay, aw, ah] = rect;
                        if x >= ax && x <= ax + aw && y >= ay && y <= ay + ah {
                            return Some(Spot::Arrow(row.key, is_up));
                        }
                    }
                    // Beside a small arrow, a press that missed it must not remove the row.
                    if matches!(row.control, Control::Listed(_))
                        && x < layout.right - (ROW_PADDING + room) * s
                    {
                        return None;
                    }
                }
                return Some(Spot::Row(row.key));
            }
        }
        let links = layout.about.iter().filter(|(_, _, link)| link.is_some());
        let widths = self.link_widths.borrow();
        for (i, &(top, _, _)) in links.enumerate() {
            let width = widths.get(i).copied().unwrap_or(260.0 * s);
            let from = layout.left + ROW_PADDING * s;
            if x >= from && x <= from + width && y >= top && y <= top + 24.0 * s {
                return Some(Spot::Link(i));
            }
        }
        None
    }

    /// `key`'s slider set where the pointer is along it.
    fn slide(&self, x: f64, key: Key, settings: &Settings) -> Option<Settings> {
        let s = self.scale();
        let layout = self.layout(settings);
        let x1 = layout.right - (ROW_PADDING + SLIDER_END) * s;
        let x0 = x1 - SLIDER_WIDTH * s;
        let level = (((x - x0) / (x1 - x0)).clamp(0.0, 1.0) * 100.0).round() as u8;
        let next = panel::set(settings, key, Value::Level(level));
        (next != *settings).then_some(next)
    }

    /// `key`'s slider a step to the right or the left (the arrow keys).
    fn step(&self, key: Key, right: bool, settings: &Settings) -> Asked {
        let Value::Level(level) = panel::value(key, settings, false) else {
            return Asked::Nothing;
        };
        let level = if right {
            level.saturating_add(SLIDER_STEP).min(100)
        } else {
            level.saturating_sub(SLIDER_STEP)
        };
        let next = panel::set(settings, key, Value::Level(level));
        if next == *settings {
            Asked::Nothing
        } else {
            Asked::Settings(next)
        }
    }

    /// Whether `key`'s row is a slider.
    fn is_slider(&self, key: Key, settings: &Settings) -> bool {
        self.layout(settings)
            .groups
            .iter()
            .flat_map(|(_, _, rows)| rows)
            .any(|(row, _)| row.key == key && matches!(row.control, Control::Slider(..)))
    }
}

/// The work area (left, top, right, bottom, in screen pixels) of the display the pointer is on, and its scale.
fn pointer_work_area() -> ([i32; 4], f64) {
    let mut at = POINT::default();
    let _ = unsafe { GetCursorPos(&mut at) };
    let monitor = unsafe { MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let _ = unsafe { GetMonitorInfoW(monitor, &mut info) };
    let (mut dpi, mut unused) = (96u32, 96u32);
    let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused) };
    let work = info.rcWork;
    (
        [work.left, work.top, work.right, work.bottom],
        f64::from(dpi.max(96)) / 96.0,
    )
}

/// A window `size` big (pixels at 96 DPI) as it first opens: in the middle of the work area of the display the
/// pointer is on, at its scale, whole inside it. Screen pixels: left, top, width, height.
pub fn first_place_of(size: (f64, f64)) -> (i32, i32, i32, i32) {
    let (work, scale) = pointer_work_area();
    let want = ((size.0 * scale) as i32, (size.1 * scale) as i32);
    let [left, top, right, bottom] =
        crate::layout::centred(work, want, (16.0 * scale).round() as i32);
    (left, top, right - left, bottom - top)
}

/// Ondaero's window, unless maximized, moved (and cut where larger) so what shows of it is whole within the work
/// area of the display it is mostly on: a place kept from another display, scale or taskbar never leaves part of it
/// past the screen's edge. Its frame's own unseen edges (Windows 11's resize borders) may hang past.
pub fn fit_on_screen(hwnd: HWND) {
    use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    use windows::Win32::Graphics::Gdi::MonitorFromWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, IsIconic, IsZoomed, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
    };
    unsafe {
        if IsZoomed(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return;
        }
        let mut window = RECT::default();
        if GetWindowRect(hwnd, &mut window).is_err() {
            return;
        }
        let mut seen = window;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut seen).cast(),
            size_of::<RECT>() as u32,
        )
        .is_err()
        {
            seen = window;
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return;
        }
        let work = info.rcWork;
        let seen_now = [seen.left, seen.top, seen.right, seen.bottom];
        let fitted =
            crate::layout::inside(seen_now, [work.left, work.top, work.right, work.bottom]);
        if fitted == seen_now {
            return;
        }
        // The unseen edges round what shows kept as they are.
        let (left, top) = (seen.left - window.left, seen.top - window.top);
        let (right, bottom) = (window.right - seen.right, window.bottom - seen.bottom);
        let _ = SetWindowPos(
            hwnd,
            None,
            fitted[0] - left,
            fitted[1] - top,
            fitted[2] - fitted[0] + left + right,
            fitted[3] - fitted[1] + top + bottom,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Shows Settings' window where it was last (Windows moves it onto a display if that one is gone), maximized if it
/// was; else where it was made.
pub fn show(hwnd: HWND, path: &Path) {
    let kept = std::fs::read_to_string(path).ok().and_then(|text| {
        let numbers: Vec<i32> = text
            .split_whitespace()
            .map(|n| n.parse().ok())
            .collect::<Option<_>>()?;
        <[i32; 5]>::try_from(numbers).ok()
    });
    if let Some([left, top, right, bottom, maximized]) = kept
        && right > left
        && bottom > top
    {
        // Within the work area of the display it was on (in its own workspace coordinates, as kept).
        let monitor = unsafe {
            MonitorFromRect(
                &RECT {
                    left,
                    top,
                    right,
                    bottom,
                },
                MONITOR_DEFAULTTONEAREST,
            )
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let [left, top, right, bottom] = if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool()
        {
            let (work, screen) = (info.rcWork, info.rcMonitor);
            let (dx, dy) = (work.left - screen.left, work.top - screen.top);
            crate::layout::inside(
                [left, top, right, bottom],
                [
                    work.left - dx,
                    work.top - dy,
                    work.right - dx,
                    work.bottom - dy,
                ],
            )
        } else {
            [left, top, right, bottom]
        };
        let place = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            showCmd: if maximized == 1 {
                SW_SHOWMAXIMIZED.0 as u32
            } else {
                SW_SHOWNORMAL.0 as u32
            },
            rcNormalPosition: RECT {
                left,
                top,
                right,
                bottom,
            },
            ..Default::default()
        };
        if unsafe { SetWindowPlacement(hwnd, &place) }.is_ok() {
            fit_on_screen(hwnd);
            return;
        }
    }
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(hwnd, SW_SHOWNORMAL);
    }
    fit_on_screen(hwnd);
}

/// Where Ondaero's window is kept (`show` puts it back there): its place as it is when not maximized, and whether it
/// is maximized, written whole or not at all.
pub fn remember(hwnd: HWND, path: &Path) {
    let mut place = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    if unsafe { GetWindowPlacement(hwnd, &mut place) }.is_err() {
        return;
    }
    let r = place.rcNormalPosition;
    let maximized = place.showCmd == SW_SHOWMAXIMIZED.0 as u32;
    let text = format!(
        "{} {} {} {} {}\n",
        r.left,
        r.top,
        r.right,
        r.bottom,
        u8::from(maximized)
    );
    let temporary = path.with_extension("new");
    if std::fs::write(&temporary, text).is_ok() {
        let _ = std::fs::rename(&temporary, path);
    }
}

/// A choice's menu, Windows' own, at the screen's point `at` for `owner`; the one picked, if another.
pub fn choose(owner: HWND, names: &[&str], now: usize, at: (i32, i32)) -> Option<usize> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (i, name) in names.iter().enumerate() {
            let _ = AppendMenuW(
                menu,
                MF_STRING | if i == now { MF_CHECKED } else { MF_UNCHECKED },
                i + 1,
                &HSTRING::from(*name),
            );
        }
        let picked = TrackPopupMenuEx(
            menu,
            (TPM_RETURNCMD | TPM_NONOTIFY | TPM_TOPALIGN).0,
            at.0,
            at.1,
            owner,
            None,
        );
        let _ = DestroyMenu(menu);
        (picked.0 > 0 && picked.0 as usize - 1 != now).then(|| picked.0 as usize - 1)
    }
}

/// A group placed: its heading, its block, and its rows with where each goes.
type GroupAt = (&'static str, [f64; 4], Vec<(panel::Row, f64)>);

struct Layout {
    left: f64,
    right: f64,
    /// The rail: back to Tasks, the fold button, the sections' label and items, and where they end.
    tasks: [f64; 4],
    fold: [f64; 4],
    label: Option<[f64; 4]>,
    sections: Vec<[f64; 4]>,
    rail_end: f64,
    groups: Vec<GroupAt>,
    /// The About page's lines: where each goes, its words, and its link.
    about: Vec<(f64, &'static str, Option<&'static str>)>,
    bottom: f64,
}

/// Whether `key`'s button takes away for good what it names, or access to it: its words, and the answer that does it,
/// are in the colour of that.
fn destroys(key: Key) -> bool {
    matches!(
        key,
        Key::ClearClipboard
            | Key::ClearLeftOut
            | Key::ClearAppUsage
            | Key::ClearChat
            | Key::ResetSettings
            | Key::HubDevice(_)
            | Key::EarlierSignIns
            | Key::DeleteAccount
            | Key::ApiToken(_)
            | Key::ForgetHub
    )
}

/// How wide a button saying `word` is, `least` at least (pixels at 96 DPI).
fn button_width(graphics: &Graphics, word: &str, font: &paint::Format, least: f64, s: f64) -> f64 {
    let words = Text::new(graphics, word, font, 0.0).map_or(0.0, |t| t.width);
    (words + 32.0 * s).max(least * s)
}

/// Words in the middle of `rect`.
fn centred(
    context: &ID2D1DeviceContext5,
    graphics: &Graphics,
    word: &str,
    font: &paint::Format,
    [x, y, w, h]: [f64; 4],
    ink: D2D1_COLOR_F,
) {
    if let Ok(label) = Text::new(graphics, word, font, 0.0) {
        let (left, top) = (x + (w - label.width) / 2.0, y + (h - label.height) / 2.0);
        let _ = label.draw(context, left, top, ink);
    }
}

/// A question's buttons at the right end of its row, `right` the page's end and `middle` the row's (Windows 11's own
/// order: the one that does it, filled, then Cancel at the end); where each is, that one first.
#[allow(clippy::too_many_arguments)]
fn draw_answers(
    context: &ID2D1DeviceContext5,
    graphics: &Graphics,
    (key, action): (Key, &str),
    (right, middle): (f64, f64),
    s: f64,
    ui: &Palette,
    font: &paint::Format,
    states: [nav::State; 2],
) -> [[f64; 4]; 2] {
    let h = nav::CONTROL * s;
    let mut edge = right - ROW_PADDING * s;
    let mut rects = [[0.0; 4]; 2];
    let does = if destroys(key) {
        nav::Push::Danger
    } else {
        nav::Push::Primary
    };
    for (place, word, kind) in [(1, "Cancel", nav::Push::Plain), (0, action, does)] {
        let w = button_width(graphics, word, font, ANSWER_WIDTH, s);
        let rect = [edge - w, middle - h / 2.0, w, h];
        let ink = nav::push_box(context, rect, kind, states[place], ui, s);
        centred(context, graphics, word, font, rect, ink);
        rects[place] = rect;
        edge -= w + ANSWER_GAP * s;
    }
    rects
}

/// Windows 11's focus ring round `rect`: its outer line in the text's colour, its inner in the window's.
pub(super) fn ring(
    context: &ID2D1DeviceContext5,
    rect: [f64; 4],
    radius: f64,
    ui: &Palette,
    s: f64,
) {
    // On whole pixels, so no gap opens between the two lines at 125 or 150 %.
    let [x, y, w, h] = paint::snapped(rect);
    let (inner, outer) = (paint::line(s), paint::line(2.0 * s));
    for (out, line, ink) in [
        (inner + outer, outer, ui.focus),
        (inner, inner, ui.focus_inner),
    ] {
        let around = [x - out, y - out, w + 2.0 * out, h + 2.0 * out];
        let _ = paint::outline_pill(context, around, radius + out, ink, line);
    }
}

/// One of a picker's tiles (`tiles`, the `index`th, called `name`) in `rect`: a picture of the island at the top of a
/// screen in that look, shape or size (the others as Settings has them), with its name.
#[allow(clippy::too_many_arguments)]
fn draw_tile(
    cx: &Cx,
    (tiles, index, name): (Tiles, usize, &str),
    rect: [f64; 4],
    settings: &Settings,
    ui: &Palette,
    (chosen, lit): (bool, bool),
    label_fonts: (&super::paint::Format, &super::paint::Format),
    clock_font: &super::paint::Format,
) {
    let (context, s) = (cx.context, cx.scale);
    let [x, y, w, h] = rect;
    // What is chosen: a line round its picture (a colour's dot has its own), its name bold.
    let round = picture_of(tiles, rect, s);
    let label_font = if chosen { label_fonts.1 } else { label_fonts.0 };
    if lit && !chosen {
        let edge = [
            round[0] - 3.0 * s,
            round[1] - 3.0 * s,
            round[2] + 6.0 * s,
            round[3] + 6.0 * s,
        ];
        let radius = edge[3].min((blocks::FIELD_RADIUS + 3.0) * 2.0 * s) / 2.0;
        let _ = paint::outline_pill(context, edge, radius, ui.muted, s);
    }
    if chosen {
        let edge = [
            round[0] - 4.0 * s,
            round[1] - 4.0 * s,
            round[2] + 8.0 * s,
            round[3] + 8.0 * s,
        ];
        let radius = edge[3].min((blocks::FIELD_RADIUS + 4.0) * 2.0 * s) / 2.0;
        let _ = paint::outline_pill(context, edge, radius, ui.accent, 2.0 * s);
    }
    match tiles {
        Tiles::Look | Tiles::Shape => {
            let look = match (tiles, index) {
                (Tiles::Look, 0) => Look::Black,
                (Tiles::Look, _) => Look::Glass,
                _ => settings.look,
            };
            let pill = match tiles {
                Tiles::Shape => index == 1,
                _ => settings.shape == Shape::Pill,
            };
            // The top of a screen (a clear blue sky), the island on it.
            let screen = [x, y, w, PICTURE * s];
            sky(context, screen, s);
            draw_island(cx, screen, (look, pill), clock_font);
            if let Ok(label) = Text::new(cx.graphics, name, label_font, 0.0) {
                let _ = label.draw(
                    context,
                    x + (w - label.width) / 2.0,
                    y + h - label.height,
                    ui.text,
                );
            }
        }
        Tiles::Display => {
            draw_displays(cx, [x, y, w, PICTURE * s], index);
            if let Ok(label) = Text::new(cx.graphics, name, label_font, 0.0) {
                let _ = label.draw(
                    context,
                    x + (w - label.width) / 2.0,
                    y + h - label.height,
                    ui.text,
                );
            }
        }
        Tiles::AutoHide => {
            let screen = [x, y, w, PICTURE * s];
            sky(context, screen, s);
            if index == 2 {
                // A window reaching the top, the island out of its way.
                let _ = paint::pill(
                    context,
                    screen[0] + 10.0 * s,
                    screen[1],
                    screen[2] - 20.0 * s,
                    screen[3] - 8.0 * s,
                    3.0 * s,
                    color(0.93, 0.95, 0.97, 1.0),
                );
                let _ = paint::pill(
                    context,
                    screen[0] + 10.0 * s,
                    screen[1],
                    screen[2] - 20.0 * s,
                    7.0 * s,
                    3.0 * s,
                    color(0.8, 0.84, 0.88, 1.0),
                );
            }
            if index == 0 {
                draw_island(
                    cx,
                    screen,
                    (settings.look, settings.shape == Shape::Pill),
                    clock_font,
                );
            } else {
                // Tucked away: only a hairline at the top where pointing brings it back.
                let _ = paint::pill(
                    context,
                    screen[0] + screen[2] / 2.0 - 18.0 * s,
                    screen[1],
                    36.0 * s,
                    2.0 * s,
                    1.0 * s,
                    color(0.0, 0.0, 0.0, 0.85),
                );
            }
            if let Ok(label) = Text::new(cx.graphics, name, label_font, 0.0) {
                let _ = label.draw(
                    context,
                    x + (w - label.width) / 2.0,
                    y + h - label.height,
                    ui.text,
                );
            }
        }
        Tiles::Edge => {
            let screen = [x, y, w, PICTURE * s];
            sky(context, screen, s);
            // The closed island at that edge, in the middle of it.
            let (iw, ih, gap) = (24.0 * s, 7.0 * s, 3.0 * s);
            let (across, down) = (
                screen[0] + (screen[2] - iw) / 2.0,
                screen[1] + (screen[3] - ih) / 2.0,
            );
            let (ix, iy) = match crate::settings::EDGES[index.min(3)] {
                crate::settings::Edge::Top => (across, screen[1] + gap),
                crate::settings::Edge::Left => (screen[0] + gap, down),
                crate::settings::Edge::Right => (screen[0] + screen[2] - gap - iw, down),
                crate::settings::Edge::Bottom => (across, screen[1] + screen[3] - gap - ih),
            };
            let _ = paint::pill(
                context,
                ix,
                iy,
                iw,
                ih,
                ih / 2.0,
                color(0.04, 0.04, 0.05, 1.0),
            );
            if let Ok(label) = Text::new(cx.graphics, name, label_font, 0.0) {
                let _ = label.draw(
                    context,
                    x + (w - label.width) / 2.0,
                    y + h - label.height,
                    ui.text,
                );
            }
        }
        Tiles::Space => {
            let screen = [x, y, w, PICTURE * s];
            sky(context, screen, s);
            // A maximised window: from the very top, under the island; or from below the island's strip.
            let band = if index == 1 { 9.0 * s } else { 0.0 };
            let window = [screen[0], screen[1] + band, screen[2], screen[3] - band];
            let _ = paint::pill(
                context,
                window[0],
                window[1],
                window[2],
                window[3],
                8.0 * s,
                color(0.93, 0.95, 0.97, 1.0),
            );
            // Its title bar, and its buttons at the right.
            let _ = paint::pill(
                context,
                window[0],
                window[1],
                window[2],
                6.0 * s,
                3.0 * s,
                color(0.8, 0.84, 0.88, 1.0),
            );
            for i in 0..3 {
                let _ = paint::pill(
                    context,
                    window[0] + window[2] - (5.0 + 5.0 * f64::from(i)) * s,
                    window[1] + 2.0 * s,
                    2.5 * s,
                    2.0 * s,
                    0.0,
                    color(0.45, 0.5, 0.56, 1.0),
                );
            }
            draw_island(
                cx,
                screen,
                (settings.look, settings.shape == Shape::Pill),
                clock_font,
            );
            if let Ok(label) = Text::new(cx.graphics, name, label_font, 0.0) {
                let _ = label.draw(
                    context,
                    x + (w - label.width) / 2.0,
                    y + h - label.height,
                    ui.text,
                );
            }
        }
        Tiles::WindowColor => {
            let colors = crate::settings::WINDOW_COLORS;
            let dot = nav::shown_color(colors[index.min(colors.len() - 1)], nav::dark());
            let _ = paint::circle(
                context,
                x + w / 2.0,
                y + 22.0 * s,
                13.0 * s,
                color(dot[0], dot[1], dot[2], 1.0),
            );
            if let Ok(label) = Text::fitted(cx.graphics, name, label_font, 0.0, w - 4.0 * s) {
                let _ = label.draw(
                    context,
                    x + (w - label.width) / 2.0,
                    y + h - 8.0 * s - label.height,
                    ui.text,
                );
            }
        }
        // A colour of one's own not yet picked: the sign that one can be (prefs.js's `customIcon`).
        Tiles::BotColor
            if panel::asks_colour(Key::BotColor, index)
                && crate::bot::hex(&settings.bot_color).is_none() =>
        {
            let size = ROW_ICON * s;
            cx.icons.draw_colored(
                context,
                "isle-plus-symbolic",
                x + (w - size) / 2.0,
                y + (h - size) / 2.0,
                size,
                f64::from(ui.accent.a),
                [ui.accent.r, ui.accent.g, ui.accent.b].map(f64::from),
            );
        }
        Tiles::BotShape | Tiles::BotColor => {
            let shapes = crate::bot::shapes();
            let (shape, color_id): (&str, String) = match tiles {
                Tiles::BotShape => (
                    shapes
                        .get(index)
                        .map_or("circle", |shape| shape.id.as_str()),
                    settings.bot_color.clone(),
                ),
                _ => (
                    settings.bot_shape.as_str(),
                    std::iter::once(crate::bot::NATURAL)
                        .chain(crate::bot::COLORS.iter().map(|c| c.id))
                        .nth(index)
                        .map_or_else(|| settings.bot_color.clone(), str::to_owned),
                ),
            };
            let palette = crate::bot::palette_for(&color_id, &settings.bot_glow, shape);
            let icon = crate::bot::Icon::new(shape, palette);
            let size = 34.0 * s;
            // Its white bodies would be lost on a light block: there they stand on the island's black.
            if ui.surface.r > 0.5 && !high_contrast() {
                let [x, y, w, h] = round;
                let _ = paint::pill(context, x, y, w, h, nav::RADIUS * s, ui.island);
            }
            super::bot::draw_icon(
                cx,
                Rect::new(x + (w - size) / 2.0, y + (h - size) / 2.0, size, size),
                &icon,
                None,
                None,
            );
        }
    }
}

/// The picture of a tile in `rect`, which the line of what is chosen goes round.
fn picture_of(tiles: Tiles, rect: [f64; 4], s: f64) -> [f64; 4] {
    let [x, y, w, h] = rect;
    match tiles {
        Tiles::WindowColor => [x + w / 2.0 - 13.0 * s, y + 9.0 * s, 26.0 * s, 26.0 * s],
        Tiles::BotShape | Tiles::BotColor => [x + 6.0 * s, y + 6.0 * s, w - 12.0 * s, h - 12.0 * s],
        _ => [x, y, w, PICTURE * s],
    }
}

/// A screen's sky, what a tile's picture stands on.
fn sky(context: &ID2D1DeviceContext5, [x, y, w, h]: [f64; 4], s: f64) {
    let blue = color(0.25, 0.44, 0.71, 1.0);
    let _ = paint::pill(context, x, y, w, h, nav::RADIUS * s, blue);
}

/// Two displays side by side in `area`, the main one (with the taskbar) on the left and a window in use on the
/// right, and the island where `choice` puts it: on the main display, on the one with the window in use, or on both.
fn draw_displays(cx: &Cx, area: [f64; 4], choice: usize) {
    let (context, s) = (cx.context, cx.scale);
    let [ax, ay, aw, ah] = area;
    let (w, h) = (50.0 * s, 32.0 * s);
    let gap = 8.0 * s;
    let left = ax + (aw - 2.0 * w - gap) / 2.0;
    let top = ay + (ah - h - 8.0 * s) / 2.0;
    for (i, mx) in [left, left + w + gap].into_iter().enumerate() {
        // The bezel, the screen, the stand.
        let _ = paint::pill(context, mx, top, w, h, 3.0 * s, color(0.55, 0.6, 0.66, 1.0));
        let _ = paint::pill(
            context,
            mx + 2.0 * s,
            top + 2.0 * s,
            w - 4.0 * s,
            h - 4.0 * s,
            2.0 * s,
            color(0.25, 0.44, 0.71, 1.0),
        );
        let _ = paint::pill(
            context,
            mx + w / 2.0 - 3.0 * s,
            top + h,
            6.0 * s,
            4.0 * s,
            0.0,
            color(0.55, 0.6, 0.66, 1.0),
        );
        let _ = paint::pill(
            context,
            mx + w / 2.0 - 9.0 * s,
            top + h + 4.0 * s,
            18.0 * s,
            2.5 * s,
            1.25 * s,
            color(0.55, 0.6, 0.66, 1.0),
        );
        if i == 0 {
            // The main display's taskbar.
            let _ = paint::pill(
                context,
                mx + 2.0 * s,
                top + h - 6.0 * s,
                w - 4.0 * s,
                4.0 * s,
                0.0,
                color(0.1, 0.12, 0.16, 0.85),
            );
        } else {
            // The window in use.
            let _ = paint::pill(
                context,
                mx + 9.0 * s,
                top + 9.0 * s,
                w - 18.0 * s,
                h - 15.0 * s,
                2.0 * s,
                color(0.95, 0.96, 0.98, 1.0),
            );
        }
        // The island at its top: the main display's, the one in use's, or both.
        if choice == 2 || (i == 1) == (choice == 1) {
            let _ = paint::pill(
                context,
                mx + w / 2.0 - 7.0 * s,
                top + 2.0 * s,
                14.0 * s,
                4.0 * s,
                2.0 * s,
                color(0.0, 0.0, 0.0, 1.0),
            );
        }
    }
}

/// A small picture of the island closed at the top of `screen`: black or glass, a notch or a pill, the time in it.
fn draw_island(
    cx: &Cx,
    screen: [f64; 4],
    (look, pill): (Look, bool),
    clock_font: &super::paint::Format,
) {
    use windows_numerics::Matrix3x2;
    let (context, s) = (cx.context, cx.scale);
    let [sx, sy, sw, _] = screen;
    let (width, body) = if pill {
        (52.0 * s, 13.0 * s)
    } else {
        (58.0 * s, 14.0 * s)
    };
    let gap = if pill { 4.0 * s } else { 0.0 };
    let middle = (sw / 2.0).round();
    let outline = crate::shape::Outline {
        left: middle - (width / 2.0).round(),
        right: middle + (width / 2.0).round(),
        bottom: gap + body,
        radius: if pill { body / 2.0 } else { 5.0 * s },
        shoulder: if pill { 0.0 } else { 3.5 * s },
        pill: pill.then_some((gap, body / 2.0)),
        split: None,
    };
    unsafe {
        let mut before = Matrix3x2::default();
        context.GetTransform(&mut before);
        context.SetTransform(&(Matrix3x2::translation(sx as f32, sy as f32) * before));
        if let Some(shape) = paint::geometry(context, &outline).ok().and_then(|g| {
            g.cast::<windows::Win32::Graphics::Direct2D::ID2D1Geometry>()
                .ok()
        }) {
            // Glass: the screen showing through its smoke, a light along its edge.
            let smoke = match look {
                Look::Black => 1.0,
                Look::Glass => 0.5,
            };
            if look.translucent() {
                let _ = paint::fill(context, &shape, color(0.06, 0.07, 0.1, smoke));
                let _ = paint::fill(context, &shape, color(1.0, 1.0, 1.0, 0.06));
            } else {
                let _ = paint::fill(context, &shape, color(0.0, 0.0, 0.0, smoke));
            }
        }
        if let Ok(time) = Text::new(cx.graphics, "9:41", clock_font, 0.0) {
            let _ = time.draw(
                context,
                middle - time.width / 2.0,
                gap + (body - time.height) / 2.0,
                color(1.0, 1.0, 1.0, 1.0),
            );
        }
        context.SetTransform(&before);
    }
}

/// The fonts of a row's title, its controls and its subtitle.
struct RowFonts {
    row: paint::Format,
    /// What is in a button, a choice, a field.
    control: paint::Format,
    sub: paint::Format,
}

/// The room over and under a row's words, when they take more than its usual height.
const ROW_ABOVE: f64 = 11.0;
/// Between a row's name and the line under it.
const WORDS_GAP: f64 = 2.0;

/// The room `row`'s control takes at its right end, in pixels, a gap before it included.
fn control_room(
    graphics: &Graphics,
    row: &panel::Row,
    value: &Value,
    s: f64,
    font: &paint::Format,
) -> f64 {
    let button = |word, least| button_width(graphics, word, font, least, s) + 24.0 * s;
    match row.control {
        Control::Switch => (nav::SWITCH.0 + 24.0) * s,
        Control::Ordered => (nav::SWITCH.0 + 24.0 + 12.0 + 2.0 * nav::CONTROL) * s,
        Control::Listed(_) => (BUTTON + 32.0 + 2.0 * nav::CONTROL) * s,
        Control::Choice(names) => {
            let shown = match value {
                Value::Chosen(i) => names.get(*i).copied().unwrap_or(""),
                _ => "",
            };
            (choice_width(shown) + 24.0) * s
        }
        Control::Slider(..) => (SLIDER_WIDTH + 100.0) * s,
        Control::Button(word) => button(word, BUTTON),
        Control::Recorder => button("Set shortcut", BUTTON).max(190.0 * s),
        Control::Field(_) => (FIELD_WIDTH + 24.0) * s,
        Control::Qr(modules) => (qr_side(modules) + 24.0) * s,
        Control::Picker(..) | Control::Note => 0.0,
        Control::Asking(action) => {
            button(action, ANSWER_WIDTH) + button("Cancel", ANSWER_WIDTH) - 16.0 * s
        }
    }
}

/// `row`'s title and subtitle (`hint` in its place) laid out beside its control in a page `width` pixels wide: each on
/// two lines at most, on one over a picker's tiles.
fn row_words(
    graphics: &Graphics,
    row: &panel::Row,
    hint: Option<&str>,
    value: &Value,
    width: f64,
    s: f64,
    fonts: &RowFonts,
) -> Option<(Text, Text)> {
    let words = width - (words_from(row.key) + ROW_PADDING) * s;
    let most = (words - control_room(graphics, row, value, s, &fonts.control)).max(80.0 * s);
    // What a question says is lost is never cut short.
    let lines = match row.control {
        Control::Picker(..) => 1,
        Control::Asking(_) => 6,
        _ => 2,
    };
    let title = Text::lines(graphics, row.title, &fonts.row, most, lines).ok()?;
    let sub = hint.unwrap_or(row.subtitle);
    let mut sub = Text::lines(graphics, sub, &fonts.sub, most, lines).ok()?;
    if sub.width <= 0.0 {
        // A row with a title alone (a Home card's) has it in the row's middle.
        sub.height = 0.0;
    }
    Some((title, sub))
}

/// One row: its icon, its name and what it does on the left, its control on the right.
#[allow(clippy::too_many_arguments)]
fn draw_row(
    context: &ID2D1DeviceContext5,
    graphics: &Graphics,
    row: &panel::Row,
    y: f64,
    layout: &Layout,
    s: f64,
    ui: &Palette,
    state: nav::State,
    height: f64,
    value: Value,
    fonts: &RowFonts,
    icons: &Icons,
    recording: Option<&str>,
) {
    let (left, right) = (layout.left, layout.right);
    let (row_font, sub_font) = (&fonts.control, &fonts.sub);
    let picker = matches!(row.control, Control::Picker(..));
    // Under the pointer, the row lit inside its card (a picker's tiles light themselves; a row that only says
    // something has nothing to press).
    if !picker && !matches!(row.control, Control::Note | Control::Asking(_)) && state.hover {
        let lit = [
            left + LIT_INSET * s,
            y + 2.0 * s,
            right - left - 2.0 * LIT_INSET * s,
            height - 4.0 * s,
        ];
        if high_contrast() {
            let _ = paint::outline_pill(context, lit, LIT_RADIUS * s, ui.accent, s);
        } else {
            let [x, y, w, h] = lit;
            let _ = paint::pill(context, x, y, w, h, LIT_RADIUS * s, ui.card_hover);
        }
    }
    let text_left = left + words_from(row.key) * s;
    if let Some((title, sub)) = row_words(graphics, row, recording, &value, right - left, s, fonts)
    {
        let block = title.height + sub.height + if sub.height > 0.0 { WORDS_GAP * s } else { 0.0 };
        // A picker's words over its tiles; else in the row's middle.
        let top = if picker {
            y + 12.0 * s
        } else {
            y + (height - block) / 2.0
        };
        let _ = title.draw(context, text_left, top, ui.text);
        let _ = sub.draw(
            context,
            text_left,
            top + title.height + WORDS_GAP * s,
            ui.secondary,
        );
        // Its icon before its words.
        if let Some((icon, own)) = row_icon(row.key) {
            let glyph = ROW_ICON * s;
            let (icon_x, icon_y) = (left + ROW_PADDING * s, y + (height - glyph) / 2.0);
            // OpenAI's logo is one colour, the text's.
            if icon == "isle-openai" {
                let ink = [ui.text.r, ui.text.g, ui.text.b].map(f64::from);
                icons.draw_colored(context, icon, icon_x, icon_y, glyph, 1.0, ink);
            } else if own {
                icons.draw(context, icon, icon_x, icon_y, glyph, 1.0);
            } else {
                icons.draw_colored(
                    context,
                    icon,
                    icon_x,
                    icon_y,
                    glyph,
                    f64::from(ui.muted.a),
                    [ui.muted.r, ui.muted.g, ui.muted.b].map(f64::from),
                );
            }
        }
        // The choice of a picker whose tiles have no names, at the right of its title.
        if let (Control::Picker(names, Tiles::BotShape | Tiles::BotColor), Value::Chosen(i)) =
            (&row.control, &value)
            && let Some(name) = names.get(*i)
            && let Ok(name) = Text::new(graphics, name, sub_font, 0.0)
        {
            let _ = name.draw(
                context,
                right - ROW_PADDING * s - name.width,
                top + (title.height - name.height) / 2.0,
                ui.secondary,
            );
        }
    }
    let middle = y + height / 2.0;
    let edge = right - ROW_PADDING * s;
    // The place of a control `w` pixels wide.
    let control = |w: f64| {
        [
            edge - w,
            middle - nav::CONTROL * s / 2.0,
            w,
            nav::CONTROL * s,
        ]
    };
    match (&row.control, value) {
        (Control::Switch | Control::Ordered, Value::On(on)) => {
            nav::switch(context, (edge, middle), on, state, ui, s);
        }
        (Control::Choice(names), Value::Chosen(i)) => {
            let name = names.get(i).copied().unwrap_or("");
            let rect = control(choice_width(name) * s);
            let [x, _, w, _] = rect;
            let ink = nav::push_box(context, rect, nav::Push::Plain, state, ui, s);
            if let Ok(label) = Text::fitted(graphics, name, row_font, 0.0, w - 50.0 * s) {
                let _ = label.draw(context, x + 16.0 * s, middle - label.height / 2.0, ink);
            }
            let size = 16.0 * s;
            icons.draw_colored(
                context,
                "isle-chevron-down-symbolic",
                x + w - 12.0 * s - size,
                middle - size / 2.0,
                size,
                f64::from(ink.a),
                [ink.r, ink.g, ink.b].map(f64::from),
            );
        }
        (Control::Button(word) | Control::Listed(word), _) => {
            let rect = control(button_width(graphics, word, row_font, BUTTON, s));
            let ink = nav::push_box(context, rect, nav::Push::Plain, state, ui, s);
            let ink = if destroys(row.key) && !high_contrast() {
                ui.danger
            } else {
                ink
            };
            centred(context, graphics, word, row_font, rect, ink);
        }
        (Control::Recorder, Value::Shortcut(text)) => {
            let h = KEYCAP_HEIGHT * s;
            let top = middle - h / 2.0;
            if recording.is_some() {
                // Waiting for the keys: one field, outlined in the accent colour.
                if let Ok(label) = Text::new(graphics, "Press keys\u{2026}", row_font, 0.0) {
                    let rect = control(label.width + 24.0 * s);
                    nav::field_box(context, rect, (true, false, false), ui, s);
                    let _ = label.draw(
                        context,
                        rect[0] + 12.0 * s,
                        middle - label.height / 2.0,
                        ui.secondary,
                    );
                }
            } else if text.is_empty() {
                // None yet: a button to set one.
                let word = "Set shortcut";
                let rect = control(button_width(graphics, word, row_font, BUTTON, s));
                let ink = nav::push_box(context, rect, nav::Push::Plain, state, ui, s);
                centred(context, graphics, word, row_font, rect, ink);
            } else {
                // Each key in its cap, right to left from the edge.
                let caps: Vec<Text> = text
                    .split('+')
                    .filter_map(|part| Text::new(graphics, part, sub_font, 0.0).ok())
                    .collect();
                let mut x = edge;
                for cap in caps.iter().rev() {
                    let w = (cap.width + 2.0 * KEYCAP_PADDING * s).max(h);
                    x -= w;
                    let edge = if state.hover { ui.muted } else { ui.line };
                    let cap_at = [x, top, w, h];
                    let _ = paint::outline_pill(context, cap_at, KEYCAP_RADIUS * s, edge, s);
                    let _ = cap.draw(
                        context,
                        x + (w - cap.width) / 2.0,
                        middle - cap.height / 2.0,
                        ui.text,
                    );
                    x -= KEYCAP_GAP * s;
                }
            }
        }
        (Control::Slider(low, high), Value::Level(level)) => {
            let x1 = edge - SLIDER_END * s;
            let x0 = x1 - SLIDER_WIDTH * s;
            let at = x0 + (x1 - x0) * f64::from(level) / 100.0;
            let _ = paint::pill(
                context,
                x0,
                middle - 2.0 * s,
                x1 - x0,
                4.0 * s,
                2.0 * s,
                ui.line,
            );
            let _ = paint::pill(
                context,
                x0,
                middle - 2.0 * s,
                at - x0,
                4.0 * s,
                2.0 * s,
                ui.solid,
            );
            // Its thumb, larger under the pointer or held, a ring of the block round it.
            let thumb = if state.hover || state.pressed {
                9.0
            } else {
                8.0
            } * s;
            let _ = paint::circle(context, at, middle, thumb + 3.0 * s, ui.surface);
            let _ = paint::circle(context, at, middle, thumb, ui.solid);
            if let (Ok(low), Ok(high)) = (
                Text::new(graphics, low, sub_font, 0.0),
                Text::new(graphics, high, sub_font, 0.0),
            ) {
                let _ = low.draw(
                    context,
                    x0 - 10.0 * s - low.width,
                    middle - low.height / 2.0,
                    ui.secondary,
                );
                let _ = high.draw(
                    context,
                    x1 + 10.0 * s,
                    middle - high.height / 2.0,
                    ui.secondary,
                );
            }
        }
        (Control::Field(empty), Value::Text(text)) => {
            let rect = control(FIELD_WIDTH * s);
            let [x, _, w, _] = rect;
            let editing = recording.is_some();
            nav::field_box(context, rect, (editing, false, state.hover), ui, s);
            let shown = if editing {
                format!("{text}|")
            } else if text.is_empty() {
                (*empty).to_owned()
            } else {
                text.clone()
            };
            let colour = if text.is_empty() && !editing {
                ui.secondary
            } else {
                ui.text
            };
            if let Ok(label) = Text::fitted(graphics, &shown, row_font, 0.0, w - 24.0 * s) {
                let _ = label.draw(context, x + 12.0 * s, middle - label.height / 2.0, colour);
            }
        }
        (Control::Qr(modules), _) => {
            let note = panel::hub_note();
            let rows = if row.key == Key::PersonQr {
                note.person_invite
                    .map(|invite| invite.qr)
                    .unwrap_or_default()
            } else {
                note.invite.map(|(_, rows, _)| rows).unwrap_or_default()
            };
            let side = qr_side(*modules) * s;
            let (x, top) = (edge - side, middle - side / 2.0);
            let white = D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            };
            let black = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            };
            let _ = paint::pill(context, x, top, side, side, blocks::FIELD_RADIUS * s, white);
            let module = QR_MODULE * s;
            let (left, upper) = (x + QR_QUIET * module, top + QR_QUIET * module);
            for (row, line) in rows.iter().enumerate() {
                for (column, dark) in line.bytes().enumerate() {
                    if dark == b'1' {
                        let _ = paint::pill(
                            context,
                            left + column as f64 * module,
                            upper + row as f64 * module,
                            module,
                            module,
                            0.0,
                            black,
                        );
                    }
                }
            }
        }
        _ => {}
    }
}

/// The About page's lines and links: (words, link), after its Updates group.
const ABOUT: [(&str, Option<&str>); 4] = [
    (
        concat!("Ondaero ", env!("CARGO_PKG_VERSION"), " for Windows"),
        None,
    ),
    (
        "Free and open source, under the GNU General Public License",
        None,
    ),
    (
        "Source code on GitHub",
        Some("https://github.com/ondaero/ondaero-windows"),
    ),
    (
        "Report a problem",
        Some("https://github.com/ondaero/ondaero-windows/issues"),
    ),
];

/// The page drawn over the whole of Ondaero's window, Windows' backdrop behind it.
pub(super) fn extend_frame(hwnd: HWND) {
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(
            hwnd,
            &MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            },
        );
    }
}

/// The title bar in the window's own colour, so the two are one (Windows 11; an older one refuses, and keeps its own).
/// In high contrast, the theme's.
pub(super) fn caption(hwnd: HWND) {
    let color = if high_contrast() {
        DWMWA_COLOR_DEFAULT
    } else {
        let c = nav::window_colors(nav::dark()).background;
        let byte = |v: f32| (v * 255.0).round() as u32;
        byte(c.r) | byte(c.g) << 8 | byte(c.b) << 16
    };
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, (&raw const color).cast(), 4);
    }
}

/// The window's title bar and backdrop as Windows has them now: dark or light, and Mica, which shows only until the
/// first page is drawn over it.
pub(super) fn backdrop(hwnd: HWND) {
    let contrast = high_contrast();
    let dark = i32::from(nav::dark() && !contrast);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            4,
        );
        let mica = DWMSBT_MAINWINDOW;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, (&raw const mica).cast(), 4);
    }
    caption(hwnd);
}

/// Whether apps are in dark mode (Settings → Personalisation → Colours).
pub fn dark_mode() -> bool {
    let mut value = 1u32;
    let mut size = 4u32;
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    !(found.is_ok() && value == 1)
}

/// Whether a high-contrast theme is on (Settings → Accessibility → Contrast themes).
pub fn high_contrast() -> bool {
    #[cfg(test)]
    if super::graphics::pictures::contrast() {
        return true;
    }
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some((&raw mut contrast).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok()
        && contrast.dwFlags.contains(HCF_HIGHCONTRASTON)
}

/// Windows' accent colour, lighter in dark mode as Windows' own controls take it.
pub(super) fn accent() -> D2D1_COLOR_F {
    accent_for(dark_mode())
}

/// The same, as it is on a dark or a light window.
pub(super) fn accent_for(dark: bool) -> D2D1_COLOR_F {
    let pick = if dark {
        UIColorType::AccentLight2
    } else {
        UIColorType::AccentDark1
    };
    UISettings::new()
        .and_then(|ui| ui.GetColorValue(pick))
        .map(|c| {
            color(
                f64::from(c.R) / 255.0,
                f64::from(c.G) / 255.0,
                f64::from(c.B) / 255.0,
                1.0,
            )
        })
        .unwrap_or(color(0.298, 0.761, 1.0, 1.0))
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::graphics::pictures;
    use super::super::shelf::tests::{picture, run_for};
    use super::super::with_app;
    use super::*;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_CHAR, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    };

    /// What draws, and Ondaero's window made but never shown.
    pub fn hidden() -> (
        Graphics,
        HWND,
        ContainerVisual,
        windows::System::DispatcherQueueController,
    ) {
        use super::super as win;
        unsafe {
            let _ = win::RoInitialize(win::RO_INIT_SINGLETHREADED);
            let queue = win::CreateDispatcherQueueController(win::DispatcherQueueOptions {
                dwSize: size_of::<win::DispatcherQueueOptions>() as u32,
                threadType: win::DQTYPE_THREAD_CURRENT,
                apartmentType: win::DQTAT_COM_STA,
            })
            .unwrap();
            let g = Graphics::new(win::Compositor::new().unwrap()).unwrap();
            let hwnd = win::main_window_handle().unwrap();
            let root = g.compositor.CreateContainerVisual().unwrap();
            (g, hwnd, root, queue)
        }
    }

    // How what was pressed goes is said while its section is open; a section opened says nothing by itself.
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn what_the_rows_say_anew_is_said() {
        let (g, hwnd, root, _queue) = hidden();
        super::super::ru::choose(crate::settings::Language::English);
        let mut window = SettingsWindow::new(hwnd, &g, &root).unwrap();
        window.size = (1180, 2400);
        let settings = Settings::default();
        let said = |window: &mut SettingsWindow| {
            window.draw(&g, &settings, false).unwrap();
            window.draw(&g, &settings, false).unwrap();
            window.said_news.take()
        };
        panel::note_hub(|n| {
            n.hub = Some("Ondaero".into());
            (n.cloud, n.online) = (true, true);
            (n.role, n.account) = ("owner".into(), "anna@example.test".into());
        });
        assert!(said(&mut window).is_empty());
        window.show_section(Section::Devices);
        assert!(said(&mut window).is_empty());
        panel::note_hub(|n| n.notice = Some("The name was not saved. Try again.".into()));
        assert_eq!(said(&mut window), ["The name was not saved. Try again."]);
        panel::note_hub(|n| n.online = false);
        let news = said(&mut window);
        assert_eq!(news.len(), 1, "{news:?}");
        panel::note_hub(|n| n.online = true);
        assert_eq!(said(&mut window).len(), 1);
        window.asking = Some(Key::DeleteAccount);
        let news = said(&mut window);
        let asked = crate::questions::question(Key::DeleteAccount).unwrap();
        assert!(
            news.len() == 1 && news[0].starts_with(asked.title),
            "{news:?}"
        );
        window.asking = None;
        assert!(said(&mut window).is_empty());
        panel::note_hub(|n| n.delete_status = Some("Try again later".into()));
        let news = said(&mut window);
        assert!(
            news.len() == 1 && news[0].ends_with("Try again later"),
            "{news:?}"
        );
        window.show_section(SECTIONS[0]);
        assert!(said(&mut window).is_empty());
        panel::note_hub(|n| *n = Default::default());
    }

    // Every page of Settings from its top to its foot, light, dark and in high contrast, at 100 and 150 %, and the
    // icons: pictures to be looked at, no window shown.
    #[test]
    #[ignore = "draws pictures: ONDAERO_PICTURES"]
    fn every_page_is_drawn_to_a_file() {
        let dir = std::path::PathBuf::from(std::env::var_os("ONDAERO_PICTURES").unwrap());
        let (g, hwnd, root, _queue) = hidden();
        let mut window = SettingsWindow::new(hwnd, &g, &root).unwrap();
        let settings = Settings::default();
        panel::note_hub(|n| {
            n.hub = Some("Ondaero".into());
            (n.cloud, n.online, n.keys_asked) = (true, true, true);
            (n.role, n.account) = ("owner".into(), "anna@example.test".into());
            n.profile = true;
            n.profile_heard("Анна", "anna@example.test");
            n.devices = [
                ("PC", "windows", true, ""),
                ("Pixel", "phone", false, "27 Nov"),
            ]
            .map(|(name, kind, me, last)| panel::HubDevice {
                id: name.into(),
                name: name.into(),
                kind: kind.into(),
                role: "owner".into(),
                online: me,
                me,
                seen: 0,
                last: last.into(),
            })
            .into();
            n.keys = Some(vec![crate::cloud::ApiKey {
                id: "k".into(),
                name: "Script".into(),
                write: true,
                device: "PC".into(),
                until: "2027-03-18".into(),
            }]);
        });
        for (shade, dark, contrast, scale, wide, high) in [
            ("dark", true, false, 1.0, 1180.0, 1000.0),
            ("light", false, false, 1.0, 1180.0, 1000.0),
            ("dark", true, false, 1.5, 1180.0, 800.0),
            ("light", false, false, 1.25, 1180.0, 800.0),
            ("contrast", false, true, 1.0, 1180.0, 800.0),
            ("narrow", true, false, 1.0, 640.0, 1000.0),
            ("zoomed", true, false, 1.5, 910.0, 485.0),
        ] {
            nav::set_dark(Some(dark));
            pictures::display(Some(scale), contrast);
            window.size = ((wide * scale) as u32, (high * scale) as u32);
            for (i, section) in SECTIONS.into_iter().enumerate() {
                window.show_section(section);
                window.scroll = 0.0;
                window.ringed = false;
                window.draw(&g, &settings, false).unwrap();
                let rows: Vec<Key> = window
                    .layout(&settings)
                    .groups
                    .iter()
                    .flat_map(|(_, _, rows)| rows.iter().map(|(row, _)| row.key))
                    .collect();
                // One row under the pointer, one pressed or with the keyboard's focus.
                window.hover = rows.get(1).map(|key| Spot::Row(*key));
                if i % 2 == 0 {
                    window.focus = rows.get(2).map(|key| Spot::Row(*key));
                    window.ringed = true;
                } else {
                    window.pressed = rows.get(1).map(|key| Spot::Row(*key));
                }
                let percent = (scale * 100.0) as u32;
                if section == Section::Devices && scale == 1.0 {
                    window.asking = Some(Key::DeleteAccount);
                }
                pictures::next(
                    dir.join(format!("settings-{i}-{shade}-{percent}.bmp")),
                    window.size,
                );
                window.draw(&g, &settings, false).unwrap();
                for n in window.spoken.borrow().iter() {
                    assert!(!n.name.trim().is_empty(), "{i} {shade}: {n:?}");
                }
                window.pressed = None;
                window.asking = None;
                let most = window.most_scroll(&window.layout(&settings));
                if most > 0.0 {
                    window.scroll = most;
                    let name = format!("settings-{i}-{shade}-{percent}-foot.bmp");
                    pictures::next(dir.join(name), window.size);
                    window.draw(&g, &settings, false).unwrap();
                }
            }
        }
        // The island's places are pressed, not dragged by; what is beside them moves the window. The keyboard goes from
        // the island to Tasks, the fold button, the sections and the page.
        nav::set_dark(Some(true));
        pictures::display(Some(1.0), false);
        window.size = (1180, 800);
        window.show_section(SECTIONS[0]);
        window.scroll = 200.0;
        window.focus = None;
        window.draw(&g, &settings, false).unwrap();
        let (go, r, _) = window.bar.borrow().items[2];
        let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        assert!(!window.free_at(x, y) && window.free_at(20.0, 20.0));
        assert!(!window.free_at(20.0, UNDER_ISLAND + 40.0));
        assert_eq!(window.spot(x, y, &settings), Some(Spot::Island(go)));
        assert_eq!(window.spot(400.0, UNDER_ISLAND - 2.0, &settings), None);
        let mut stops = Vec::new();
        for _ in 0..5 {
            window.key(VK_TAB.0, false, &settings, false);
            stops.push(window.focus.unwrap());
        }
        assert_eq!(
            stops[..4],
            [
                Spot::Island(Go::PLACES[0]),
                Spot::Tasks,
                Spot::Collapse,
                Spot::Section(0)
            ]
        );
        assert!(matches!(stops[4], Spot::Row(_)));
        window.focus = Some(Spot::Island(Go::PLACES[0]));
        window.key(VK_RIGHT.0, false, &settings, false);
        assert_eq!(window.focus, Some(Spot::Island(Go::PLACES[1])));
        // The icons the windows draw, beside the shared set's own, at the sizes they are drawn.
        pictures::display(None, false);
        let names = [
            "isle-pencil",
            "isle-lock",
            "isle-people",
            "isle-invite",
            "isle-board",
            "isle-filter",
            "isle-week",
            "isle-view",
            "isle-mail",
            "isle-wallet",
            "isle-chat",
            "isle-list",
            "isle-order",
            "isle-devices",
            "isle-island",
            "isle-more",
            "isle-expand",
            "isle-shrink",
            "isle-calendar",
            "isle-home",
            "isle-search",
            "isle-trash",
            "isle-settings",
            "isle-link",
        ];
        let icons = Icons::window();
        for (dark, name) in [(true, "icons-dark.bmp"), (false, "icons-light.bmp")] {
            let ui = nav::window_colors(dark);
            pictures::next(dir.join(name), (24 * 48, 240));
            g.draw(&window.surface, |c| {
                let _ = paint::pill(c, 0.0, 0.0, 1152.0, 240.0, 0.0, ui.background);
                let rgb = [ui.text.r, ui.text.g, ui.text.b].map(f64::from);
                for (i, name) in names.into_iter().enumerate() {
                    let mut y = 12.0;
                    for size in [16.0, 18.0, 20.0, 24.0, 36.0] {
                        icons.draw_colored(c, name, i as f64 * 48.0 + 6.0, y, size, 1.0, rgb);
                        y += size + 20.0;
                    }
                }
            })
            .unwrap();
        }
        nav::set_dark(None);
        panel::note_hub(|n| *n = panel::HubNote::default());
    }

    // Every page of Settings from its top to its foot, dark and narrow: pictures to be looked at.
    #[test]
    #[ignore = "needs a desktop: ONDAERO_TEST_HOME"]
    fn every_page_is_pictured() {
        let home = std::path::PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap());
        let dir = super::super::paths::roaming();
        assert!(dir.starts_with(&home));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            r#"{"language": "russian", "check_updates": false, "voice_assistant": false, "clipboard_history": false}"#,
        )
        .unwrap();
        unsafe {
            super::super::RoInitialize(super::super::RO_INIT_SINGLETHREADED).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let app = super::super::start().unwrap();
            super::super::APP.with(|slot| *slot.borrow_mut() = Some(app));
        }
        with_app(super::super::App::open_settings);
        let hwnd = with_app(|app| app.settings_window.as_ref().unwrap().hwnd).unwrap();
        for (kind, wide, high) in [("wide", 1366, 820), ("narrow", 700, 700)] {
            unsafe {
                use windows::Win32::UI::WindowsAndMessaging::{
                    SWP_NOACTIVATE, SWP_NOMOVE, SetWindowPos,
                };
                SetWindowPos(hwnd, None, 0, 0, wide, high, SWP_NOMOVE | SWP_NOACTIVATE).unwrap();
            }
            run_for(300);
            for (i, section) in SECTIONS.iter().copied().enumerate() {
                for part in 0..4 {
                    let more = with_app(|app| {
                        let window = app.settings_window.as_mut().unwrap();
                        if part == 0 {
                            window.show_section(section);
                        }
                        let most = window.most_scroll(&window.layout(&app.settings));
                        let page = f64::from(window.size.1) * 0.8;
                        window.scroll = (page * f64::from(part)).min(most);
                        app.draw_settings();
                        page * f64::from(part) < most
                    })
                    .unwrap();
                    run_for(250);
                    picture(&format!("s-{kind}-{i}-{part}"), hwnd);
                    if !more {
                        break;
                    }
                }
            }
        }
    }

    /// The world clocks by mouse and keyboard in the whole app, its data in `ONDAERO_TEST_HOME`: two cities found by
    /// name, one added with its Add and one with Enter, put in another order and taken off; each step once. With
    /// `ONDAERO_TEST_SHOTS`, pictures of Settings and of the closed island are asked for.
    #[test]
    #[ignore = "needs a desktop: ONDAERO_TEST_HOME"]
    fn cities_are_picked_in_the_window() {
        let home = std::path::PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap());
        let dir = super::super::paths::roaming();
        assert!(dir.starts_with(&home));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            r#"{"language": "russian", "clock_format": "24h", "check_updates": false, "voice_assistant": false, "clipboard_history": false}"#,
        )
        .unwrap();
        unsafe {
            super::super::RoInitialize(super::super::RO_INIT_SINGLETHREADED).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let app = super::super::start().unwrap();
            super::super::APP.with(|slot| *slot.borrow_mut() = Some(app));
        }
        with_app(|app| {
            app.open_settings();
            app.settings_window
                .as_mut()
                .unwrap()
                .show_section(Section::Calendar);
            app.draw_settings();
        });
        run_for(500);
        let hwnd = with_app(|app| app.settings_window.as_ref().unwrap().hwnd).unwrap();
        let island = with_app(|app| app.island.hwnd).unwrap();
        let shot = |name: &str| {
            run_for(700);
            picture(name, hwnd);
        };
        // A press in the row of `key`: at its right end, or on its arrow up or down.
        let press = |key: Key, arrow: Option<usize>| {
            let (x, y) = with_app(|app| {
                let window = app.settings_window.as_ref().unwrap();
                let s = window.scale();
                let layout = window.layout(&app.settings);
                let (row, y) = layout
                    .groups
                    .iter()
                    .flat_map(|(_, _, rows)| rows)
                    .find(|(row, _)| row.key == key)
                    .unwrap();
                match (arrow, arrows_room(&row.control)) {
                    (Some(which), Some(room)) => {
                        let middle = y + window.row_height(row, 0.0, s) / 2.0;
                        let [x, y, w, h] = arrow_rects(layout.right, middle, room, s)[which];
                        (x + w / 2.0, y + h / 2.0)
                    }
                    _ => (layout.right - (ROW_PADDING + 20.0) * s, y + ROW * s / 2.0),
                }
            })
            .unwrap();
            let at = LPARAM((x as isize & 0xffff) | ((y as isize & 0xffff) << 16));
            unsafe {
                SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(at));
                SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(at));
            }
            run_for(200);
        };
        let letters = |words: &str| {
            for c in words.chars() {
                unsafe {
                    SendMessageW(hwnd, WM_CHAR, Some(WPARAM(c as usize)), Some(LPARAM(0)));
                }
            }
            run_for(200);
        };
        let key = |code: u16| {
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_KEYDOWN,
                    Some(WPARAM(code as usize)),
                    Some(LPARAM(0)),
                );
            }
            run_for(200);
        };
        let picked = || {
            with_app(|app| {
                let names = app.settings.cities.iter().map(|c| c.name.clone());
                names.collect::<Vec<_>>()
            })
            .unwrap()
        };
        let field = Key::Entry(Entry::City);
        shot("c1-empty");
        press(field, None);
        letters("киев");
        shot("c2-found");
        press(Key::CityFound(0), None);
        assert_eq!(picked(), ["Kyiv"]);
        press(field, None);
        letters("нью й");
        shot("c3-new-york");
        key(VK_RETURN.0);
        assert_eq!(picked(), ["Kyiv", "New York"]);
        shot("c4-two");
        run_for(600);
        picture("c5-island", island);
        press(Key::City(0), Some(1));
        assert_eq!(picked()[1], "Kyiv");
        // The keyboard moves it back.
        with_app(|app| {
            app.settings_window.as_mut().unwrap().focus = Some(Spot::Row(Key::City(1)));
        });
        key(VK_LEFT.0);
        assert_eq!(picked()[0], "Kyiv");
        press(field, None);
        letters("токио");
        key(VK_RETURN.0);
        assert_eq!(picked().len(), 3);
        run_for(900);
        picture("c6-island-three", island);
        press(field, None);
        letters("абвгд");
        shot("c7-none");
        press(Key::City(1), None);
        assert_eq!(picked(), ["Kyiv", "Tokyo"]);
        press(Key::IslandCities, None);
        assert!(!with_app(|app| app.settings.island_cities).unwrap());
        run_for(900);
        picture("c8-island-off", island);
    }
}
