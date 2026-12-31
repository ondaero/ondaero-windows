// SPDX-License-Identifier: GPL-3.0-or-later

//! Welcome and the steps after it (onboarding-spec.md, C1–C5): a view of Ondaero's window of its own, beside Tasks
//! and Settings (`Mode::Welcome`), with no navigation. Its screens are welcome.rs's: one column in the middle, large
//! cards to choose from, fields, and a primary button at the foot's right. What is pressed is done by onboarding.rs
//! once the app is free (`Asked::Press`), as Settings' buttons are.

use std::cell::RefCell;

use windows::UI::Composition::{
    CompositionDrawingSurface, CompositionStretch, ContainerVisual, SpriteVisual,
};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, ID2D1Bitmap1, ID2D1DeviceContext5,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_BACK, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE,
    VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{PCWSTR, Result};
use windows_numerics::Vector2;

use super::graphics::Graphics;
use super::icons::Icons;
use super::nav::{self, CARD_RADIUS, Push, RADIUS, State};
use super::paint::{self, Format, Text, color};
use super::settings_window::{Asked, Palette, backdrop, extend_frame, high_contrast, ring};
use crate::onboarding::{CodeKind, Entry, Step};
use crate::panel::{self, Key};
use crate::welcome::{self, Measure, Part, Placed, Screen, Stop};

/// How far a turn of the wheel scrolls, in pixels at 96 DPI.
const WHEEL: f64 = 48.0;

/// The fonts of the screens (Segoe UI Variable, as Windows 11's own setup screens).
struct Fonts {
    title: Format,
    header: Format,
    card: Format,
    body: Format,
    small: Format,
    label: Format,
    number: Format,
}

impl Fonts {
    fn new(graphics: &Graphics, s: f64) -> Result<Self> {
        let font = |size: f64, weight: f32| graphics.system_text((size * s) as f32, weight);
        Ok(Self {
            title: font(22.0, 600.0)?,
            header: font(22.0, 600.0)?,
            card: font(17.0, 600.0)?,
            body: font(14.0, 400.0)?,
            small: font(12.0, 400.0)?,
            label: font(13.0, 600.0)?,
            number: font(40.0, 600.0)?,
        })
    }
}

pub struct WelcomeWindow {
    pub hwnd: HWND,
    visual: SpriteVisual,
    surface: CompositionDrawingSurface,
    size: (u32, u32),
    hover: Option<Stop>,
    /// What a press began on: a click is what it is let go on, if the same.
    pressed: Option<Stop>,
    /// What has the keyboard's focus (a field: typed in), and whether its ring shows (a key was used since the last
    /// click).
    focus: Option<Stop>,
    ringed: bool,
    scroll: f64,
    /// The screen shown last, by its step and how it is (the code's kind, waiting for approval): another starts at
    /// its top, the focus in its first field.
    shown: Option<(Step, CodeKind, bool)>,
    /// The field a problem was last said under: a new one takes the focus there.
    error_at: Option<Entry>,
    /// The screen and where its parts were, as last drawn: what the pointer and the keys go by.
    screen: Option<Screen>,
    placed: Placed,
    icons: Icons,
    /// Ondaero's icon as a bitmap, as big as it was last drawn.
    logo: RefCell<Option<(u32, ID2D1Bitmap1)>>,
}

