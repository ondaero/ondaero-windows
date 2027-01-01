// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The mixer: the output's volume, then each app's own, as Windows' Volume mixer has them.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, ID2D1Bitmap1,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Interface;

use super::apps::{PAGE_TOP, faded, scroll_by};
use super::{Action, Cx, Rect};
use crate::win::audio::{AppVolume, Volume};
use crate::win::paint;
use crate::win::text::Style;

/// Whose volume: the output's, or an app's (its program's key).
#[derive(Debug, Clone, PartialEq)]
pub enum Who {
    Output,
    App(String),
}

/// What a click on the page asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// A slider, at this share of the way (NaN until worked out from where it was clicked).
    Level(Who, f64),
    /// A speaker: muted, or heard again.
    Mute(Who),
}

/// A row: its height and the room between two, its icon, the room between its parts, its name's share of it, its level's
/// room and its speaker's button; the output's row stands apart from the apps' by a hairline.
const ROW: f64 = 32.0;
const GAP: f64 = 4.0;
const APART: f64 = 6.0;
const ICON: f64 = 20.0;
const GLYPH: f64 = 16.0;
const SPACING: f64 = 12.0;
const NAME_SHARE: f64 = 0.3;
const PERCENT: f64 = 36.0;
const SPEAKER: f64 = 28.0;
/// How far the outline of the one the keys change reaches past its row.
const AROUND: f64 = 6.0;

#[derive(Default)]
pub struct MixerPage {
    /// The default output: its name and volume.
    pub output: String,
    pub master: Option<Volume>,
    /// Each app playing on it.
    pub apps: Vec<AppVolume>,
    /// Each slider as last drawn: whose, its ends, where it takes the pointer.
    ends: RefCell<Vec<(Who, f64, f64, Rect)>>,
    /// The one the keys change, once they are used.
    chosen: RefCell<Option<Who>>,
    scrolled: Cell<f64>,
    most: Cell<f64>,
    view: Cell<f64>,
    /// The apps' icons on the island's device, by program.
    bitmaps: RefCell<HashMap<String, (usize, ID2D1Bitmap1)>>,
}

impl MixerPage {
    pub fn available(&self) -> bool {
        true
    }

    pub fn news(&self) -> bool {
        false
    }

    pub fn ticks(&self) -> bool {
        false
    }

    pub fn scroll(&mut self, delta: i32) -> bool {
        scroll_by(&self.scrolled, self.most.get(), self.view.get(), delta)
    }

    /// The share of the way along `who`'s slider at the window's `x`, as last drawn.
    pub fn level_at(&self, who: &Who, x: f64) -> f64 {
        self.ends
            .borrow()
            .iter()
            .find(|(w, ..)| w == who)
            .map_or(f64::NAN, |(_, x0, x1, _)| {
                ((x - x0) / (x1 - x0).max(1.0)).clamp(0.0, 1.0)
            })
    }

    /// Whose slider (`x`, `y`) is on.
    pub fn over(&self, x: f64, y: f64) -> Option<Who> {
        self.ends
            .borrow()
            .iter()
            .find(|(.., reach)| reach.contains(x, y))
            .map(|(who, ..)| who.clone())
    }

    /// `who`'s volume now (0 when muted).
    pub fn level_of(&self, who: &Who) -> f64 {
        let volume = match who {
            Who::Output => self.master,
            Who::App(key) => self.apps.iter().find(|a| &a.key == key).map(|a| Volume {
                level: a.level,
                muted: a.muted,
            }),
        };
        volume.map_or(0.0, |v| if v.muted { 0.0 } else { v.level })
    }

    /// The next one down (or up) is chosen, its row brought on show. From the last it goes no further.
    pub fn choose_next(&self, down: bool) {
        let all: Vec<Who> = std::iter::once(Who::Output)
            .chain(self.apps.iter().map(|app| Who::App(app.key.clone())))
            .collect();
        let chosen = self.chosen.borrow().clone();
        let at = all.iter().position(|who| Some(who) == chosen.as_ref());
        let next = match at {
            None => 0,
            Some(at) if down => (at + 1).min(all.len() - 1),
            Some(at) => at.saturating_sub(1),
        };
        // The apps' rows are as high as each other: as many points as the last drawing had for them.
        if let Some(row) = next.checked_sub(1) {
            let count = self.apps.len() as f64;
            let step = (self.most.get() + self.view.get()) / count.max(1.0);
            let (top, bottom) = (row as f64 * step, (row + 1) as f64 * step);
            let scrolled = self.scrolled.get();
            if self.most.get() > 0.0 {
                let least = bottom - self.view.get();
                self.scrolled
                    .set(scrolled.min(top).max(least).clamp(0.0, self.most.get()));
            }
        }
        *self.chosen.borrow_mut() = Some(all[next].clone());
    }

