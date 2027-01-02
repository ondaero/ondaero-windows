// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_GRADIENT_STOP};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_GAMMA_2_2, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_LAYER_OPTIONS1_NONE,
    D2D1_LAYER_PARAMETERS1, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, ID2D1Bitmap1, ID2D1Brush,
    ID2D1DeviceContext5, ID2D1RenderTarget,
};
use windows::core::Interface;
use windows_numerics::{Matrix3x2, Vector2};

use super::{Action, Cx, Rect, mix};
use crate::layout::PAGE_HEIGHT;
use crate::notifications::{self, Item, List, Row};
use crate::win::graphics::Graphics;
use crate::win::paint::{self, Text, color};
use crate::win::text::{Style, Texts};

/// The heading's row: its parts 8 px apart and 6 px over the list (`.isle-notifications-bar`).
const BAR_SPACING: f64 = 8.0;
const BAR_BELOW: f64 = 6.0;
const BELL_ICON: f64 = 13.0;
const BELL_PADDING: f64 = 6.0;
const CLEAR_PADDING: (f64, f64) = (5.0, 12.0);
/// The header gear's icon (GEAR_ICON in widgets.js): with nothing to clear the bell hangs under it (`underGear`).
const GEAR_ICON: f64 = 15.0;
/// Do Not Disturb's line: a 10 px moon at 130 of 255, 10 px before its words (an icon's gap to its text), 8 px over the list
/// (`.isle-notifications-dnd-note`).
const NOTE_ICON: f64 = 10.0;
const NOTE_SPACING: f64 = 10.0;
const NOTE_BELOW: f64 = 8.0;
/// The list: 6 px in from the top and bottom of where it scrolls, which fades 18 px at an end with more past it
/// (`.isle-task-scroll`); its cards 6 px apart, 8 px under the last (`.isle-notification-list`).
const SCROLL_PADDING: f64 = 6.0;
const FADE: f64 = 18.0;
const LIST_SPACING: f64 = 2.0;
const LIST_BELOW: f64 = 8.0;
/// A card: 12 px round (`.isle-notification-row`); its insides 8 px from its top and bottom, on the page's edges (what lights up
/// under the pointer reaches CARD_PAST past them), its parts 12 apart (`.isle-notification`); its texts 2 px apart (`.isle-notification-texts`).
const CARD_RADIUS: f64 = 12.0;
const CARD_PADDING: (f64, f64) = (8.0, 0.0);
const CARD_PAST: f64 = 8.0;
const CARD_SPACING: f64 = 12.0;
const TEXTS_SPACING: f64 = 2.0;
const BODY_LINES: u32 = 3;
/// The app's icon: a colour one 20 px; without one, a line one 16 px.
const BADGE: f64 = 20.0;
const GLYPH: f64 = 16.0;
/// The time, 12 px clear of the texts (a row's left and right texts 12 apart) (`.isle-notification-time`); under the pointer the ×, a 14 px icon 4 px round
/// it (`.isle-notification-dismiss`).
const TIME_PADDING: f64 = 12.0;
const DISMISS_ICON: f64 = 14.0;
const DISMISS_PADDING: f64 = 4.0;
/// A notification's own buttons under its words: 6 px over them and 8 between them, each 3 px above and below its
/// word and 10 at its sides (`.isle-notification-actions`, `.isle-notification-action`).
const ACTIONS_TOP: f64 = 6.0;
const ACTIONS_SPACING: f64 = 8.0;
const ACTION_PADDING: (f64, f64) = (4.0, 12.0);
/// The room between an empty page's words and its button.
const PILL_ABOVE: f64 = 10.0;

/// The offer to read Windows' own list, where Windows shares no notifications with this Isle: what is asked, what
/// saying yes does (in full: nothing else happens), and its button.
pub const OFFER: (&str, &str, &str) = (
    "Show your notifications here?",
    "Ondaero would read Windows\u{2019} own notification list on this PC. Nothing leaves it.",
    "Turn on",
);

/// What a click on the page asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// A card: what the notification opens (else its app), and the notification put away (as GNOME's click opens
    /// it).
    Open(u32),
    /// One of a notification's own buttons, by its place.
    Button(u32, usize),
    /// Read the notifications from Windows' own list from now on (the offer's button).
    TurnOn,
    /// A card's ×.
    Dismiss(u32),
    /// The others of its app, shown under it or put back.
    More(u32),
    /// Clear: every notification, as GNOME's Clear does (Windows' Clear all, too).
    Clear,
    /// The bell: Isle's own Do Not Disturb on or off (no app may switch Windows' own).
    DoNotDisturb,
    /// The note while Windows' own Do Not Disturb is on: its settings, where it is switched off.
    WindowsDoNotDisturb,
    /// Windows' privacy settings, where reading notifications is allowed.
    Privacy,
}

