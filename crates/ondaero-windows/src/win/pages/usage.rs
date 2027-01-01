// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::cell::Cell;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED;

use super::{Action, Cx, Rect};
use crate::settings::UsageLayout;
use crate::usage::{self, Level, Provider, Usage, Window};
use crate::win::text::Style;

/// With every plan on the page: its name's width in a row, the most limits each shows, and the page height from
/// which three plans still have room to say when each limit resets (NAME_WIDTH, MAX_LIMITS, ROOMY_HEIGHT).
const NAME_WIDTH: f64 = 104.0;
const MAX_LIMITS: usize = 3;
const ROOMY_HEIGHT: f64 = 200.0;
/// The move between plans, and the bars filling, take this long (SLIDE_MS, FILL_MS); a move slides 24 px.
const SLIDE: Duration = Duration::from_millis(220);
const FILL: Duration = Duration::from_millis(500);
const SLIDE_DISTANCE: f64 = 24.0;
/// The dots grow or shrink over this long (`.isle-usage-dot`'s transition-duration).
const DOT_EASE: Duration = Duration::from_millis(200);
/// A pause this long between wheel turns starts a new one (GESTURE_GAP_MS); a wheel's notch is 120.
const GESTURE_GAP: Duration = Duration::from_millis(180);
const NOTCH: i32 = 120;
/// `.isle-usage-content`: 14 px between the head and the limits; `.isle-usage-head`'s 8 between its parts;
/// `.isle-usage-limits` 11 apart (9 in a column), each `.isle-usage-limit` 5 from its bar.
const CONTENT_SPACING: f64 = 14.0;
/// One plan, or the plans in rows, start this far under the header, as the other pages' boxes do (`.isle-page`'s
/// padding): at the top, however little they show, not centred with an empty band above them.
const CONTENT_TOP: f64 = 6.0;
const HEAD_SPACING: f64 = 8.0;
/// A row's texts at its left and right stay this far apart.
const TEXTS_APART: f64 = 12.0;
/// Between one plan's limits side by side, and a share's room before its words on a tall tab.
const FIGURES_SPACING: f64 = 24.0;
const FIGURE_ROOM: f64 = 64.0;
const LIMITS_COMPACT: f64 = 10.0;
const LIMIT_SPACING: f64 = 4.0;
const LINE_SPACING: f64 = 10.0;
/// A logo 18 px by the name, 16 with every plan on the page; a plan without one, a 10 px dot of its colour
/// (`.isle-usage-mark`).
const LOGO: f64 = 16.0;
const LOGO_SMALL: f64 = 16.0;
const MARK: f64 = 10.0;
/// A bar: 6 tall, round.
const BAR: f64 = 6.0;
/// Rows: 18 px apart (22 with room), 16 from the name to the limits, the limits 18 apart (`.isle-usage-rows`,
/// `.isle-usage-row`, `.isle-usage-meters`); columns 28 apart, 14 from the top, 12 from the head to the limits.
const ROWS_SPACING: [f64; 2] = [18.0, 22.0];
const ROW_SPACING: f64 = 16.0;
const METERS_SPACING: f64 = 18.0;
const COLUMNS_SPACING: f64 = 28.0;
const COLUMNS_TOP: f64 = 14.0;
const COLUMN_SPACING: f64 = 12.0;
/// The dots at the right: 14 px from the plan, 6 apart, 6 round, the shown one 16 tall (`.isle-usage-dots`,
/// `.isle-usage-dot`).
const DOTS_PADDING: f64 = 14.0;
const DOT: f64 = 6.0;
const DOT_SHOWN: f64 = 16.0;
const DOT_SPACING: f64 = 6.0;
/// What a click on the page asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// A dot: its plan.
    Show(usize),
}

/// A move between plans: from which, which way, since when.
#[derive(Clone, Copy)]
struct Slide {
    from: usize,
    down: bool,
    at: Instant,
}