impl WelcomeWindow {
    /// Welcome in Ondaero's window `hwnd`, drawn in a visual of its own under `root` (the window's, which Tasks and
    /// Settings share).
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
            size: (1, 1),
            hover: None,
            pressed: None,
            focus: None,
            ringed: false,
            scroll: 0.0,
            shown: None,
            error_at: None,
            screen: None,
            placed: Placed::default(),
            icons: Icons::default(),
            logo: RefCell::default(),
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
        f64::from(unsafe { GetDpiForWindow(self.hwnd) }.max(96)) / 96.0
    }

    /// Its title bar and backdrop as Windows has them now.
    pub fn theme(&mut self) {
        backdrop(self.hwnd);
    }

    /// Shown in the window, or kept behind Tasks or Settings.
    pub fn set_shown(&self, shown: bool) {
        let _ = self.visual.SetIsVisible(shown);
    }

    /// Its surface as big as its window's inside.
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

    /// What was made on the graphics device let go (it was lost: graphics.rs's `recover`).
    pub fn forget(&self) {
        self.icons.forget();
        self.logo.borrow_mut().take();
    }

    /// The screen now: a new one from its top, the focus in its first field (typing starts at once).
    fn follow(&mut self, screen: &Screen, kind: CodeKind, error_at: Option<Entry>) {
        let now = (
            screen.step,
            kind,
            screen.parts.iter().any(|p| matches!(p, Part::Number(_))),
        );
        let stops = screen.stops();
        if self.shown != Some(now) {
            self.shown = Some(now);
            self.scroll = 0.0;
            self.hover = None;
            self.pressed = None;
            self.focus = screen.first_field();
        } else if self
            .screen
            .as_ref()
            .is_some_and(|last| last.busy && !screen.busy)
            && screen.step == Step::EmailCode
        {
            self.focus = screen.first_field();
            self.scroll = 0.0;
        } else if self.focus.is_some_and(|focus| !stops.contains(&focus)) {
            self.focus = screen.first_field();
        }
        // A problem with a field: typed in again there.
        if error_at != self.error_at {
            self.error_at = error_at;
            if let Some(entry) = error_at
                && let Some(stop) = stops
                    .iter()
                    .find(|stop| screen.entry(**stop) == Some(entry))
            {
                self.focus = Some(*stop);
            }
        }
    }

    pub fn draw(&mut self, graphics: &Graphics) -> Result<()> {
        let note = panel::hub_note();
        let Some(screen) = welcome::screen(&note) else {
            return Ok(());
        };
        self.follow(&screen, note.flow.code_kind, note.flow.error_at);
        let s = self.scale();
        let fonts = Fonts::new(graphics, s)?;
        let size = (f64::from(self.size.0), f64::from(self.size.1));
        let measure = |m: Measure| match m {
            Measure::Lines(words, width) => {
                Text::wrapped(graphics, words, &fonts.body, 0.0, width).map_or(0.0, |t| t.height)
            }
            Measure::Width(words) => {
                Text::new(graphics, words, &fonts.body, 0.0).map_or(0.0, |t| t.width)
            }
        };
        let placed = welcome::place(&screen, size, s, self.scroll, &measure);
        self.scroll = self.scroll.clamp(0.0, placed.most_scroll);
        // The same colours as the window it stands before.
        let ui = nav::window_colors(nav::dark());
        let pen = Pen {
            g: graphics,
            ui,
            s,
            f: &fonts,
            icons: &self.icons,
            busy: screen.busy && !note.flow.recover_open,
        };
        let look = |stop: Stop| Look {
            hover: self.hover == Some(stop),
            pressed: self.pressed == Some(stop),
            ring: self.ringed && self.focus == Some(stop),
        };
        let focus = self.focus;
        let logo = &self.logo;
        graphics.draw(&self.surface, |c| {
            let _ = paint::pill(c, 0.0, 0.0, size.0, size.1, 0.0, ui.background);
            if let (Some(words), Some(r)) = (&screen.header, placed.header) {
                pen.words_in(c, words, &fonts.header, r, ui.text);
            }
            if let Some(r) = placed.back {
                pen.back(c, r, look(Stop::Back));
            }
            for (place, (part, r)) in screen.parts.iter().zip(&placed.parts).enumerate() {
                let stop = Stop::Part(place);
                match part {
                    Part::Logo => pen.logo(c, *r, logo),
                    Part::Tick => pen.tick(c, *r),
                    Part::Title(words) => pen.centred(c, words, &fonts.title, *r, ui.text, 0.0),
                    Part::Subtitle(words) => {
                        pen.centred(c, words, &fonts.body, *r, ui.secondary, 0.0);
                    }
                    Part::Heading(words) => pen.words_in(c, words, &fonts.label, *r, ui.text),
                    Part::Card(card) => pen.card(c, card, *r, look(stop)),
                    Part::Field(field) => {
                        let text = note.text(field.entry);
                        pen.field(c, field, &text, *r, focus == Some(stop), look(stop));
                    }
                    Part::Note(words) => pen.wrapped(c, words, &fonts.body, *r, ui.text),
                    Part::Guide {
                        number,
                        title,
                        line,
                        button,
                    } => {
                        let inline =
                            placed.inline[place]
                                .zip(button.as_ref())
                                .map(|(at, (_, words))| {
                                    (at, words.as_str(), look(Stop::Inline(place)))
                                });
                        pen.guide(c, *number, title, line, *r, inline);
                    }
                    Part::Qr(rows) => {
                        // Four full modules of white margin, with integer pixel edges at any DPI.
                        let cell = (r[2].min(r[3]) / (rows.len() + 8) as f64).floor().max(1.0);
                        let side = cell * (rows.len() + 8) as f64;
                        let x = (r[0] + (r[2] - side) / 2.0).round();
                        let y = (r[1] + (r[3] - side) / 2.0).round();
                        pen.fill(c, [x, y, side, side], 0.0, color(1.0, 1.0, 1.0, 1.0));
                        for (i, line) in rows.iter().enumerate() {
                            for (j, pixel) in line.bytes().enumerate() {
                                if pixel == b'1' {
                                    pen.fill(
                                        c,
                                        [
                                            x + (j + 4) as f64 * cell,
                                            y + (i + 4) as f64 * cell,
                                            cell,
                                            cell,
                                        ],
                                        0.0,
                                        color(0.0, 0.0, 0.0, 1.0),
                                    );
                                }
                            }
                        }
                    }
                    Part::Number(words) => {
                        pen.centred(c, words, &fonts.number, *r, ui.text, 4.0 * s)
                    }
                    Part::Link(_, words) => pen.link(c, words, *r, look(stop)),
                    Part::Error(words) => pen.wrapped(c, words, &fonts.body, *r, ui.danger),
                    Part::Status(words) => pen.wrapped(c, words, &fonts.body, *r, ui.secondary),
                }
            }
            if let (Some((_, words)), Some(r)) = (&screen.secondary, placed.secondary) {
                pen.button(c, words, r, false, look(Stop::Secondary));
            }
            if let (Some((_, words)), Some(r)) = (&screen.primary, placed.primary) {
                pen.button(c, words, r, true, look(Stop::Primary));
            }
        })?;
        self.screen = Some(screen);
        self.placed = placed;
        Ok(())
    }

    /// The stop at the window's point (`x`, `y`).
    fn at(&self, x: i32, y: i32) -> Option<Stop> {
        let screen = self.screen.as_ref()?;
        self.placed.hit(&screen.stops(), f64::from(x), f64::from(y))
    }

    /// The pointer moved; whether what is lit changed.
    pub fn pointer(&mut self, x: i32, y: i32) -> bool {
        let hover = self.at(x, y);
        std::mem::replace(&mut self.hover, hover) != hover
    }

    pub fn leave(&mut self) -> bool {
        self.hover.take().is_some()
    }

    /// The window lost the keyboard: the ring and a press let go.
    pub fn blur(&mut self) -> bool {
        let pressed = self.pressed.take().is_some();
        std::mem::take(&mut self.ringed) || pressed
    }

    pub fn press(&mut self, x: i32, y: i32) {
        self.pressed = self.at(x, y);
        self.ringed = false;
    }

    /// Let go at (`x`, `y`): what was pressed, if still under the pointer, is used.
    pub fn click(&mut self, x: i32, y: i32) -> Asked {
        let pressed = self.pressed.take();
        let at = self.at(x, y);
        match at.filter(|at| Some(*at) == pressed) {
            Some(stop) => self.activate(stop),
            None => {
                if at.is_none() {
                    self.focus = None;
                }
                Asked::Nothing
            }
        }
    }

    /// `stop` used (clicked, Enter or Space): a field takes the typing, the rest do what they do.
    fn activate(&mut self, stop: Stop) -> Asked {
        let Some(screen) = &self.screen else {
            return Asked::Nothing;
        };
        self.focus = Some(stop);
        if screen.entry(stop).is_some() {
            return Asked::Nothing;
        }
        match screen.act(stop) {
            Some(act) if !screen.busy || act == crate::onboarding::Act::Recover => {
                Asked::Press(Key::Do(act))
            }
            _ => Asked::Nothing,
        }
    }

    /// The field typed in now.
    fn entry(&self) -> Option<Entry> {
        self.screen.as_ref()?.entry(self.focus?)
    }

    /// Whether the pointer is over a field (it shows the text cursor there).
    pub fn over_field(&self) -> bool {
        self.hover
            .zip(self.screen.as_ref())
            .is_some_and(|(stop, screen)| screen.entry(stop).is_some())
    }

    /// Whether letters typed go into a field (WM_CHAR is then taken).
    pub fn typing(&self) -> bool {
        self.entry().is_some()
    }

    /// A letter typed into the field, if it takes it; what was wrong with that field is said no more.
    pub fn typed(&mut self, c: char) {
        if self.screen.as_ref().is_some_and(|screen| screen.busy) {
            return;
        }
        let Some(entry) = self.entry() else {
            return;
        };
        panel::note_hub(|note| {
            entry.type_char(note.texts.entry(entry).or_default(), c);
            if note.flow.error_at == Some(entry) {
                note.flow.error = None;
                note.flow.error_at = None;
            }
        });
    }

    /// The focus on to the next stop (or back to the one before), round from the end, kept in view.
    fn move_focus(&mut self, forward: bool) {
        let Some(screen) = &self.screen else {
            return;
        };
        let stops = screen.stops();
        if stops.is_empty() {
            return;
        }
        let at = self
            .focus
            .and_then(|focus| stops.iter().position(|stop| *stop == focus));
        let next = match (at, forward) {
            (None, true) => 0,
            (None, false) => stops.len() - 1,
            (Some(at), true) => (at + 1) % stops.len(),
            (Some(at), false) => (at + stops.len() - 1) % stops.len(),
        };
        self.focus = Some(stops[next]);
        self.ringed = true;
        self.show_whole(stops[next]);
    }

    /// The page scrolled so `stop` shows whole.
    fn show_whole(&mut self, stop: Stop) {
        let Some(r) = self.placed.rect(stop) else {
            return;
        };
        let margin = welcome::MARGIN * self.scale();
        let height = f64::from(self.size.1);
        if r[1] < margin {
            self.scroll -= margin - r[1];
        } else if r[1] + r[3] > height - margin {
            self.scroll += r[1] + r[3] - (height - margin);
        }
        self.scroll = self.scroll.clamp(0.0, self.placed.most_scroll);
    }

    /// A key pressed (Shift held or not): typing in a field, the focus moved, what has it used, Esc back. `None` for
    /// a key left to Windows.
    pub fn key(&mut self, virtual_key: u16, shift: bool) -> Option<Asked> {
        let screen = self.screen.as_ref()?;
        let back = screen.back;
        let busy = screen.busy;
        if busy && self.entry().is_some() {
            return Some(Asked::Nothing);
        }
        let back_key = || match back {
            Some(act) if !busy => Asked::Press(Key::Do(act)),
            _ => Asked::Nothing,
        };
        if let (Some(entry), Some(stop)) = (self.entry(), self.focus) {
            let enter = screen.enter(stop);
            return Some(match virtual_key {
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
                k if k == VK_RETURN.0 => match enter {
                    Ok(next) => {
                        self.focus = Some(next);
                        self.show_whole(next);
                        Asked::Nothing
                    }
                    Err(Some(act)) if !busy => Asked::Press(Key::Do(act)),
                    Err(_) => Asked::Nothing,
                },
                k if k == VK_TAB.0 || k == VK_UP.0 || k == VK_DOWN.0 => {
                    self.move_focus(k == VK_DOWN.0 || (k == VK_TAB.0 && !shift));
                    Asked::Nothing
                }
                k if k == VK_ESCAPE.0 => back_key(),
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
                _ => return None,
            });
        }
        Some(match virtual_key {
            k if k == VK_TAB.0 => {
                self.move_focus(!shift);
                Asked::Nothing
            }
            k if k == VK_DOWN.0 || k == VK_RIGHT.0 => {
                self.move_focus(true);
                Asked::Nothing
            }
            k if k == VK_UP.0 || k == VK_LEFT.0 => {
                self.move_focus(false);
                Asked::Nothing
            }
            k if k == VK_RETURN.0 || k == VK_SPACE.0 => {
                self.ringed = true;
                match self.focus {
                    Some(stop) => self.activate(stop),
                    None => Asked::Nothing,
                }
            }
            k if k == VK_ESCAPE.0 => back_key(),
            _ => return None,
        })
    }

    /// The wheel turned `delta` (120 a notch); whether the page moved.
    pub fn wheel(&mut self, delta: i32) -> bool {
        let before = self.scroll;
        self.scroll = (self.scroll - f64::from(delta) / 120.0 * WHEEL * self.scale())
            .clamp(0.0, self.placed.most_scroll);
        self.scroll != before
    }
}