/// Whether Isle can read the notifications, and if not, why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reach {
    /// Not known yet: Windows is being asked.
    #[default]
    Waiting,
    /// Read, and followed as they come and go.
    Reading,
    /// Windows' listener can't be asked (its answer was an error).
    Unsupported,
    /// Not allowed in Windows' privacy settings; or not said yet (the question was put away).
    Denied,
    Unspecified,
    /// Windows shares none with this Isle (no identity), and reading its own list was not turned on: offered.
    Offered,
    /// Turned on, but Windows' list can't be read here (its library or database missing, or not as Isle knows
    /// it); or Windows held it each time Isle looked (it is read again when Windows next writes it).
    Unreadable,
    Held,
}

#[derive(Default)]
pub struct NotificationsPage {
    pub reach: Reach,
    /// Windows' Do Not Disturb, as last read; and Isle's own (Settings' `notifications_muted`), the bell's.
    pub dnd: bool,
    pub muted: bool,
    pub list: RefCell<List>,
    /// Each app's logo as Windows gave it, and decoded on the island's device (none where it won't decode).
    logos: HashMap<String, Arc<Vec<u8>>>,
    decoded: RefCell<HashMap<String, Decoded>>,
    /// How far the list is scrolled (CSS px), and its height and the room it has (pixels), as last drawn.
    scroll: Cell<f64>,
    extent: Cell<(f64, f64)>,
    /// The first card in view as last drawn, and where it is in the list (CSS px): scrolled, it stays under the
    /// eyes as others come or go above it.
    first: Cell<Option<(u32, f64)>>,
    /// The apps whose notifications are all shown.
    open: RefCell<HashSet<String>>,
    /// The height last fitted, and for what width, scale and bounds: kept while the list is scrolled.
    fitted: Cell<Option<([f64; 4], f64)>>,
}

impl NotificationsPage {
    /// Its tab always shows: where the notifications can't be read, it says why.
    pub fn available(&self) -> bool {
        true
    }

    /// Something nobody has seen yet: the tab's dot, and the closed island's.
    pub fn news(&self) -> bool {
        self.list.borrow().unseen()
    }

    /// Its times say minutes ("5m"), moved on whenever it is drawn, as GNOME's on each opening: no ticking.
    pub fn ticks(&self) -> bool {
        false
    }

    /// The apps' logos of a new read; those of apps no longer there let go.
    pub fn set_logos(&mut self, logos: HashMap<String, Arc<Vec<u8>>>) {
        self.decoded
            .get_mut()
            .retain(|app, _| logos.contains_key(app));
        self.logos = logos;
    }

    /// The drawing device was made anew (the graphics card reset or replaced): the logos decoded on the old one
    /// are let go of, and decoded again on the new one as they are next drawn.
    pub fn forget_device(&self) {
        self.decoded.borrow_mut().clear();
    }

    /// Whether there is a picture to show by the name `app` (an app's id, or a notification's own picture's name).
    pub fn has_logo(&self, app: &str) -> bool {
        self.logos.contains_key(app)
    }

    /// `app`'s logo on `context`'s device, decoded once (again on another device); one that won't decode isn't
    /// tried again on every frame.
    pub fn logo(&self, context: &ID2D1DeviceContext5, app: &str) -> Option<ID2D1Bitmap1> {
        let bytes = self.logos.get(app)?;
        let device = unsafe { context.GetDevice() }.ok()?.as_raw() as usize;
        let mut decoded = self.decoded.borrow_mut();
        if let Some(kept) = decoded
            .get(app)
            .filter(|kept| Arc::ptr_eq(&kept.bytes, bytes) && kept.device == device)
        {
            return kept.bitmap.clone();
        }
        let bitmap = paint::cover(context, bytes).ok();
        decoded.insert(
            app.to_owned(),
            Decoded {
                bytes: bytes.clone(),
                device,
                bitmap: bitmap.clone(),
            },
        );
        bitmap
    }