pub struct UsagePage {
    /// As read last (the service's order), and as Settings want them shown.
    providers: Vec<Provider>,
    order: Vec<String>,
    layout: UsageLayout,
    warn: f64,
    critical: f64,
    /// A 12-hour clock for "Updated 2:32 PM".
    pub twelve: bool,
    /// The plan shown one at a time, by id, so new numbers keep it.
    shown: Option<String>,
    slide: Option<Slide>,
    /// When the bars began to fill (they grow in each time the page shows).
    fill: Cell<Option<Instant>>,
    /// The wheel's turn so far, and when it last moved.
    wheel: Cell<(i32, Option<Instant>)>,
}

impl Default for UsagePage {
    fn default() -> Self {
        Self {
            providers: Vec::new(),
            order: Vec::new(),
            layout: UsageLayout::Single,
            warn: 80.0,
            critical: 95.0,
            twelve: false,
            shown: None,
            slide: None,
            fill: Cell::new(None),
            wheel: Cell::new((0, None)),
        }
    }
}

impl UsagePage {
    /// Whether its tab shows: a plan found (Claude Code, Codex or agy) with usage turned on.
    pub fn available(&self) -> bool {
        !self.providers.is_empty()
    }

    /// Whether its tab has the dot: never (its warnings are alerts).
    pub fn news(&self) -> bool {
        false
    }

    /// Whether what it shows moves with the minutes while it is open ("resets in 12m").
    pub fn ticks(&self) -> bool {
        self.available()
    }

    /// Whether it is moving: the plans sliding, or the bars filling.
    pub fn moving(&self, now: Instant) -> bool {
        self.slide
            .is_some_and(|s| now.duration_since(s.at) < SLIDE.max(DOT_EASE))
            || self
                .fill
                .get()
                .is_some_and(|at| now.duration_since(at) < FILL)
    }

    /// New numbers. Whether its tab came or went.
    pub fn set(&mut self, usage: Usage) -> bool {
        let before = self.available();
        self.providers = usage.providers;
        before != self.available()
    }

    /// What Settings say: the plans' order and how they show, and the shares at which a bar warns.
    pub fn set_look(&mut self, order: &[String], layout: UsageLayout, warn: u8, critical: u8) {
        self.order = order.to_vec();
        self.layout = layout;
        self.warn = f64::from(warn);
        self.critical = f64::from(critical);
    }

    /// The page came on screen: the bars grow in (`onActivate`).
    pub fn activate(&mut self, now: Instant) {
        self.fill.set(Some(now));
        self.slide = None;
    }

    /// The plans in Settings' order.
    fn ordered(&self) -> Vec<Provider> {
        usage::ordered(&self.providers, &self.order)
    }

    /// Each plan's limit most used, for the Home card (`usage::most_used`).
    pub fn home_rows(&self) -> Vec<(String, String, f64, bool)> {
        usage::most_used(&self.ordered(), self.critical)
    }

    /// Whether every plan is on the page at once: asked for in Settings, and with more than one to show.
    fn together(&self, count: usize) -> bool {
        self.layout != UsageLayout::Single && count > 1
    }

    /// Where the plan shown sits now; the first if it is gone.
    fn index(&self, providers: &[Provider]) -> usize {
        self.shown
            .as_ref()
            .and_then(|id| providers.iter().position(|p| &p.id == id))
            .unwrap_or(0)
    }

    /// Moves to plan `index`, sliding in from the side it comes from (`_show`).
    pub fn show(&mut self, index: usize, now: Instant) {
        let providers = self.ordered();
        let from = self.index(&providers);
        let Some(provider) = providers.get(index) else {
            return;
        };
        if index == from {
            return;
        }
        self.shown = Some(provider.id.clone());
        self.slide = Some(Slide {
            from,
            down: index > from,
            at: now,
        });
        self.fill.set(Some(now));
    }