/// How a stop is drawn: under the pointer, pressed, with the focus ring.
#[derive(Clone, Copy, Default)]
struct Look {
    hover: bool,
    pressed: bool,
    ring: bool,
}

/// What draws a screen's parts.
struct Pen<'a> {
    g: &'a Graphics,
    ui: Palette,
    s: f64,
    f: &'a Fonts,
    icons: &'a Icons,
    /// Waiting for the hub: what is pressed is greyed.
    busy: bool,
}

impl Pen<'_> {
    fn fill(&self, c: &ID2D1DeviceContext5, r: [f64; 4], radius: f64, ink: D2D1_COLOR_F) {
        let _ = paint::pill(c, r[0], r[1], r[2], r[3], radius, ink);
    }

    fn icon(
        &self,
        c: &ID2D1DeviceContext5,
        name: &'static str,
        x: f64,
        y: f64,
        size: f64,
        ink: D2D1_COLOR_F,
    ) {
        self.icons.draw_colored(
            c,
            name,
            x,
            y,
            size,
            f64::from(ink.a),
            [f64::from(ink.r), f64::from(ink.g), f64::from(ink.b)],
        );
    }

    /// The palette for what can be pressed: greyed while the hub is asked.
    fn live(&self) -> Palette {
        if self.busy { self.ui.greyed() } else { self.ui }
    }

    /// Words from `r`'s left, in the middle of its height, cut short at its width.
    fn words_in(
        &self,
        c: &ID2D1DeviceContext5,
        words: &str,
        font: &Format,
        r: [f64; 4],
        ink: D2D1_COLOR_F,
    ) {
        if r[2] <= 0.0 {
            return;
        }
        if let Ok(t) = Text::fitted(self.g, words, font, 0.0, r[2]) {
            let _ = t.draw(c, r[0], r[1] + (r[3] - t.height) / 2.0, ink);
        }
    }

    /// Words in the middle of `r`, `spacing` between letters.
    fn centred(
        &self,
        c: &ID2D1DeviceContext5,
        words: &str,
        font: &Format,
        r: [f64; 4],
        ink: D2D1_COLOR_F,
        spacing: f64,
    ) {
        if let Ok(t) = Text::fitted(self.g, words, font, spacing, r[2].max(1.0)) {
            let w = t.width.min(r[2]);
            let _ = t.draw(
                c,
                r[0] + (r[2] - w) / 2.0,
                r[1] + (r[3] - t.height) / 2.0,
                ink,
            );
        }
    }

    /// Words wrapped at `r`'s width, from its top.
    fn wrapped(
        &self,
        c: &ID2D1DeviceContext5,
        words: &str,
        font: &Format,
        r: [f64; 4],
        ink: D2D1_COLOR_F,
    ) {
        if let Ok(t) = Text::wrapped(self.g, words, font, 0.0, r[2].max(1.0)) {
            let _ = t.draw(c, r[0], r[1], ink);
        }
    }

    /// How what `look` says is drawn: at rest while the hub is asked.
    fn state(&self, look: Look) -> State {
        State {
            hover: look.hover && !self.busy,
            pressed: look.pressed && !self.busy,
            ..State::default()
        }
    }

    /// The lit fill of something pressed without a box of its own (Back, a link); the ink on it.
    fn lit(&self, c: &ID2D1DeviceContext5, r: [f64; 4], radius: f64, look: Look) -> D2D1_COLOR_F {
        nav::lit(c, r, radius, self.state(look), &self.live(), self.s)
    }

    fn ring_if(&self, c: &ID2D1DeviceContext5, r: [f64; 4], radius: f64, look: Look) {
        if look.ring {
            ring(c, r, radius, &self.ui, self.s);
        }
    }

    /// Back, at the header's left.
    fn back(&self, c: &ID2D1DeviceContext5, r: [f64; 4], look: Look) {
        let s = self.s;
        let ink = self.lit(c, r, RADIUS * s, look);
        let size = nav::ICON * s;
        self.icon(
            c,
            "isle-chevron-left-symbolic",
            r[0] + (r[2] - size) / 2.0,
            r[1] + (r[3] - size) / 2.0,
            size,
            ink,
        );
        self.ring_if(c, r, RADIUS * s, look);
    }

    /// Ondaero's icon (its program's own, resource 1), in the middle of `r`.
    fn logo(
        &self,
        c: &ID2D1DeviceContext5,
        r: [f64; 4],
        kept: &RefCell<Option<(u32, ID2D1Bitmap1)>>,
    ) {
        let side = r[3].min(r[2]);
        let pixels = side.round().clamp(16.0, 256.0) as u32;
        let mut kept = kept.borrow_mut();
        if kept.as_ref().is_none_or(|(made, _)| *made != pixels)
            && let Some(bitmap) = logo_bitmap(c, pixels)
        {
            *kept = Some((pixels, bitmap));
        }
        let at = [r[0] + (r[2] - side) / 2.0, r[1], side, side];
        match kept.as_ref() {
            Some((_, bitmap)) => {
                let _ = paint::draw_cover_in(c, bitmap, at, 0.0, 1.0);
            }
            // No icon to be had: the accent's circle, a home in it.
            None => {
                let _ = paint::circle(
                    c,
                    at[0] + side / 2.0,
                    at[1] + side / 2.0,
                    side / 2.0,
                    self.ui.accent,
                );
                let size = side * 0.5;
                self.icon(
                    c,
                    "isle-home",
                    at[0] + side / 4.0,
                    at[1] + side / 4.0,
                    size,
                    self.ui.on_accent,
                );
            }
        }
    }

    /// A tick in the accent's circle, in the middle of `r`.
    fn tick(&self, c: &ID2D1DeviceContext5, r: [f64; 4]) {
        let side = r[3];
        let (cx, cy) = (r[0] + r[2] / 2.0, r[1] + side / 2.0);
        let _ = paint::circle(c, cx, cy, side / 2.0, self.ui.accent);
        let size = side * 0.5;
        self.icon(
            c,
            "isle-check-symbolic",
            cx - size / 2.0,
            cy - size / 2.0,
            size,
            self.ui.on_accent,
        );
    }

    /// A large choice: its icon in a circle, its title (and a badge beside it), its line, a chevron; the whole card
    /// lit under the pointer.
    fn card(&self, c: &ID2D1DeviceContext5, card: &welcome::Card, r: [f64; 4], look: Look) {
        let s = self.s;
        let ui = self.live();
        let radius = CARD_RADIUS * s;
        let state = self.state(look);
        let lit = state.hover || state.pressed;
        let fill = match (state.pressed && !high_contrast(), lit) {
            (true, _) => ui.nav_on,
            (_, true) => ui.card_hover,
            _ => ui.card,
        };
        self.fill(c, r, radius, fill);
        let edge = if lit { ui.accent } else { ui.stroke };
        let _ = paint::outline_pill(c, r, radius, edge, s);
        let mid = r[1] + r[3] / 2.0;
        let (cx, round) = (r[0] + 36.0 * s, 20.0 * s);
        let _ = paint::circle(
            c,
            cx,
            mid,
            round,
            D2D1_COLOR_F {
                a: 0.14,
                ..ui.accent
            },
        );
        let glyph = 20.0 * s;
        self.icon(
            c,
            card.icon,
            cx - glyph / 2.0,
            mid - glyph / 2.0,
            glyph,
            ui.accent,
        );
        let x = r[0] + 72.0 * s;
        let right = r[0] + r[2] - 44.0 * s;
        let most = (right - x).max(1.0);
        // The badge, a pill at the right of the title: the title is cut short before it rather than it left out.
        let (pad, badge_gap) = (8.0 * s, 10.0 * s);
        let badge = card
            .badge
            .as_ref()
            .and_then(|badge| Text::new(self.g, badge, &self.f.small, 0.0).ok());
        let title_most = badge.as_ref().map_or(most, |words| {
            (most - words.width - 2.0 * pad - badge_gap).max(most / 2.0)
        });
        if let (Ok(title), Ok(line)) = (
            Text::fitted(self.g, &card.title, &self.f.card, 0.0, title_most),
            Text::fitted(self.g, &card.line, &self.f.small, 0.0, most),
        ) {
            let gap = 2.0 * s;
            let top = mid - (title.height + gap + line.height) / 2.0;
            let _ = title.draw(c, x, top, ui.text);
            let _ = line.draw(c, x, top + title.height + gap, ui.secondary);
            if let Some(words) = badge {
                let bx = x + title.width.min(title_most) + badge_gap;
                let w = words.width + 2.0 * pad;
                if bx + w <= right {
                    let h = words.height + 4.0 * s;
                    let by = top + (title.height - h) / 2.0;
                    self.fill(
                        c,
                        [bx, by, w, h],
                        h / 2.0,
                        D2D1_COLOR_F {
                            a: 0.16,
                            ..ui.accent
                        },
                    );
                    let _ = words.draw(c, bx + pad, by + 2.0 * s, ui.accent);
                }
            }
        }
        let chevron = 16.0 * s;
        self.icon(
            c,
            "isle-chevron-right-symbolic",
            r[0] + r[2] - 28.0 * s,
            mid - chevron / 2.0,
            chevron,
            ui.secondary,
        );
        self.ring_if(c, r, radius, look);
    }

    /// A field: its label, its box with what is typed (or what goes there, greyed) and the caret while it has the
    /// focus, its hint, and what is wrong with it. Its outline says it has the keyboard, a ring round it would say it twice.
    fn field(
        &self,
        c: &ID2D1DeviceContext5,
        field: &welcome::Field,
        text: &str,
        r: [f64; 4],
        focused: bool,
        look: Look,
    ) {
        let s = self.s;
        let ui = self.ui;
        let label = [r[0], r[1], r[2], welcome::LABEL * s];
        self.words_in(c, &field.label, &self.f.label, label, ui.text);
        let top = r[1] + (welcome::LABEL + 6.0) * s;
        let b = [r[0], top, r[2], welcome::BOX * s];
        let state = (focused, field.error.is_some(), self.state(look).hover);
        nav::field_box(c, b, state, &ui, s);
        let pad = 12.0 * s;
        let inner = [b[0] + pad, b[1], b[2] - 2.0 * pad, b[3]];
        unsafe {
            c.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: inner[0] as f32,
                    top: inner[1] as f32,
                    right: (inner[0] + inner[2] + 2.0 * s) as f32,
                    bottom: (inner[1] + inner[3]) as f32,
                },
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }
        if text.is_empty() {
            if !field.empty.is_empty()
                && let Ok(t) = Text::new(self.g, &field.empty, &self.f.body, 0.0)
            {
                let _ = t.draw(
                    c,
                    inner[0],
                    inner[1] + (inner[3] - t.height) / 2.0,
                    ui.secondary,
                );
            }
            if focused {
                self.caret(c, inner[0], b);
            }
        } else if let Ok(t) = Text::new(self.g, &plain(text), &self.f.body, 0.0) {
            // Longer than the box: its end shows, where the typing is.
            let x = if t.width > inner[2] {
                inner[0] + inner[2] - t.width
            } else {
                inner[0]
            };
            let _ = t.draw(c, x, inner[1] + (inner[3] - t.height) / 2.0, ui.text);
            if focused {
                self.caret(c, x + t.width, b);
            }
        }
        unsafe { c.PopAxisAlignedClip() };
        let mut y = b[1] + b[3] + 4.0 * s;
        if !field.hint.is_empty() {
            let h = welcome::LINE * s;
            self.words_in(
                c,
                &field.hint,
                &self.f.small,
                [r[0], y, r[2], h],
                ui.secondary,
            );
            y += h + 4.0 * s;
        }
        if let Some(error) = &field.error {
            self.words_in(
                c,
                error,
                &self.f.small,
                [r[0], y, r[2], welcome::LINE * s],
                ui.danger,
            );
        }
    }

    /// The caret at `x` in the box `b`.
    fn caret(&self, c: &ID2D1DeviceContext5, x: f64, b: [f64; 4]) {
        let s = self.s;
        let h = 18.0 * s;
        self.fill(c, [x + s, b[1] + (b[3] - h) / 2.0, s, h], 0.0, self.ui.text);
    }

    /// A step of setting up a hub: its number in the accent's circle, its title and line, and its button.
    fn guide(
        &self,
        c: &ID2D1DeviceContext5,
        number: u8,
        title: &str,
        line: &str,
        r: [f64; 4],
        button: Option<([f64; 4], &str, Look)>,
    ) {
        let s = self.s;
        let ui = self.ui;
        let radius = CARD_RADIUS * s;
        self.fill(c, r, radius, ui.card);
        let _ = paint::outline_pill(c, r, radius, ui.stroke, s);
        let mid = r[1] + r[3] / 2.0;
        let cx = r[0] + 30.0 * s;
        let _ = paint::circle(c, cx, mid, 14.0 * s, ui.accent);
        self.centred(
            c,
            &number.to_string(),
            &self.f.label,
            [cx - 14.0 * s, mid - 14.0 * s, 28.0 * s, 28.0 * s],
            ui.on_accent,
            0.0,
        );
        let x = r[0] + 60.0 * s;
        let right = button.map_or(r[0] + r[2] - 16.0 * s, |(at, _, _)| at[0] - 12.0 * s);
        let most = (right - x).max(1.0);
        if let (Ok(title), Ok(line)) = (
            Text::fitted(self.g, title, &self.f.card, 0.0, most),
            Text::fitted(self.g, line, &self.f.small, 0.0, most),
        ) {
            let gap = 2.0 * s;
            let top = mid - (title.height + gap + line.height) / 2.0;
            let _ = title.draw(c, x, top, ui.text);
            let _ = line.draw(c, x, top + title.height + gap, ui.secondary);
        }
        if let Some((at, words, look)) = button {
            self.button(c, words, at, false, look);
        }
    }

    /// A small button of words alone, in the accent.
    fn link(&self, c: &ID2D1DeviceContext5, words: &str, r: [f64; 4], look: Look) {
        let s = self.s;
        let ink = self.lit(c, r, RADIUS * s, look);
        let ink = if high_contrast() && look.pressed {
            ink
        } else {
            self.live().accent
        };
        self.words_in(
            c,
            words,
            &self.f.label,
            [r[0] + 8.0 * s, r[1], r[2] - 8.0 * s, r[3]],
            ink,
        );
        self.ring_if(c, r, RADIUS * s, look);
    }

    /// A button at the foot (or in a part): the primary in the accent, the other as Windows' standard one.
    fn button(&self, c: &ID2D1DeviceContext5, words: &str, r: [f64; 4], primary: bool, look: Look) {
        let kind = if primary { Push::Primary } else { Push::Plain };
        let ink = nav::push_box(c, r, kind, self.state(look), &self.live(), self.s);
        self.centred(c, words, &self.f.body, r, ink, 0.0);
        self.ring_if(c, r, RADIUS * self.s, look);
    }
}