    /// The list from its newest again: the page is come to.
    pub fn to_top(&self) {
        self.scroll.set(0.0);
        self.first.set(None);
        self.open.borrow_mut().clear();
    }

    /// The others of `id`'s app shown, or back in their row.
    pub fn turn(&self, id: u32) {
        let list = self.list.borrow();
        let Some(item) = list.get(id) else {
            return;
        };
        self.fitted.set(None);
        let mut open = self.open.borrow_mut();
        if !open.remove(&item.app) {
            open.insert(item.app.clone());
        }
    }

    /// Whether the newest are in view.
    pub fn at_top(&self) -> bool {
        self.scroll.get() <= 0.5
    }

    /// The wheel over the page: the list scrolls (St's step: the room's height to the power ⅔, a notch); whether it
    /// moved.
    pub fn wheel(&self, delta: i32, scale: f64) -> bool {
        let (content, room) = self.extent.get();
        let most = (content - room).max(0.0);
        if most <= 0.0 || scale <= 0.0 {
            return false;
        }
        let step = room.max(1.0).powf(2.0 / 3.0);
        let before = self.scroll.get() * scale;
        let after = (before - f64::from(delta) / 120.0 * step).clamp(0.0, most);
        self.scroll.set(after / scale);
        (after - before).abs() > 0.01
    }

    pub fn draw(&self, cx: &Cx, area: Rect) {
        // On screen: seen, as GNOME's opening the page acknowledges them all. Those that come while it is scrolled
        // down are above it: seen once it is back at the top.
        if cx.live && self.at_top() {
            self.list.borrow_mut().see_all();
        }
        // To the page area's edges, as the other pages run (GNOME's page keeps a fixed 560 px; the island's
        // width is Windows' own), and at least PAGE_HEIGHT tall while the island grows round it.
        let area = Rect::new(area.x, area.y, area.w, area.h.max(cx.px(PAGE_HEIGHT)));
        let list = self.list.borrow();
        let reading = self.reach == Reach::Reading;
        let clear = reading && !list.items().is_empty();
        let bar = cx.px(BELL_ICON + 2.0 * BELL_PADDING);
        let middle = area.y + bar / 2.0;
        let mut right = area.right();
        // Clear at the page's right edge, under the gear.
        if clear && let Some(word) = cx.line("Clear", Style::PillSmall) {
            let w = word.width + cx.px(2.0 * CLEAR_PADDING.1);
            let rect = Rect::new(right - w, middle - bar / 2.0, w, bar);
            cx.pill(rect, bar / 2.0, cx.field(cx.hover(rect, super::HOVER)));
            cx.at(&word, rect.x + cx.px(CLEAR_PADDING.1), rect, cx.text());
            cx.target(rect, Action::Notifications(Ask::Clear));
            right = rect.x - cx.px(BAR_SPACING);
        }
        // Do Not Disturb: a bell, a moon on the solid while it is on; alone, it hangs under the gear.
        let hang = if clear {
            0.0
        } else {
            (bar - cx.px(GEAR_ICON)) / 2.0
        };
        let bell = Rect::new(right - bar + hang, middle - bar / 2.0, bar, bar);
        // Lit for Isle's own, the bell's to switch; Windows' own says so in the note below.
        let ask = Action::Notifications(Ask::DoNotDisturb);
        if self.muted {
            cx.main_button(bell, "isle-moon", BELL_ICON, ask);
        } else {
            cx.round_button(bell, "isle-bell", BELL_ICON, ask);
        }
        // The heading, in what is left of the row.
        let heading_room = bell.x - cx.px(BAR_SPACING) - area.x;
        // (On a tall tab the line above says it.)
        if !cx.upright
            && let Some(heading) =
                cx.fitted("Notifications", Style::NotificationsHeading, heading_room)
        {
            let _ = heading.draw(cx.context, area.x, middle - heading.height / 2.0, cx.text());
        }
        let mut top = area.y + bar + cx.px(BAR_BELOW);
        if self.muted || self.dnd {
            top = self.draw_note(cx, area, top);
        }
        let column = Rect::new(area.x, top, area.w, (area.bottom() - top).max(0.0));
        match self.reach {
            Reach::Waiting => {}
            Reach::Reading if !list.read() => {}
            Reach::Reading if list.items().is_empty() => empty(
                cx,
                column,
                ("No notifications", "You\u{2019}re all caught up"),
                None,
            ),
            Reach::Reading => self.draw_list(cx, column, list.items()),
            Reach::Offered => empty(
                cx,
                column,
                (OFFER.0, OFFER.1),
                Some((OFFER.2, Action::Notifications(Ask::TurnOn))),
            ),
            Reach::Unreadable => empty(
                cx,
                column,
                (
                    "Ondaero can\u{2019}t read Windows\u{2019} notification list here",
                    "This Windows keeps it in a way Ondaero doesn\u{2019}t know yet",
                ),
                None,
            ),
            Reach::Held => empty(
                cx,
                column,
                (
                    "Windows is busy with its notification list",
                    "Ondaero reads it again as soon as it changes",
                ),
                None,
            ),
            Reach::Unsupported => empty(
                cx,
                column,
                (
                    "Windows didn\u{2019}t let Ondaero read notifications",
                    "This version of Windows doesn\u{2019}t share them with apps",
                ),
                None,
            ),
            Reach::Denied | Reach::Unspecified => empty(
                cx,
                column,
                (
                    if self.reach == Reach::Denied {
                        "Ondaero can\u{2019}t read your notifications"
                    } else {
                        "Ondaero can\u{2019}t read your notifications yet"
                    },
                    "Allow it in Windows\u{2019} privacy settings",
                ),
                Some(("Open Settings", Action::Notifications(Ask::Privacy))),
            ),
        }
        // The bell and Clear are on top of the list as it scrolls under them: said last.
        cx.target(bell, Action::Notifications(Ask::DoNotDisturb));
    }