    /// The wheel over the page: a notch moves one plan up or down (`_onScroll`); whether it was the page's.
    pub fn wheel(&mut self, delta: i32, now: Instant) -> bool {
        let providers = self.ordered();
        if providers.len() < 2 || self.together(providers.len()) {
            return false;
        }
        let (mut turned, at) = self.wheel.get();
        if at.is_none_or(|at| now.duration_since(at) > GESTURE_GAP) {
            turned = 0;
        }
        // Turned down (towards the user) moves on to the next.
        turned -= delta;
        let step = if turned.abs() >= NOTCH {
            let step = turned.signum();
            turned = 0;
            step
        } else {
            0
        };
        self.wheel.set((turned, Some(now)));
        if step != 0 {
            let index = (self.index(&providers) as i32 + step).clamp(0, providers.len() as i32 - 1);
            self.show(index as usize, now);
        }
        true
    }

    pub fn draw(&self, cx: &Cx, area: Rect) {
        let providers = self.ordered();
        if providers.is_empty() {
            return;
        }
        let now_ms = crate::win::island::now_ms();
        let sweep = self.fill.get().map_or(1.0, |at| {
            ease(cx.now.duration_since(at).as_secs_f64() / FILL.as_secs_f64())
        });
        let page = Page {
            cx,
            warn: self.warn,
            critical: self.critical,
            twelve: self.twelve,
            now_ms,
            sweep,
        };
        if self.together(providers.len()) {
            let grouped = usage::grouped(&providers);
            let roomy = grouped.len() <= 2 || area.h / cx.scale >= ROOMY_HEIGHT;
            // A tall tab has the height for one under another, each limit across the page, where they all fit.
            if cx.upright && self.layout == UsageLayout::Rows {
                let heights: Vec<f64> = grouped.iter().map(|p| page.stacked_height(p)).collect();
                if heights.iter().sum::<f64>() <= area.h {
                    let mut y = area.y;
                    for (at, h) in heights.into_iter().enumerate() {
                        page.columns(&grouped[at..=at], Rect::new(area.x, y, area.w, h), true);
                        y += h;
                    }
                    return;
                }
            }
            match self.layout {
                UsageLayout::Columns => page.columns(&grouped, area, roomy),
                _ => page.rows(&grouped, area, roomy),
            }
            return;
        }
        let index = self.index(&providers);
        let count = providers.len();
        let dots = count > 1;
        let card = Rect::new(
            area.x,
            area.y,
            area.w - if dots { cx.px(DOTS_PADDING + DOT) } else { 0.0 },
            area.h,
        );
        // Sliding in: from 24 px off, fading in, over 220 ms.
        let (alpha, dy) = match self.slide {
            Some(slide) if cx.now.duration_since(slide.at) < SLIDE => {
                let t = ease(cx.now.duration_since(slide.at).as_secs_f64() / SLIDE.as_secs_f64());
                let way = if slide.down { 1.0 } else { -1.0 };
                (t, (way * cx.px(SLIDE_DISTANCE) * (1.0 - t)).round())
            }
            _ => (1.0, 0.0),
        };
        let faded = Cx {
            alpha: cx.alpha * alpha,
            ..*cx
        };
        clipped(cx, card, || {
            Page { cx: &faded, ..page }.single(&providers[index], card, dy);
        });
        if dots {
            self.draw_dots(cx, area, card, index, count);
        }
    }