    /// Whose volume the keys change: the one chosen while it is still there, else the output's.
    pub fn chosen_or_first(&self) -> Who {
        let there = |who: &Who| match who {
            Who::Output => true,
            Who::App(key) => self.apps.iter().any(|app| &app.key == key),
        };
        let mut chosen = self.chosen.borrow_mut();
        let who = chosen.clone().filter(there).unwrap_or(Who::Output);
        *chosen = Some(who.clone());
        who
    }

    pub fn unchoose(&self) {
        *self.chosen.borrow_mut() = None;
    }

    /// Whether `who` is muted now.
    pub fn muted(&self, who: &Who) -> bool {
        match who {
            Who::Output => self.master.is_some_and(|v| v.muted),
            Who::App(key) => self.apps.iter().any(|a| &a.key == key && a.muted),
        }
    }

    pub fn draw(&self, cx: &Cx, area: Rect) {
        self.ends.borrow_mut().clear();
        let top = area.y + cx.px(PAGE_TOP);
        let row = cx.px(ROW);
        let gap = cx.px(GAP);
        // The output, apart, at the top.
        let output = Rect::new(area.x, top, area.w, row);
        let name = if self.output.is_empty() {
            "Sound"
        } else {
            &self.output
        };
        self.draw_row(
            cx,
            output,
            Who::Output,
            name,
            None,
            self.master.unwrap_or_default(),
            true,
        );
        let line = (output.bottom() + cx.px(APART)).round();
        cx.pill(
            Rect::new(area.x, line, area.w, cx.px(1.0).round().max(1.0)),
            0.0,
            cx.hairline(),
        );
        let top = line + cx.px(1.0 + APART);
        let view = Rect::new(area.x, top, area.w, (area.bottom() - top).max(0.0));
        if self.apps.is_empty() {
            if let Some(none) = cx.line("No apps playing sound", Style::Hint) {
                let x = view.x + (view.w - none.width) / 2.0;
                cx.at(&none, x, view, cx.muted());
            }
            return;
        }
        let count = self.apps.len();
        let content = count as f64 * row + (count - 1) as f64 * gap;
        let most = (content - view.h).max(0.0);
        self.most.set(most);
        self.view.set(view.h);
        let scrolled = self.scrolled.get().clamp(0.0, most);
        self.scrolled.set(scrolled);
        // As wide as the chosen row's outline.
        let side = cx.px(AROUND + 1.0);
        let shown = Rect::new(view.x - side, view.y, view.w + 2.0 * side, view.h);
        faded(cx, shown, scrolled > 0.0, scrolled < most, || {
            for (index, app) in self.apps.iter().enumerate() {
                let y = view.y + index as f64 * (row + gap) - scrolled;
                if y + row < view.y || y > view.bottom() {
                    continue;
                }
                let rect = Rect::new(view.x, y, view.w, row);
                let icon = app
                    .icon
                    .as_ref()
                    .and_then(|icon| self.bitmap(cx, &app.key, icon));
                let volume = Volume {
                    level: app.level,
                    muted: app.muted,
                };
                // Only the part on show takes the pointer.
                let shown = rect.y >= view.y - 0.5 && rect.bottom() <= view.bottom() + 0.5;
                self.draw_row(
                    cx,
                    rect,
                    Who::App(app.key.clone()),
                    &app.name,
                    Some(icon),
                    volume,
                    shown,
                );
            }
        });
    }