    /// Do Not Disturb's words under the heading, in a page `width` wide (pixels): Isle's own (the bell's), or
    /// Windows' own, which only its settings switch (the note leads there).
    fn note(&self, m: Measure, width: f64) -> Option<Text> {
        let room = width - m.px(NOTE_ICON + NOTE_SPACING);
        m.fitted(
            if self.dnd && !self.muted {
                "Windows\u{2019} Do not disturb is on \u{2022} Open its settings"
            } else {
                "Do not disturb: new ones wait here"
            },
            Style::NotificationsNote,
            room,
        )
    }

    /// The page's height (CSS px) with Taller page's "Only as tall as needed", `width` wide (CSS px), at least `normal`
    /// and at most `most`: from its cards' real heights, all of them, or down to the last that fits whole.
    pub fn fitted_height(
        &self,
        graphics: &Graphics,
        texts: &Texts,
        scale: f64,
        width: f64,
        (normal, most): (f64, f64),
    ) -> f64 {
        let list = self.list.borrow();
        if self.reach != Reach::Reading || !list.read() || list.items().is_empty() {
            return normal;
        }
        // Scrolled, it stays as tall as it was: at the screen's bottom another height would move what is read.
        let of = [width, scale, normal, most];
        if !self.at_top()
            && let Some((was, height)) = self.fitted.get()
            && was == of
        {
            return height;
        }
        let m = Measure {
            graphics,
            texts,
            scale,
        };
        let width = width * scale;
        let mut above = BELL_ICON + 2.0 * BELL_PADDING + BAR_BELOW;
        if (self.muted || self.dnd)
            && let Some(words) = self.note(m, width)
        {
            above += (words.height / scale).max(NOTE_ICON) + NOTE_BELOW;
        }
        let now = crate::win::island::now_ms();
        let items = list.items();
        let cards = notifications::rows(items, &self.open.borrow())
            .into_iter()
            .map(|row| card(m, &items[row.at], row, width, now).height / scale);
        let height = notifications::fitted_page(
            cards,
            above + SCROLL_PADDING,
            LIST_SPACING,
            LIST_BELOW + SCROLL_PADDING,
            normal,
            most,
        );
        self.fitted.set(Some((of, height)));
        height
    }

    /// Do Not Disturb's line under the heading; where the list starts after it.
    fn draw_note(&self, cx: &Cx, area: Rect, top: f64) -> f64 {
        let icon = cx.px(NOTE_ICON);
        let windows = self.dnd && !self.muted;
        let Some(words) = self.note(Measure::of(cx), area.w) else {
            return top;
        };
        if windows {
            cx.target(
                Rect::new(
                    area.x,
                    top,
                    icon + cx.px(NOTE_SPACING) + words.width,
                    words.height.max(icon),
                ),
                Action::Notifications(Ask::WindowsDoNotDisturb),
            );
        }
        let height = words.height.max(icon);
        let middle = top + height / 2.0;
        cx.icon_in("isle-moon", area.x, middle - icon / 2.0, icon, cx.muted());
        let _ = words.draw(
            cx.context,
            area.x + icon + cx.px(NOTE_SPACING),
            middle - words.height / 2.0,
            cx.muted(),
        );
        top + height + cx.px(NOTE_BELOW)
    }