    /// A dot per plan on the right, the shown one tall and white; each moves to its plan (`_updateDots`).
    fn draw_dots(&self, cx: &Cx, area: Rect, card: Rect, index: usize, count: usize) {
        // The shown dot grows as the one left shrinks.
        let t = self.slide.map_or(1.0, |slide| {
            (cx.now.duration_since(slide.at).as_secs_f64() / DOT_EASE.as_secs_f64()).min(1.0)
        });
        let height = |i: usize| {
            let was = self.slide.map_or(index, |s| s.from);
            let grow = |on: bool| if on { DOT_SHOWN } else { DOT };
            cx.px(grow(was == i) + (grow(index == i) - grow(was == i)) * t)
        };
        let total: f64 =
            (0..count).map(height).sum::<f64>() + cx.px(DOT_SPACING) * (count - 1) as f64;
        let x = card.right() + cx.px(DOTS_PADDING);
        let mut y = area.y + (area.h - total) / 2.0;
        for i in 0..count {
            let h = height(i);
            let dot = Rect::new(x, y, cx.px(DOT), h);
            // A little wider and taller to click than to see.
            let target = Rect::new(
                card.right(),
                y - cx.px(DOT_SPACING / 2.0),
                area.right() - card.right(),
                h + cx.px(DOT_SPACING),
            );
            let fill = if i == index {
                cx.text()
            } else {
                // Brighter under the pointer, eased (`.isle-usage-dot`'s 200 ms).
                let lit = cx.hover(target, std::time::Duration::from_millis(200));
                super::mix(cx.hairline(), cx.muted(), lit)
            };
            cx.pill(dot, cx.px(DOT / 2.0), fill);
            if i != index {
                cx.target(target, Action::Usage(Ask::Show(i)));
            }
            y += h + cx.px(DOT_SPACING);
        }
    }
}

/// What every part of the page draws with.
#[derive(Clone, Copy)]
struct Page<'a> {
    cx: &'a Cx<'a>,
    warn: f64,
    critical: f64,
    twelve: bool,
    now_ms: i64,
    /// How far the bars have grown in (0 to 1).
    sweep: f64,
}

/// Where a limit is drawn: one plan at a time, or with every plan on the page, in a row or a column, with or
/// without room to say when it resets.
#[derive(Clone, Copy, PartialEq)]
enum Where {
    Row,
    RowRoomy,
    Column,
    ColumnRoomy,
}