/// What a field shows of what is typed in it (no line breaks).
fn plain(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

/// Ondaero's icon (resource 1, as build.rs puts it in the program), `side` pixels square, as a bitmap on `context`'s
/// device: the picture made for that size, or the next larger one made smaller.
fn logo_bitmap(context: &ID2D1DeviceContext5, side: u32) -> Option<ID2D1Bitmap1> {
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
        WICBitmapDitherTypeNone, WICBitmapPaletteTypeMedianCut,
    };
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Controls::LoadIconWithScaleDown;
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;
    // MAKEINTRESOURCE(1): a number where a name goes, never read as a pointer.
    let name = PCWSTR(std::ptr::without_provenance(1));
    unsafe {
        let instance = GetModuleHandleW(None).ok().map(Into::into);
        let icon = LoadIconWithScaleDown(instance, name, side as i32, side as i32).ok()?;
        let made = (|| -> Result<ID2D1Bitmap1> {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let bitmap = factory.CreateBitmapFromHICON(icon)?;
            let converter = factory.CreateFormatConverter()?;
            converter.Initialize(
                &bitmap,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )?;
            context.CreateBitmapFromWicBitmap(&converter, None)
        })();
        let _ = DestroyIcon(icon);
        made.ok()
    }
}

impl super::App {
    /// A message to Ondaero's window while it shows Welcome; what is left to do once the app is free (what was
    /// pressed, as Settings' buttons are: `settings_later`).
    pub(super) fn welcome_message(
        &mut self,
        message: u32,
        wparam: windows::Win32::Foundation::WPARAM,
        lparam: windows::Win32::Foundation::LPARAM,
    ) -> (Option<windows::Win32::Foundation::LRESULT>, Option<Asked>) {
        use windows::Win32::Foundation::LRESULT;
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_SHIFT,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            IDC_IBEAM, LoadCursorW, SWP_NOACTIVATE, SWP_NOZORDER, SetCursor, SetWindowPos, WM_CHAR,
            WM_DPICHANGED, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
            WM_MOUSEWHEEL, WM_SETCURSOR,
        };
        const WM_MOUSELEAVE: u32 = 0x02A3;
        let Some(window) = &mut self.welcome_window else {
            return (None, None);
        };
        let done = Some(LRESULT(0));
        let (x, y) = super::point(lparam);
        match message {
            WM_MOUSEMOVE => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: window.hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut track);
                }
                if window.pointer(x, y) {
                    self.draw_welcome();
                }
                (done, None)
            }
            WM_MOUSELEAVE => {
                if window.leave() {
                    self.draw_welcome();
                }
                (done, None)
            }
            WM_LBUTTONDOWN => {
                unsafe {
                    SetCapture(window.hwnd);
                }
                window.press(x, y);
                self.draw_welcome();
                (done, None)
            }
            WM_LBUTTONUP => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                let asked = window.click(x, y);
                self.draw_welcome();
                (done, Some(asked))
            }
            WM_CHAR if window.typing() => {
                if let Some(c) = char::from_u32(wparam.0 as u32) {
                    window.typed(c);
                }
                self.draw_welcome();
                (done, None)
            }
            WM_KEYDOWN => {
                let shift = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0;
                match window.key(wparam.0 as u16, shift) {
                    Some(asked) => {
                        self.draw_welcome();
                        (done, Some(asked))
                    }
                    None => (None, None),
                }
            }
            WM_KILLFOCUS => {
                if window.blur() {
                    self.draw_welcome();
                }
                (None, None)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                if window.wheel(delta) {
                    self.draw_welcome();
                }
                (done, None)
            }
            // Over a field: the text cursor.
            WM_SETCURSOR if lparam.0 & 0xFFFF == 1 && window.over_field() => {
                unsafe {
                    let _ = SetCursor(LoadCursorW(None, IDC_IBEAM).ok());
                }
                (Some(LRESULT(1)), None)
            }
            WM_DPICHANGED => {
                // Windows' suggested place and size at the new scale (its WM_SIZE comes while Ondaero is busy here).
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
                self.draw_welcome();
                (done, None)
            }
            _ => (None, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::graphics::pictures;
    use super::*;

    // The steps of Welcome, light and dark, at 100 and 150 %: pictures to be looked at, no window shown.
    #[test]
    #[ignore = "draws pictures: ONDAERO_PICTURES"]
    fn the_steps_are_pictured() {
        let dir = std::path::PathBuf::from(std::env::var_os("ONDAERO_PICTURES").unwrap());
        let (g, hwnd, root, _queue) = super::super::settings_window::tests::hidden();
        let mut window = WelcomeWindow::new(hwnd, &g, &root).unwrap();
        for (dark, scale) in [(true, 1.0), (false, 1.0), (true, 1.5), (false, 1.5)] {
            nav::set_dark(Some(dark));
            pictures::display(Some(scale), false);
            for (i, step) in [
                Step::Welcome,
                Step::SelfHost,
                Step::NewHub,
                Step::Setup,
                Step::Code,
                Step::Email,
            ]
            .into_iter()
            .enumerate()
            {
                panel::note_hub(|note| {
                    *note = panel::HubNote::default();
                    note.flow.open();
                    if step != Step::Welcome {
                        note.flow.go(step);
                    }
                    if step == Step::Setup {
                        note.texts.insert(Entry::OwnerName, "Ольга".into());
                        note.flow.error = Some("Enter the setup code the hub shows".into());
                        note.flow.error_at = Some(Entry::SetupCode);
                    }
                });
                let size = ((1000.0 * scale) as u32, (760.0 * scale) as u32);
                window.size = size;
                // Drawn once for its parts' places, then with one of them under the pointer.
                window.draw(&g).unwrap();
                window.hover = Some(Stop::Part(3));
                let shade = if dark { "dark" } else { "light" };
                let name = format!("welcome-{i}-{shade}-{}.bmp", (scale * 100.0) as u32);
                pictures::next(dir.join(name), size);
                window.draw(&g).unwrap();
            }
        }
        pictures::display(None, false);
        nav::set_dark(None);
        panel::note_hub(|note| *note = panel::HubNote::default());
    }
}