    /// The cards in `view`, scrolled, faded at an end with more past it.
    fn draw_list(&self, cx: &Cx, view: Rect, items: &[Item]) {
        let now = crate::win::island::now_ms();
        let rows = notifications::rows(items, &self.open.borrow());
        let items: Vec<&Item> = rows.iter().map(|row| &items[row.at]).collect();
        let cards: Vec<Card> = rows
            .iter()
            .zip(&items)
            .map(|(row, item)| card(Measure::of(cx), item, *row, view.w, now))
            .collect();
        let content = cx.px(SCROLL_PADDING + LIST_BELOW + SCROLL_PADDING)
            + cards.iter().map(|c| c.height).sum::<f64>()
            + cx.px(LIST_SPACING) * cards.len().saturating_sub(1) as f64;
        self.extent.set((content, view.h));
        let most = (content - view.h).max(0.0);
        // Where each card is in the list.
        let mut y = cx.px(SCROLL_PADDING);
        let places: Vec<(u32, f64, f64)> = items
            .iter()
            .zip(&cards)
            .map(|(item, card)| {
                let top = y;
                y += card.height + cx.px(LIST_SPACING);
                (item.id, top, top + card.height)
            })
            .collect();
        let mut scrolled = self.scroll.get();
        if scrolled > 0.5
            && let Some((first, was)) = self.first.get()
            && let Some((_, top, _)) = places.iter().find(|(id, ..)| *id == first)
        {
            scrolled += top / cx.scale - was;
        }
        let offset = (scrolled * cx.scale).clamp(0.0, most);
        self.scroll.set(offset / cx.scale);
        let first = places.iter().find(|(.., bottom)| *bottom > offset);
        self.first
            .set(first.map(|(id, top, _)| (*id, top / cx.scale)));
        // More below: the list stops after the last card it shows whole, its fade over the room under it.
        let more = offset < most - 0.5;
        let whole = more
            .then(|| {
                let mut bottom = cx.px(SCROLL_PADDING) - offset;
                let bottoms = cards.iter().map(|card| {
                    bottom += card.height;
                    let at = bottom;
                    bottom += cx.px(LIST_SPACING);
                    at
                });
                crate::notifications::whole_rows(bottoms, view.h, cx.px(LIST_SPACING))
            })
            .flatten();
        let view = Rect::new(view.x, view.y, view.w, whole.unwrap_or(view.h));
        // Its end at the last card shown whole: nothing past it to fade (unless not even one fits whole).
        let past = cx.px(CARD_PAST);
        let wide = Rect {
            x: view.x - past,
            w: view.w + 2.0 * past,
            ..view
        };
        faded(cx, wide, offset > 0.5, more && whole.is_none(), || {
            let mut y = view.y + cx.px(SCROLL_PADDING) - offset;
            for (item, card) in items.iter().zip(&cards) {
                let rect = Rect::new(view.x, y, view.w, card.height);
                if rect.bottom() > view.y && rect.y < view.bottom() {
                    self.draw_card(cx, item, card, rect, view);
                }
                y += card.height + cx.px(LIST_SPACING);
            }
        });
    }