    /// One row: its icon, its name, its slider, its level, its speaker.
    #[allow(clippy::too_many_arguments)]
    fn draw_row(
        &self,
        cx: &Cx,
        rect: Rect,
        who: Who,
        name: &str,
        icon: Option<Option<ID2D1Bitmap1>>,
        volume: Volume,
        live: bool,
    ) {
        let middle = rect.y + rect.h / 2.0;
        if self.chosen.borrow().as_ref() == Some(&who) {
            let (side, inset) = (cx.px(AROUND), cx.px(1.0));
            let (w, h) = (rect.w + 2.0 * side, rect.h - 2.0 * inset);
            let edge = [rect.x - side, rect.y + inset, w, h];
            let _ = paint::outline_pill(cx.context, edge, h / 2.0, cx.text(), cx.px(1.5));
        }
        let ink = if volume.muted { cx.muted() } else { cx.text() };
        // The icon: the app's own, or a speaker for the output and an app without one.
        let size = cx.px(ICON);
        let is_app = icon.is_some();
        match icon.flatten() {
            Some(bitmap) => {
                let _ = paint::draw_cover(
                    cx.context,
                    &bitmap,
                    rect.x,
                    middle - size / 2.0,
                    size,
                    cx.px(5.0),
                    cx.alpha * if volume.muted { 0.5 } else { 1.0 },
                );
            }
            None => {
                let glyph = cx.px(GLYPH);
                cx.icon_in(
                    if !is_app {
                        "isle-speaker-device-symbolic"
                    } else {
                        "isle-apps"
                    },
                    rect.x + (size - glyph) / 2.0,
                    middle - glyph / 2.0,
                    glyph,
                    cx.muted(),
                );
            }
        }
        let name_x = rect.x + size + cx.px(SPACING);
        let name_w = rect.w * NAME_SHARE;
        if let Some(text) = cx.fitted(name, Style::RowTitle, name_w) {
            cx.at(&text, name_x, rect, ink);
        }
        // The speaker at the right, its icon on the page's edge; the level before it.
        let glyph = cx.px(GLYPH);
        let speaker_size = cx.px(SPEAKER);
        let speaker = Rect::around(
            rect.right() - glyph / 2.0,
            middle,
            speaker_size,
            speaker_size,
        );
        let lit = cx.hover(speaker, super::HOVER);
        if lit > 0.0 {
            cx.pill(speaker, speaker_size / 2.0, cx.wash(lit));
        }
        cx.icon_in(
            super::music::speaker_icon(volume),
            rect.right() - glyph,
            middle - glyph / 2.0,
            glyph,
            if cx.hovered(speaker) {
                cx.text()
            } else {
                cx.muted()
            },
        );
        let share = if volume.muted {
            0.0
        } else {
            volume.level.clamp(0.0, 1.0)
        };
        let words = format!("{}%", (share * 100.0).round());
        let percent_right = speaker.x - cx.px(SPACING / 2.0);
        if let Some(text) = cx.line(&words, Style::Time) {
            cx.at(&text, percent_right - text.width, rect, cx.muted());
        }
        let x0 = name_x + name_w + cx.px(SPACING);
        let x1 = percent_right - cx.px(PERCENT + SPACING);
        if x1 > x0 {
            let reach = cx.slider((x0, x1), middle, share, ink);
            if live {
                cx.target(reach, Action::Mixer(Ask::Level(who.clone(), f64::NAN)));
                self.ends.borrow_mut().push((who.clone(), x0, x1, reach));
            }
        }
        if live {
            cx.target(speaker, Action::Mixer(Ask::Mute(who)));
        }
    }

    /// `icon` on the island's device, made once per program (again on another device).
    fn bitmap(&self, cx: &Cx, key: &str, icon: &crate::win::call::Icon) -> Option<ID2D1Bitmap1> {
        let device = unsafe { cx.context.GetDevice() }.ok()?.as_raw() as usize;
        if let Some((on, bitmap)) = self.bitmaps.borrow().get(key)
            && *on == device
        {
            return Some(bitmap.clone());
        }
        let properties = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..Default::default()
        };
        let bitmap = unsafe {
            cx.context.CreateBitmap(
                D2D_SIZE_U {
                    width: icon.width,
                    height: icon.height,
                },
                Some(icon.pixels.as_ptr().cast()),
                icon.width * 4,
                &properties,
            )
        }
        .ok()?;
        self.bitmaps
            .borrow_mut()
            .insert(key.to_owned(), (device, bitmap.clone()));
        Some(bitmap)
    }
}