impl Page<'_> {
    /// One plan's card: logo, name, plan and freshness, then up to three limits (`_content`).
    ///
    /// Each limit leads with its share, big: side by side on the wide page, one under another on a tall tab.
    fn single(&self, provider: &Provider, card: Rect, dy: f64) {
        let cx = self.cx;
        let windows: Vec<&Window> = provider.windows.iter().take(3).collect();
        let head_h = self.head_height(provider);
        let mut y = (card.y + cx.px(CONTENT_TOP) + dy).round();
        self.head(provider, Rect::new(card.x, y, card.w, head_h));
        y += head_h + cx.px(CONTENT_SPACING);
        if windows.is_empty() {
            self.empty(provider, Rect::new(card.x, y, card.w, self.empty_height()));
            return;
        }
        let count = windows.len() as f64;
        let gap = cx.px(FIGURES_SPACING);
        let width = if cx.upright {
            card.w
        } else {
            // As wide as a third at most: one or two limits stay columns, not bars across the page.
            ((card.w - gap * (count - 1.0)) / count).min((card.w - gap) / 2.0)
        };
        for (at, window) in windows.into_iter().enumerate() {
            if cx.upright {
                y += self.figure_beside(window, Rect::new(card.x, y, width, 0.0))
                    + cx.px(CONTENT_SPACING);
            } else {
                let x = card.x + at as f64 * (width + gap);
                self.figure(window, Rect::new(x, y, width, card.bottom() - y));
            }
        }
    }

    /// A limit's own ink: the island's white, amber as it runs out, red when nearly used up.
    fn ink(&self, window: &Window) -> (u32, D2D1_COLOR_F) {
        let (shown, level) = usage::level(window.percent, self.warn, self.critical);
        let ink = match level {
            Level::Critical => self.cx.tone(crate::look::RED),
            Level::Warn => self.cx.tone(crate::look::ORANGE),
            Level::Normal => self.cx.text(),
        };
        (shown, ink)
    }

    fn resets(&self, window: &Window, short: bool) -> String {
        if window.resets_at_ms > 0 {
            usage::resets(window.resets_at_ms, short, self.now_ms)
        } else {
            String::new()
        }
    }

    /// A limit as a column: its share, its bar, its name and when it starts again.
    fn figure(&self, window: &Window, area: Rect) {
        let cx = self.cx;
        let (shown, ink) = self.ink(window);
        let mut y = area.y;
        if let Some(figure) = cx.line(&format!("{shown}%"), Style::Figure) {
            let _ = figure.draw(cx.context, area.x, y, ink);
            y += figure.height + cx.px(LIMIT_SPACING);
        }
        let track = Rect::new(area.x, y.round(), area.w, cx.px(BAR));
        cx.bar(track, window.percent / 100.0 * self.sweep, ink);
        y += cx.px(BAR + 2.0 * LIMIT_SPACING);
        if let Some(name) = cx.fitted(&window.label, Style::UsageWindow, area.w) {
            let _ = name.draw(cx.context, area.x, y, cx.text());
            y += name.height;
        }
        if let Some(reset) = cx.fitted(&self.resets(window, false), Style::UsageSmall, area.w) {
            let _ = reset.draw(cx.context, area.x, y, cx.muted());
        }
    }

    /// The same as a row, its share at the left; its height.
    fn figure_beside(&self, window: &Window, area: Rect) -> f64 {
        let cx = self.cx;
        let (shown, ink) = self.ink(window);
        let left = cx.px(FIGURE_ROOM);
        let words = area.w - left;
        let figure = cx.line(&format!("{shown}%"), Style::TrackTitle);
        let name = cx.fitted(&window.label, Style::UsageWindow, words);
        let reset = cx.fitted(&self.resets(window, false), Style::UsageSmall, words);
        let (Some(figure), Some(name), Some(reset)) = (figure, name, reset) else {
            return 0.0;
        };
        let height = name.height + reset.height;
        let row = Rect::new(area.x, area.y, area.w, height);
        cx.at(&figure, area.x, row, ink);
        let _ = name.draw(cx.context, area.x + left, area.y, cx.text());
        let y = area.y + name.height;
        let _ = reset.draw(cx.context, area.x + left, y, cx.muted());
        let track = Rect::new(
            area.x,
            (row.bottom() + cx.px(LIMIT_SPACING)).round(),
            area.w,
            cx.px(BAR),
        );
        cx.bar(track, window.percent / 100.0 * self.sweep, ink);
        track.bottom() - area.y
    }

    fn head_height(&self, provider: &Provider) -> f64 {
        let cx = self.cx;
        let name = cx
            .line(&provider.name, Style::UsageName)
            .map_or(0.0, |t| t.height);
        name.max(cx.px(LOGO))
    }

    /// The plan, its name and pill, and how fresh the numbers are (or what is wrong) at the right.
    fn head(&self, provider: &Provider, row: Rect) {
        let cx = self.cx;
        let middle = row.y + row.h / 2.0;
        let mut x = row.x;
        x += self.mark(&provider.id, LOGO, x, middle) + cx.px(HEAD_SPACING);
        if let Some(name) = cx.line(&provider.name, Style::UsageName) {
            let _ = name.draw(cx.context, x, middle - name.height / 2.0, cx.text());
            x += name.width + cx.px(HEAD_SPACING);
        }
        if !provider.plan.is_empty()
            && let Some(plan) = cx.line(&provider.plan, Style::UsagePlan)
        {
            let _ = plan.draw(cx.context, x, middle - plan.height / 2.0, cx.muted());
            x += plan.width + cx.px(HEAD_SPACING);
        }
        let codex = usage::from_codex(&provider.note);
        let warning = !provider.note.is_empty() && !codex;
        let stamp = if warning {
            provider.note.clone()
        } else if provider.updated_ms > 0 {
            usage::updated(
                &crate::win::usage::when(provider.updated_ms, self.twelve, self.now_ms, false),
                codex,
            )
        } else {
            String::new()
        };
        // At the right, at least TEXTS_APART clear of the name and plan, cut short before it comes nearer.
        let room = row.right() - x - cx.px(TEXTS_APART - HEAD_SPACING);
        if !stamp.is_empty()
            && room > 0.0
            && let Some(stamp) = cx.fitted(&stamp, Style::UsageSmall, room)
        {
            let ink = if warning {
                cx.tone(crate::look::ORANGE)
            } else {
                cx.muted()
            };
            let _ = stamp.draw(
                cx.context,
                row.right() - stamp.width,
                middle - stamp.height / 2.0,
                ink,
            );
        }
    }

    /// The plan's logo `size` px, or a dot of its colour; its width.
    fn mark(&self, id: &str, size: f64, x: f64, middle: f64) -> f64 {
        let cx = self.cx;
        match usage::logo(id) {
            Some(logo) => {
                let s = cx.px(size);
                cx.icon(logo, x, middle - s / 2.0, s, 1.0);
                s
            }
            None => {
                let s = cx.px(MARK);
                cx.pill(
                    Rect::new(x, middle - s / 2.0, s, s),
                    s / 2.0,
                    cx.rgba(usage::accent(id), 1.0),
                );
                s
            }
        }
    }

    fn empty_height(&self) -> f64 {
        self.cx
            .line("No limits reported yet", Style::UsageEmpty)
            .map_or(0.0, |t| t.height)
    }

    /// What a plan says with no limits to show.
    fn empty(&self, provider: &Provider, row: Rect) {
        let cx = self.cx;
        let words = if provider.empty.is_empty() {
            "No limits reported yet"
        } else {
            &provider.empty
        };
        if let Some(text) = cx.fitted(words, Style::UsageEmpty, row.w) {
            let _ = text.draw(
                cx.context,
                row.x,
                row.y + (row.h - text.height) / 2.0,
                cx.muted(),
            );
        }
    }

    fn styles() -> (Style, Style) {
        (Style::UsageWindowSmall, Style::UsagePercentSmall)
    }

    fn line_height(&self) -> f64 {
        let (window, percent) = Self::styles();
        let cx = self.cx;
        let h = |words: &str, style| cx.line(words, style).map_or(0.0, |t| t.height);
        h("5 hours", window)
            .max(h("100%", percent))
            .max(h("resets in 1h", Style::UsageSmall))
    }

    fn limit_height(&self, at: Where) -> f64 {
        let cx = self.cx;
        let below = if at == Where::RowRoomy {
            cx.px(LIMIT_SPACING)
                + cx.line("1h 20m", Style::UsageSmall)
                    .map_or(0.0, |t| t.height)
        } else {
            0.0
        };
        self.line_height() + cx.px(LIMIT_SPACING + BAR) + below
    }

    /// A limit: its name, then when it resets and its share; the bar below (`_limit`). With every plan on the page
    /// it is smaller, and says when it resets only with room: in a row under its bar, in a column beside its share.
    fn limit(&self, window: &Window, at: Where, area: Rect) {
        let cx = self.cx;
        let (shown, ink) = self.ink(window);
        let (title_style, percent_style) = Self::styles();
        let line_h = self.line_height();
        let line = Rect::new(area.x, area.y, area.w, line_h);
        let reset = (window.resets_at_ms > 0 && !matches!(at, Where::Row | Where::Column))
            .then(|| self.resets(window, true));
        let mut right = area.right();
        if let Some(percent) = cx.line(&format!("{shown}%"), percent_style) {
            cx.at(&percent, right - percent.width, line, ink);
            right -= percent.width + cx.px(LINE_SPACING);
        }
        if let Some(reset) = reset.as_ref().filter(|_| at != Where::RowRoomy)
            && let Some(text) = cx.line(reset, Style::UsageSmall)
        {
            cx.at(&text, right - text.width, line, cx.muted());
            right -= text.width + cx.px(LINE_SPACING);
        }
        if right > area.x
            && let Some(title) = cx.fitted(&window.label, title_style, right - area.x)
        {
            cx.at(&title, area.x, line, cx.muted());
        }
        // The bar, grown in with the page.
        let bar = Rect::new(
            area.x,
            area.y + line_h + cx.px(LIMIT_SPACING),
            area.w,
            cx.px(BAR),
        );
        cx.bar(bar, window.percent / 100.0 * self.sweep, ink);
        if at == Where::RowRoomy
            && let Some(reset) = reset
            && let Some(text) = cx.line(&reset, Style::UsageSmall)
        {
            let y = bar.bottom() + cx.px(LIMIT_SPACING);
            let _ = text.draw(cx.context, area.x, y, cx.muted());
        }
    }

    /// A plan's limits beside each other in `area`, sharing its width; what it says with none (`_limitsOf`).
    fn meters(&self, provider: &Provider, at: Where, area: Rect, spacing: f64, stacked: bool) {
        let windows: Vec<&Window> = provider.windows.iter().take(MAX_LIMITS).collect();
        if windows.is_empty() {
            // In a column at the top of its room; in a row, in its middle.
            let h = if stacked {
                self.empty_height()
            } else {
                area.h.max(self.empty_height())
            };
            self.empty(provider, Rect::new(area.x, area.y, area.w, h));
            return;
        }
        let h = self.limit_height(at);
        if stacked {
            let mut y = area.y;
            for window in windows {
                self.limit(window, at, Rect::new(area.x, y, area.w, h));
                y += h + spacing;
            }
            return;
        }
        let n = windows.len() as f64;
        let w = (area.w - spacing * (n - 1.0)) / n;
        for (i, window) in windows.into_iter().enumerate() {
            let x = area.x + i as f64 * (w + spacing);
            self.limit(window, at, Rect::new(x, area.y + (area.h - h) / 2.0, w, h));
        }
    }

    /// The name (and with room the plan) beside the logo, in a row.
    fn who_height(&self, provider: &Provider, roomy: bool) -> f64 {
        let cx = self.cx;
        let name = cx
            .line(&provider.name, Style::UsageNameSmall)
            .map_or(0.0, |t| t.height);
        let plan = (roomy && !provider.plan.is_empty())
            .then(|| cx.line(&provider.plan, Style::UsageSmall))
            .flatten()
            .map_or(0.0, |t| t.height);
        (name + plan).max(cx.px(LOGO_SMALL))
    }

    /// Every plan a line: its logo and name, then its limits side by side, sharing the line's width (`_rows`).
    fn rows(&self, providers: &[Provider], area: Rect, roomy: bool) {
        let cx = self.cx;
        let at = if roomy { Where::RowRoomy } else { Where::Row };
        let heights: Vec<f64> = providers
            .iter()
            .map(|p| {
                let meters = if p.windows.is_empty() {
                    self.empty_height()
                } else {
                    self.limit_height(at)
                };
                self.who_height(p, roomy).max(meters)
            })
            .collect();
        let spacing = cx.px(ROWS_SPACING[usize::from(roomy)]);
        let mut y = (area.y + cx.px(CONTENT_TOP)).round();
        for (provider, h) in providers.iter().zip(heights) {
            let middle = y + h / 2.0;
            let mut x = area.x;
            x += self.mark(&provider.id, LOGO_SMALL, x, middle) + cx.px(HEAD_SPACING);
            let room = area.x + cx.px(NAME_WIDTH) - x;
            let who = self.who_height(provider, roomy);
            let mut ny = middle - who / 2.0;
            if let Some(name) = cx.fitted(&provider.name, Style::UsageNameSmall, room.max(1.0)) {
                let _ = name.draw(cx.context, x, ny, cx.text());
                ny += name.height;
            }
            if roomy
                && !provider.plan.is_empty()
                && let Some(plan) = cx.fitted(&provider.plan, Style::UsageSmall, room.max(1.0))
            {
                let _ = plan.draw(cx.context, x, ny, cx.muted());
            }
            let left = area.x + cx.px(NAME_WIDTH + ROW_SPACING);
            self.meters(
                provider,
                at,
                Rect::new(left, y, area.right() - left, h),
                cx.px(METERS_SPACING),
                false,
            );
            y += h + spacing;
        }
    }

    /// How tall `columns` draws one plan alone, with the room over it.
    fn stacked_height(&self, provider: &Provider) -> f64 {
        let cx = self.cx;
        let limits = provider.windows.len().min(MAX_LIMITS) as f64;
        let meters = if provider.windows.is_empty() {
            self.empty_height()
        } else {
            limits * self.limit_height(Where::ColumnRoomy) + (limits - 1.0) * cx.px(LIMITS_COMPACT)
        };
        let head = cx
            .line(&provider.name, Style::UsageNameSmall)
            .map_or(0.0, |t| t.height)
            .max(cx.px(LOGO_SMALL));
        cx.px(COLUMNS_TOP + COLUMN_SPACING) + head + meters
    }

    /// Every plan a column, as wide as the others: its logo, name and plan, its limits below (`_columns`).
    fn columns(&self, providers: &[Provider], area: Rect, roomy: bool) {
        let cx = self.cx;
        let at = if roomy {
            Where::ColumnRoomy
        } else {
            Where::Column
        };
        let n = providers.len() as f64;
        let spacing = cx.px(COLUMNS_SPACING);
        let w = (area.w - spacing * (n - 1.0)) / n;
        let top = area.y + cx.px(COLUMNS_TOP);
        for (i, provider) in providers.iter().enumerate() {
            let x0 = area.x + i as f64 * (w + spacing);
            let name = cx.line(&provider.name, Style::UsageNameSmall);
            let head_h = name
                .as_ref()
                .map_or(0.0, |t| t.height)
                .max(cx.px(LOGO_SMALL));
            let middle = top + head_h / 2.0;
            let mut x = x0;
            x += self.mark(&provider.id, LOGO_SMALL, x, middle) + cx.px(HEAD_SPACING);
            if let Some(name) =
                cx.fitted(&provider.name, Style::UsageNameSmall, (x0 + w - x).max(1.0))
            {
                let _ = name.draw(cx.context, x, middle - name.height / 2.0, cx.text());
                x += name.width + cx.px(HEAD_SPACING);
            }
            if !provider.plan.is_empty()
                && x0 + w - x > 0.0
                && let Some(plan) = cx.fitted(&provider.plan, Style::UsageSmall, x0 + w - x)
            {
                let _ = plan.draw(cx.context, x, middle - plan.height / 2.0, cx.muted());
            }
            let y = top + head_h + cx.px(COLUMN_SPACING);
            self.meters(
                provider,
                at,
                Rect::new(x0, y, w, (area.bottom() - y).max(0.0)),
                cx.px(LIMITS_COMPACT),
                true,
            );
        }
    }
}

/// Eased out, as Clutter's ease-out-cubic.
fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Draws `draw` cut to `rect` (the card clips what slides past it).
fn clipped(cx: &Cx, rect: Rect, draw: impl FnOnce()) {
    unsafe {
        cx.context.PushAxisAlignedClip(
            &D2D_RECT_F {
                left: rect.x as f32,
                top: rect.y as f32,
                right: rect.right() as f32,
                bottom: rect.bottom() as f32,
            },
            D2D1_ANTIALIAS_MODE_ALIASED,
        );
    }
    draw();
    unsafe { cx.context.PopAxisAlignedClip() };
}