    fn draw_card(&self, cx: &Cx, item: &Item, card: &Card, rect: Rect, view: Rect) {
        // What of it can be clicked: the part in view.
        let top = rect.y.max(view.y);
        let shown = Rect::new(
            rect.x,
            top,
            rect.w,
            (rect.bottom().min(view.bottom()) - top).max(0.0),
        );
        // Lighter under the pointer, eased (the card's 120 ms).
        let hover = cx.hovered(shown);
        let lit = cx.hover(shown, super::HOVER);
        if lit > 0.0 {
            let past = cx.px(CARD_PAST);
            let under = Rect {
                x: rect.x - past,
                w: rect.w + 2.0 * past,
                ..rect
            };
            let fill = cx.wash(lit);
            cx.pill(under, cx.px(CARD_RADIUS), fill);
        }
        cx.target(shown, Action::Notifications(Ask::Open(item.id)));
        let inner = Rect::new(
            rect.x + cx.px(CARD_PADDING.1),
            rect.y + cx.px(CARD_PADDING.0),
            rect.w - cx.px(2.0 * CARD_PADDING.1),
            card.inner,
        );
        // Several lines: from the top, the icon and the time level with the title; one line, all in the middle.
        let at = |height: f64| {
            if card.body.is_some() || !card.buttons.is_empty() {
                inner.y
            } else {
                inner.y + (inner.h - height) / 2.0
            }
        };
        let badge = cx.px(BADGE);
        let badge_y = at(badge);
        match self.logo(cx.context, &item.logo) {
            Some(logo) => draw_logo(cx.context, &logo, inner.x, badge_y, badge, cx.alpha),
            None => {
                let glyph = cx.px(GLYPH);
                cx.icon_in(
                    "isle-info-symbolic",
                    inner.x + (badge - glyph) / 2.0,
                    badge_y + (badge - glyph) / 2.0,
                    glyph,
                    cx.muted(),
                );
            }
        }
        let texts_x = inner.x + badge + cx.px(CARD_SPACING);
        let texts_h = card.title_height()
            + card
                .body
                .as_ref()
                .map(|b| cx.px(TEXTS_SPACING) + b.height)
                .unwrap_or(0.0)
            + card.actions;
        let mut y = at(texts_h);
        if let Some(title) = &card.title {
            let _ = title.draw(cx.context, texts_x, y, cx.text());
        }
        y += card.title_height() + cx.px(TEXTS_SPACING);
        if let Some(body) = &card.body {
            clipped(
                cx.context,
                Rect::new(texts_x, y, card.texts, body.height),
                || {
                    let _ = body.draw(cx.context, texts_x, y, cx.muted());
                },
            );
            y += body.height;
        } else {
            y -= cx.px(TEXTS_SPACING);
        }
        // Its own buttons, on top of the card's own click.
        let actions_y = y + cx.px(ACTIONS_TOP);
        for (index, (word, place)) in card.buttons.iter().enumerate() {
            let rect = Rect::new(texts_x + place.x, actions_y + place.y, place.w, place.h);
            if rect.bottom() <= view.y || rect.y >= view.bottom() {
                continue;
            }
            cx.pill(rect, rect.h / 2.0, cx.field(cx.hover(rect, super::HOVER)));
            cx.at(word, rect.x + (rect.w - word.width) / 2.0, rect, cx.text());
            // After its own, the one that shows the others of its app.
            let ask = if index < card.own {
                Ask::Button(item.id, card.places[index])
            } else {
                Ask::More(item.id)
            };
            cx.target(rect, Action::Notifications(ask));
        }
        // The corner: the time, or under the pointer its ×, the two cross-fading over 120 ms (`notify::hover`).
        let dismiss = cx.px(DISMISS_ICON + 2.0 * DISMISS_PADDING);
        let corner_h = card.time_height().max(dismiss);
        let corner_y = at(corner_h);
        let tools = cx.light(
            (shown.x.round() as i64, shown.y.round() as i64, -3, 0),
            hover,
            super::HOVER,
            crate::motion::Curve::OutQuad,
        );
        let faded = |alpha: f64| Cx {
            alpha: cx.alpha * alpha,
            ..*cx
        };
        if tools > 0.0 {
            let cx = &faded(tools);
            let button = Rect::new(
                inner.right() - dismiss,
                corner_y + (corner_h - dismiss) / 2.0,
                dismiss,
                dismiss,
            );
            let lit = cx.hover(button, super::HOVER);
            if lit > 0.0 {
                cx.pill(button, dismiss / 2.0, cx.wash(lit));
            }
            let icon = cx.px(DISMISS_ICON);
            cx.icon_in(
                "isle-close-symbolic",
                button.x + (dismiss - icon) / 2.0,
                button.y + (dismiss - icon) / 2.0,
                icon,
                mix(cx.muted(), cx.text(), lit),
            );
            if hover {
                cx.target(button, Action::Notifications(Ask::Dismiss(item.id)));
            }
        }
        if tools < 1.0
            && let Some(time) = &card.time
        {
            let cx = &faded(1.0 - tools);
            let _ = time.draw(
                cx.context,
                inner.right() - time.width,
                corner_y + (corner_h - time.height) / 2.0,
                cx.muted(),
            );
        }
    }
}

/// An app's logo decoded: from which bytes, on which device, and the picture.
struct Decoded {
    bytes: Arc<Vec<u8>>,
    device: usize,
    bitmap: Option<ID2D1Bitmap1>,
}

/// A card laid out: its height, its insides' height, its texts' width, and its words (none where they would not
/// lay out: the card keeps its place, so the list still adds up).
struct Card {
    height: f64,
    inner: f64,
    texts: f64,
    title: Option<Text>,
    body: Option<Text>,
    time: Option<Text>,
    /// Its buttons: each one's word, and where it is from the row's left and top, with its size.
    buttons: Vec<(Text, Rect)>,
    /// How many of them are the notification's own, and which ones.
    own: usize,
    places: Vec<usize>,
    /// The buttons' rows' height, with the room over them (0 without any).
    actions: f64,
}

impl Card {
    fn title_height(&self) -> f64 {
        self.title.as_ref().map(|t| t.height).unwrap_or(0.0)
    }

    fn time_height(&self) -> f64 {
        self.time.as_ref().map(|t| t.height).unwrap_or(0.0)
    }
}

/// What a card's size is measured with: the island's words at its scale, whether drawn or not (the page's height
/// is fitted before it is drawn, `NotificationsPage::fitted_height`).
#[derive(Clone, Copy)]
struct Measure<'a> {
    graphics: &'a Graphics,
    texts: &'a Texts,
    scale: f64,
}

impl Measure<'_> {
    fn of<'a>(cx: &'a Cx) -> Measure<'a> {
        Measure {
            graphics: cx.graphics,
            texts: cx.texts,
            scale: cx.scale,
        }
    }

    fn px(&self, v: f64) -> f64 {
        v * self.scale
    }

    fn line(&self, words: &str, style: Style) -> Option<Text> {
        self.texts.line(self.graphics, words, style).ok()
    }

    fn fitted(&self, words: &str, style: Style, width: f64) -> Option<Text> {
        self.texts.fitted(self.graphics, words, style, width).ok()
    }
}

fn card(m: Measure, item: &Item, row: Row, width: f64, now: i64) -> Card {
    let time_words = notifications::ago(now - item.at_ms, item.weekday, item.day, item.month);
    let time = m.line(&time_words, Style::NotificationTime);
    let dismiss = m.px(DISMISS_ICON + 2.0 * DISMISS_PADDING);
    let time_w = time.as_ref().map(|t| t.width).unwrap_or(0.0);
    let corner_w = (time_w + m.px(TIME_PADDING)).max(dismiss);
    let texts =
        (width - m.px(2.0 * CARD_PADDING.1 + BADGE + 2.0 * CARD_SPACING) - corner_w).max(m.px(1.0));
    let title = m.fitted(&item.title, Style::NotificationTitle, texts);
    let body = (!item.body.is_empty())
        .then(|| {
            m.texts
                .clamped(
                    m.graphics,
                    &item.body,
                    Style::NotificationBody,
                    texts,
                    BODY_LINES,
                )
                .ok()
        })
        .flatten();
    // Its buttons whole, never cut: those that don't fit go on to a line below.
    let mut buttons = Vec::new();
    let more = row.more.map(|(count, open)| {
        if open {
            "Show less".to_owned()
        } else {
            format!("+{count} more")
        }
    });
    let mut places = Vec::new();
    let (mut x, mut y, mut line) = (0.0, 0.0, 0.0f64);
    let labels = item.buttons.iter().map(|button| &button.label);
    for (place, label) in labels.chain(&more).enumerate() {
        let Some(word) = m.fitted(
            label,
            Style::PillSmall,
            texts - m.px(2.0 * ACTION_PADDING.1),
        ) else {
            continue;
        };
        let w = word.width + m.px(2.0 * ACTION_PADDING.1);
        let h = word.height + m.px(2.0 * ACTION_PADDING.0);
        if x > 0.0 && x + w > texts + 0.5 {
            x = 0.0;
            y += line + m.px(ACTIONS_SPACING);
            line = 0.0;
        }
        buttons.push((word, Rect::new(x, y, w, h)));
        if place < item.buttons.len() {
            places.push(place);
        }
        x += w + m.px(ACTIONS_SPACING);
        line = line.max(h);
    }
    let actions = if buttons.is_empty() {
        0.0
    } else {
        m.px(ACTIONS_TOP) + y + line
    };
    let mut card = Card {
        height: 0.0,
        inner: 0.0,
        texts,
        title,
        body,
        time,
        buttons,
        own: places.len(),
        places,
        actions,
    };
    let texts_h = card.title_height()
        + card
            .body
            .as_ref()
            .map(|b| m.px(TEXTS_SPACING) + b.height)
            .unwrap_or(0.0)
        + card.actions;
    card.inner = m
        .px(BADGE)
        .max(texts_h)
        .max(card.time_height().max(dismiss));
    card.height = card.inner + m.px(2.0 * CARD_PADDING.0);
    card
}

/// In place of the list: what there is to say, and a button under it when there is something to do.
fn empty(cx: &Cx, column: Rect, (title, hint): (&str, &str), button: Option<(&str, Action)>) {
    let below = button
        .as_ref()
        .map_or(0.0, |_| cx.px(PILL_ABOVE + super::CAPSULE));
    let y = cx.empty(column, "isle-bell", title, hint, below);
    if let Some((word, action)) = button {
        let w = cx.capsule_width(false, word);
        let (middle, _) = column.middle();
        let rect = Rect::new(
            middle - w / 2.0,
            y + cx.px(PILL_ABOVE),
            w,
            cx.px(super::CAPSULE),
        );
        cx.capsule(rect, None, word, true, true, action);
    }
}

/// An app's logo as it is (no crop, no plate: an app's colour icon stands alone, as GNOME's), `size` pixels square.
pub fn draw_logo(
    context: &ID2D1DeviceContext5,
    logo: &ID2D1Bitmap1,
    x: f64,
    y: f64,
    size: f64,
    opacity: f64,
) {
    unsafe {
        context.DrawBitmap(
            logo,
            Some(&D2D_RECT_F {
                left: x as f32,
                top: y as f32,
                right: (x + size) as f32,
                bottom: (y + size) as f32,
            }),
            opacity.clamp(0.0, 1.0) as f32,
            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
            None,
            None,
        );
    }
}

/// Draws `draw` cut to `rect`.
fn clipped(context: &ID2D1DeviceContext5, rect: Rect, draw: impl FnOnce()) {
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    unsafe {
        context.PushAxisAlignedClip(
            &D2D_RECT_F {
                left: rect.x as f32,
                top: rect.y as f32,
                right: rect.right() as f32,
                bottom: rect.bottom() as f32,
            },
            D2D1_ANTIALIAS_MODE_ALIASED,
        );
        draw();
        context.PopAxisAlignedClip();
    }
}

/// Draws `draw` kept within `view`, fading out over FADE at its top and bottom where `top` and `bottom` say there is
/// more past them (St's `-st-vfade-offset`).
fn faded(cx: &Cx, view: Rect, top: bool, bottom: bool, draw: impl FnOnce()) {
    if view.h <= 0.0 {
        return;
    }
    let fade = (cx.px(FADE) / view.h).min(0.5) as f32;
    let alpha = |faded: bool| if faded { 0.0 } else { 1.0 };
    let stops = [
        (0.0, alpha(top)),
        (fade, 1.0),
        (1.0 - fade, 1.0),
        (1.0, alpha(bottom)),
    ]
    .map(|(position, a)| D2D1_GRADIENT_STOP {
        position,
        color: color(1.0, 1.0, 1.0, a),
    });
    let brush: Option<ID2D1Brush> = unsafe {
        cx.context
            .cast::<ID2D1RenderTarget>()
            .and_then(|target| {
                target.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            })
            .and_then(|collection| {
                cx.context.CreateLinearGradientBrush(
                    &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: Vector2 {
                            x: 0.0,
                            y: view.y as f32,
                        },
                        endPoint: Vector2 {
                            x: 0.0,
                            y: view.bottom() as f32,
                        },
                    },
                    None,
                    &collection,
                )
            })
            .and_then(|brush| brush.cast())
            .ok()
    };
    let mut layer = D2D1_LAYER_PARAMETERS1 {
        contentBounds: D2D_RECT_F {
            left: view.x as f32 - 1.0,
            top: view.y as f32,
            right: view.right() as f32 + 1.0,
            bottom: view.bottom() as f32,
        },
        geometricMask: std::mem::ManuallyDrop::new(None),
        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        maskTransform: Matrix3x2::identity(),
        opacity: 1.0,
        opacityBrush: std::mem::ManuallyDrop::new(brush),
        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
    };
    unsafe {
        cx.context.PushLayer(&layer, None);
        draw();
        cx.context.PopLayer();
        // The layer took its own reference to the brush: this one is let go.
        std::mem::ManuallyDrop::drop(&mut layer.opacityBrush);
    }
}
