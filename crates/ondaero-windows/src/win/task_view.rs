// SPDX-License-Identifier: GPL-3.0-or-later

//! The open task in the Tasks window, on black: at the page's right, over it in a narrow window, or in its whole
//! room. What it is called, what is set of it, its note, steps, files and comments.

use super::page_view::GAP;
use super::*;
use crate::uploads::{State, Upload};
use crate::win::ru::{list_name, own};

/// The panel's sides, its first line, and how it starts from the panel's top.
const SIDE: f64 = 24.0;
const HEAD: (f64, f64) = (12.0, 36.0);
/// A property's row, and where its value starts.
const PROPERTY: f64 = 34.0;
const VALUE: f64 = 120.0;
/// A step's row, and its words from its circle's left.
const STEP: f64 = 34.0;
const WORDS: f64 = 30.0;
/// The least width of the whole room that has the properties and the comments in a column of their own.
const SPLIT: f64 = 780.0;

/// Between the two columns.
const APART: f64 = 32.0;
/// A part's sheet: its sides, its top and bottom.
const PAD: (f64, f64) = (18.0, 10.0);

/// A part of the task on a sheet of its own, so that one does not run into the next: drawn once out of sight for how
/// tall it is. Where the sheet ends, or `y` if there is nothing in it.
fn sheet(p: &Painter, [x, y, width]: [f64; 3], part: impl Fn(&Painter, [f64; 3]) -> f64) -> f64 {
    let s = p.s;
    let at = [x + PAD.0 * s, y + PAD.1 * s, width - 2.0 * PAD.0 * s];
    let nowhere = RefCell::default();
    let probe = Painter {
        targets: &nowhere,
        clip: Cell::new(None),
        ..*p
    };
    let mut end = at[1];
    probe.clip_inner([0.0; 4], || end = part(&probe, at));
    if end - at[1] < 1.0 {
        return y;
    }
    let tall = end - y + PAD.1 * s;
    p.sheet([x, y, width, tall]);
    part(p, at);
    y + tall
}

/// What is under a sheet that ends at `end`: nothing changes where the sheet was not there at all.
fn after(y: f64, gap: f64, end: f64) -> f64 {
    if end > y { end + gap } else { y }
}

/// How far a column whose words end at `end` can go, and its bar.
fn column_end(p: &Painter, r: [f64; 4], end: f64, scroll: f64) -> f64 {
    let s = p.s;
    let over = (end + scroll + 20.0 * s - r[1] - r[3]).max(0.0);
    if over > 0.0 && r[3] > 64.0 * s {
        let track = r[3] - 24.0 * s;
        let thumb = (track * r[3] / (r[3] + over)).max(32.0 * s);
        let offset = (track - thumb) * (scroll / over).min(1.0);
        let bar = [
            r[0] + r[2] - 9.0 * s,
            r[1] + 12.0 * s + offset,
            4.0 * s,
            thumb,
        ];
        p.fill(bar, 2.0 * s, p.ui.stroke);
    }
    over
}

/// The columns of the open task: the words' left and width, and the second column's where there is one.
fn columns(x: f64, width: f64, full: bool, s: f64) -> ([f64; 2], Option<[f64; 2]>) {
    if !full || width < SPLIT * s {
        return ([x, width], None);
    }
    let second = (width * 0.36).clamp(320.0 * s, 420.0 * s);
    let apart = APART * s;
    let first = width - second - apart;
    ([x, first], Some([x + first + apart, second]))
}

/// A property as its row has it.
struct Property<'a> {
    icon: &'static str,
    name: &'a str,
    value: &'a str,
    /// Whether it has a value, or says that it has none.
    set: bool,
    hit: Hit,
    clear: Option<Hit>,
}

impl TasksWindow {
    pub(super) fn draw_panel(&self, page: &Painter, id: u32) {
        let s = page.s;
        let Some(task) = self.board.task(id) else {
            return;
        };
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let full = self.full_task();
        let panel = if full {
            let top = (BAR + 2.0) * s;
            [
                self.edge(),
                top,
                w - 2.0 * self.edge(),
                h - top + blocks::ISLAND_RADIUS * s,
            ]
        } else {
            if self.panel_over() {
                self.scrim(page);
            }
            self.side_rect()
        };
        page.ink().black(panel);
        page.hit(panel, Hit::Scrim.not_scrim());
        let shown = [panel[0], panel[1], panel[2], h - panel[1]];
        self.panel_rect.set(shown);
        let p = &page.on_island();
        let margin = if full {
            (SIDE * 2.0 * s).max((panel[2] - 1180.0 * s) / 2.0)
        } else {
            SIDE * s
        };
        let margin = margin.min(panel[2] * 0.08).max(SIDE * s);
        let (x, inner) = (panel[0] + margin, panel[2] - 2.0 * margin);
        let head = [x, panel[1] + HEAD.0 * s, inner, HEAD.1 * s];
        self.task_head(p, task, head, full);
        let body_top = head[1] + head[3] + 6.0 * s;
        let body = [panel[0], body_top, panel[2], (h - body_top).max(0.0)];
        let ([x, inner], second) = columns(x, inner, full, s);
        // Each column goes by on its own: the words with what is done, and what is set with what is said.
        let apart = second.map_or(panel[0] + panel[2], |[left, _]| left - APART / 2.0 * s);
        let left = [body[0], body[1], apart - body[0], body[3]];
        p.clip(left);
        let gap = GAP * s;
        let start = body_top + 4.0 * s - self.panel_scroll;
        let mut y = self.task_title(p, task, [x, start, inner], full) + 6.0 * s;
        if self.board.unheard(id, crate::win::sync::hub_now_ms()) {
            y = self.task_unheard(p, id, [x, y, inner]) + gap;
        }
        if second.is_none() {
            y = sheet(p, [x, y, inner], |p, at| self.task_properties(p, task, at)) + gap;
        }
        y = self.task_note(p, task, [x, y, inner], full) + gap;
        // Above the steps: under a long list of them the files would be out of sight.
        // With the hub away and no file here there is nothing to show or to add.
        if self.board.online
            || !task.attachments.is_empty()
            || self.board.uploads.of(&task.hub).count() > 0
        {
            y = after(
                y,
                gap,
                sheet(p, [x, y, inner], |p, at| self.task_files(p, task, at)),
            );
        }
        y = sheet(p, [x, y, inner], |p, at| self.task_steps(p, task, at)) + gap;
        y = after(
            y,
            gap,
            sheet(p, [x, y, inner], |p, at| self.draw_time(p, task, at)),
        );
        y = after(
            y,
            gap,
            sheet(p, [x, y, inner], |p, at| self.draw_work(p, task, at)),
        );
        y = after(y, gap, self.draw_auto_line(p, task, [x, y, inner]));
        y = after(y, gap, self.draw_past_line(p, task, [x, y, inner]));
        y = after(
            y,
            gap,
            sheet(p, [x, y, inner], |p, [x, y, inner]| {
                self.draw_given(p, id, x, y, inner)
            }),
        );
        if second.is_none() {
            y = after(
                y,
                gap,
                sheet(p, [x, y, inner], |p, at| self.task_comments(p, task, at)),
            );
        }
        y = self.task_end(p, task, [x, y + 4.0 * s, inner]);
        p.unclip();
        let over = column_end(p, left, y, self.panel_scroll);
        self.most_panel.set(over);
        self.most_talk.set(0.0);
        if let Some([x, inner]) = second {
            let right = [apart, body[1], panel[0] + panel[2] - apart, body[3]];
            self.talk_rect.set(right);
            p.clip(right);
            let start = body_top + 4.0 * s - self.talk_scroll;
            let mut y = sheet(p, [x, start, inner], |p, at| {
                self.task_properties(p, task, at)
            }) + gap;
            y = after(
                y,
                gap,
                sheet(p, [x, y, inner], |p, at| self.task_comments(p, task, at)),
            );
            p.unclip();
            self.most_talk
                .set(column_end(p, right, y, self.talk_scroll));
        }
    }

    /// Where the task is (a press moves it), its menu, its whole room, and closing it.
    fn task_head(&self, p: &Painter, task: &planner::Task, r: [f64; 4], full: bool) {
        let s = p.s;
        let ui = p.ui;
        let mut right = r[0] + r[2] + 8.0 * s;
        for (icon, hit) in [
            ("isle-close-symbolic", Hit::Close),
            ("isle-more", Hit::TaskMenu),
            (
                if full { "isle-shrink" } else { "isle-expand" },
                Hit::ExpandTask,
            ),
        ] {
            right -= 32.0 * s;
            p.button_small([right, r[1] + 2.0 * s, 32.0 * s, 32.0 * s], icon, hit);
        }
        let list = self.board.list(task.list);
        let name = list.map(|l| list_name(&l.name)).unwrap_or_default();
        let place = match list {
            Some(l) if l.kind == Kind::Board => {
                format!("{} \u{b7} {name}", self.board.space_name(&l.space))
            }
            _ => name,
        };
        let most = right - r[0] - 8.0 * s;
        let wide = (p.measure(&place, &p.f.small) + 40.0 * s).min(most);
        let at = [r[0] - 10.0 * s, r[1] + 4.0 * s, wide, 28.0 * s];
        let hit = Hit::ListButton;
        p.ink().tint(at, blocks::DRAG_RADIUS * s, p.state(hit));
        let used = p.text_mid(&place, &p.f.small, r[0], at, ui.muted, wide - 34.0 * s);
        p.icon(
            "isle-chevron-down-symbolic",
            r[0] + used + 5.0 * s,
            at[1] + 8.0 * s,
            12.0 * s,
            ui.muted,
        );
        p.hit(at, hit);
        p.ring_if(hit, at, blocks::DRAG_RADIUS * s);
    }

    /// Its circle and its name; where they end.
    fn task_title(
        &self,
        p: &Painter,
        task: &planner::Task,
        [x, top, width]: [f64; 3],
        full: bool,
    ) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let mut y = top;
        self.check(p, task.id, task.done, x, y + 4.0 * s);
        let at = x + WORDS * s;
        let room = width - WORDS * s;
        if self.edit == Some(Edit::Title) {
            let r = [at - 8.0 * s, y - 5.0 * s, room + 8.0 * s, 38.0 * s];
            p.field(r, &self.text, "Task title", true);
            y += 40.0 * s;
            if let Some((Edit::Title, words)) = self.error {
                p.text(words, &p.f.small, at, y, ui.danger, room);
                y += 20.0 * s;
            }
        } else {
            // Keep the original title intact when editing or syncing a multiline task.
            let (headline, body) = task
                .title
                .trim()
                .split_once('\n')
                .unwrap_or((&task.title, ""));
            let has_body = !body.trim().is_empty();
            let (headline, body) = (own(headline.trim_end()), own(body.trim()));
            let ink = if task.done { ui.muted } else { ui.text };
            let font = if full { &p.f.big } else { &p.f.title };
            let r = |used: f64| [at - 8.0 * s, y - 4.0 * s, room + 16.0 * s, used + 8.0 * s];
            let tall = p.wrapped_height(&headline, font, room);
            p.ink()
                .tint(r(tall), blocks::ROW_RADIUS * s, p.state(Hit::Title));
            let mut used = p.wrapped(&headline, font, at, y, room, ink);
            if has_body {
                used += 8.0 * s;
                used += p.wrapped(&body, &p.f.body, at, y + used, room, ink);
            }
            p.hit(r(used), Hit::Title);
            p.ring_if(Hit::Title, r(used), blocks::ROW_RADIUS * s);
            y += used + 10.0 * s;
        }
        if !self.board.task_writable(task.id) {
            let words = "You can only view this space: changes made here are not kept.";
            y += p.wrapped(words, &p.f.small, x, y, width, ui.muted) + 8.0 * s;
        }
        y
    }

    /// What is set of the task, a row each: its value is what is pressed.
    fn task_properties(&self, p: &Painter, task: &planner::Task, [x, top, width]: [f64; 3]) -> f64 {
        let s = p.s;
        let mut y = top;
        let list = self.board.list(task.list);
        let shared = list.is_some_and(|l| l.kind == Kind::Board);
        let mut put = |property: Property| {
            self.property(p, [x, y, width, PROPERTY * s], &property);
            y += PROPERTY * s;
        };
        let due = task.due.map_or_else(
            || tr("Not set"),
            |d| planner::due_words(d, p.now.day, p.lang, p.twelve),
        );
        put(Property {
            icon: "isle-calendar",
            name: "Due",
            value: &due,
            set: task.due.is_some(),
            hit: Hit::DueButton,
            clear: task.due.map(|_| Hit::DueClear),
        });
        if task.repeat.is_some() || self.board.team.is_some_and(|team| team.task_repeats) {
            let words = task.repeat.as_ref().map_or_else(
                || tr("Does not repeat"),
                |rule| super::repeat_view::rule_words(rule, p.now.day),
            );
            put(Property {
                icon: "isle-repeat",
                name: "Repeat",
                value: &words,
                set: task.repeat.is_some(),
                hit: Hit::Repeat(super::repeat_view::Press::Open),
                clear: None,
            });
        }
        // Who it is for: only where others may change tasks too.
        if shared {
            let names: Vec<String> = task
                .assignees
                .iter()
                .map(|p| self.board.person_name(p))
                .filter(|n| !n.is_empty())
                .collect();
            let value = if names.is_empty() {
                tr("Nobody")
            } else {
                names.join(", ")
            };
            put(Property {
                icon: "isle-user",
                name: "Assigned to",
                value: &value,
                set: !names.is_empty(),
                hit: Hit::AssignButton,
                clear: None,
            });
        }
        if let Some(column) = list.and_then(|l| l.columns.get(task.column)) {
            put(Property {
                icon: "isle-board",
                name: "Column",
                value: &column.name,
                set: true,
                hit: Hit::StageButton,
                clear: None,
            });
        }
        let remind = task.remind.map_or_else(
            || tr("Off"),
            |r| match r.before {
                // Its moment is in the menu; the due time stands above.
                Some(before) => super::before_words(before),
                None => planner::at_words(r.at, p.now.day, p.lang, p.twelve),
            },
        );
        put(Property {
            icon: "isle-bell",
            name: "Remind me",
            value: &remind,
            set: task.remind.is_some(),
            hit: Hit::RemindButton,
            clear: task.remind.map(|_| Hit::RemindOff),
        });
        // One before the due time goes with that, and does not repeat by itself.
        if let Some(r) = task.remind.filter(|r| r.before.is_none()) {
            put(Property {
                icon: "isle-reset",
                name: "Reminds",
                value: &tr(if r.repeat == Repeat::Never {
                    "Once"
                } else {
                    r.repeat.name()
                }),
                set: r.repeat != Repeat::Never,
                hit: Hit::RepeatButton,
                clear: None,
            });
        }
        y = self.task_tags(p, task, [x, y, width]);
        let mut put = |property: Property| {
            self.property(p, [x, y, width, PROPERTY * s], &property);
            y += PROPERTY * s;
        };
        put(Property {
            icon: "isle-sun-symbolic",
            name: "My day",
            value: &tr(if task.my_day { "Today" } else { "Add" }),
            set: task.my_day,
            hit: Hit::MyDayButton,
            clear: None,
        });
        put(Property {
            icon: "isle-pin",
            name: "Pin",
            value: &tr(if task.pinned { "Pinned" } else { "Not pinned" }),
            set: task.pinned,
            hit: Hit::PinButton,
            clear: None,
        });
        if self.board.may_prioritize(task) {
            let priority = self.board.marks(task).0;
            put(Property {
                icon: "isle-flag",
                name: "Task priority",
                value: &priority_name(priority),
                set: priority.is_some(),
                hit: Hit::PriorityButton,
                clear: None,
            });
        }
        if self.board.may_heat(task) {
            let hot = self.board.is_hot(task);
            put(Property {
                icon: "isle-flame",
                name: "Hot task",
                value: &tr(if hot { "Yes" } else { "No" }),
                set: hot,
                hit: Hit::HotButton,
                clear: None,
            });
        }
        if self.board.task_writable(task.id) {
            // Where the task shows by itself once a device is unlocked.
            let row = [x, y, width, PROPERTY * s];
            self.property_name(p, row, "isle-laptop-symbolic", "On unlock");
            let mut at = x + VALUE * s;
            for (pc, words, tag) in [
                (true, "PC", "ondaero-pc"),
                (false, "Phone", "ondaero-phone"),
            ] {
                let words = tr(words);
                let on = task.tags.iter().any(|v| v == tag);
                let hit = Hit::Device(pc);
                let wide = p.measure(&words, &p.f.body) + 46.0 * s;
                let r = [at, y + 2.0 * s, wide, PROPERTY * s - 4.0 * s];
                p.ink().tint(r, r[3] / 2.0, p.state(hit));
                self.small_check(p, [at + 12.0 * s, y + 9.0 * s], on);
                let ink = if on { p.ui.text } else { p.ui.muted };
                p.text_mid(&words, &p.f.body, at + 36.0 * s, r, ink, wide);
                p.hit(r, hit);
                p.ring_if(hit, r, r[3] / 2.0);
                at += wide + 2.0 * s;
            }
            y += PROPERTY * s;
        }
        y
    }

    /// A square box, ticked or not.
    pub(super) fn small_check(&self, p: &Painter, [x, y]: [f64; 2], on: bool) {
        let s = p.s;
        let r = [x, y, 16.0 * s, 16.0 * s];
        if on {
            p.fill(r, 5.0 * s, p.ui.solid);
            let (cx, cy) = (x + 2.0 * s, y + 2.0 * s);
            p.icon("isle-check-symbolic", cx, cy, 12.0 * s, p.ui.on_solid);
        } else {
            p.stroke_width(r, 5.0 * s, p.ui.muted, 1.5 * s);
        }
    }

    fn property_name(&self, p: &Painter, r: [f64; 4], icon: &'static str, name: &str) {
        let s = p.s;
        let size = 15.0 * s;
        p.icon(icon, r[0], r[1] + (r[3] - size) / 2.0, size, p.ui.muted);
        let x = r[0] + 24.0 * s;
        p.text_mid(name, &p.f.body, x, r, p.ui.muted, (VALUE - 24.0) * s);
    }

    fn property(&self, p: &Painter, r: [f64; 4], property: &Property) {
        let s = p.s;
        let ui = p.ui;
        self.property_name(p, r, property.icon, property.name);
        let at = blocks::property_value(r, s);
        let state = p.state(property.hit);
        p.ink().tint(at, at[3] / 2.0, state);
        p.hit(at, property.hit);
        p.ring_if(property.hit, at, at[3] / 2.0);
        let mut x = at[0] + 12.0 * s;
        let mut most = at[0] + at[2] - 12.0 * s - x;
        if let Some(clear) = property.clear {
            let c = [
                at[0] + at[2] - 30.0 * s,
                at[1] + 2.0 * s,
                28.0 * s,
                28.0 * s,
            ];
            p.remove_chip(c, clear);
            most -= 22.0 * s;
        }
        if property.hit == Hit::AssignButton && property.set {
            for name in property.value.split(", ").take(3) {
                p.avatar(name, [x, r[1] + 6.0 * s, 22.0 * s, 22.0 * s]);
                x += 24.0 * s;
                most -= 24.0 * s;
            }
            x += 6.0 * s;
            most -= 6.0 * s;
        }
        let ink = if property.set { ui.text } else { ui.muted };
        p.text_mid(property.value, &p.f.body, x, r, ink, most);
    }

    /// The task's tags in their row, over more lines when they are many; the last adds one.
    fn task_tags(&self, p: &Painter, task: &planner::Task, [x, top, width]: [f64; 3]) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let writable = self.board.task_writable(task.id);
        let mut y = top;
        let row = [x, y, width, PROPERTY * s];
        self.property_name(p, row, "isle-hash", "Tags");
        let from = x + VALUE * s;
        let end = x + width;
        let mut tx = from;
        let h = 28.0 * s;
        for (i, tag) in task.tags.iter().enumerate() {
            if writable && matches!(tag.as_str(), "ondaero-pc" | "ondaero-phone") {
                continue;
            }
            let after = if writable { 34.0 } else { 20.0 } * s;
            let wide = (p.measure(tag, &p.f.body) + 12.0 * s + after).min(end - from);
            if tx > from && tx + wide > end {
                tx = from;
                y += PROPERTY * s;
            }
            let t = [tx, y + 3.0 * s, wide, h];
            p.text_mid(tag, &p.f.body, tx + 12.0 * s, t, ui.text, wide - after);
            if writable {
                let c = [tx + wide - 30.0 * s, t[1], h, h];
                p.remove_chip(c, Hit::TagRemove(i));
            }
            tx += wide;
        }
        if self.edit == Some(Edit::Tag) {
            y += PROPERTY * s;
            self.entry(p, [x, y, width, 38.0 * s], "Tag", "Add", None);
            return y + 44.0 * s;
        }
        if writable {
            let words = tr("Add");
            let hit = Hit::TagAdd;
            let wide = p.measure(&words, &p.f.body) + 42.0 * s;
            if tx > from && tx + wide > end {
                tx = from;
                y += PROPERTY * s;
            }
            let t = [tx, y + 3.0 * s, wide, h];
            p.ink().tint(t, h / 2.0, p.state(hit));
            let at = [tx + 12.0 * s, t[1] + 7.0 * s];
            p.icon("isle-plus-symbolic", at[0], at[1], 14.0 * s, ui.muted);
            p.text_mid(&words, &p.f.body, tx + 31.0 * s, t, ui.muted, wide);
            p.hit(t, hit);
            p.ring_if(hit, t, h / 2.0);
        }
        y + PROPERTY * s
    }

    /// A part's name, with how many are in it.
    pub(super) fn task_section(
        &self,
        p: &Painter,
        words: &str,
        count: &str,
        [x, y, width]: [f64; 3],
    ) -> f64 {
        let s = p.s;
        let line = [x, y + 8.0 * s, width, 20.0 * s];
        let used = p.text_mid(words, &p.f.nav.strong, x, line, p.ui.text, width);
        let at = x + used + 8.0 * s;
        p.text_mid(count, &p.f.body, at, line, p.ui.muted, x + width - at);
        y + 34.0 * s
    }

    /// A row that adds something to the task.
    pub(super) fn task_adder(
        &self,
        p: &Painter,
        [x, y, width]: [f64; 3],
        icon: &'static str,
        words: &str,
        hit: Hit,
    ) {
        let s = p.s;
        let r = [x - 12.0 * s, y, width + 24.0 * s, STEP * s];
        p.ink().tint(r, r[3] / 2.0, p.state(hit));
        let ink = if p.lit(hit) { p.ui.text } else { p.ui.muted };
        let at = y + (STEP - 16.0) / 2.0 * s;
        p.icon(icon, x + s, at, 16.0 * s, ink);
        p.text_mid(words, &p.f.body, x + WORDS * s, r, ink, width - WORDS * s);
        p.hit(r, hit);
        p.ring_if(hit, r, r[3] / 2.0);
    }

    /// The steps: how many are done, a bar of it, each with its circle, then the field that adds one.
    fn task_steps(&self, p: &Painter, task: &planner::Task, [x, y, inner]: [f64; 3]) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let writable = self.board.task_writable(task.id);
        let mut y = y;
        let draft = self.draft(Edit::Subtask);
        let all = task.subtasks.len();
        if all > 0 {
            let done = task.subtasks.iter().filter(|s| s.done).count();
            let count = format!("{done} {} {all}", tr("of"));
            y = self.task_section(p, "Subtasks", &count, [x, y, inner]);
            p.fill([x, y, inner, 4.0 * s], 2.0 * s, ui.line);
            if done > 0 {
                let wide = inner * done as f64 / all as f64;
                p.fill([x, y, wide, 4.0 * s], 2.0 * s, ui.success);
            }
            y += 12.0 * s;
        }
        for (i, sub) in task.subtasks.iter().enumerate() {
            self.task_step(p, i, sub, writable, [x, y, inner]);
            y += STEP * s;
        }
        if writable && all >= planner::MOST_STEPS {
            let r = [x, y, inner, STEP * s];
            let words = "A task takes 100 subtasks at most";
            p.text_mid(words, &p.f.small, x, r, ui.muted, inner);
            y += STEP * s;
        } else if writable {
            if self.edit == Some(Edit::Subtask) {
                let r = [x - 8.0 * s, y + 2.0 * s, inner + 16.0 * s, 38.0 * s];
                p.hit(r, Hit::SubAdd);
                self.entry(p, r, "Subtask", "Add", None);
                y += 8.0 * s;
            } else {
                let words = if draft.is_empty() {
                    "Add subtask".to_owned()
                } else {
                    own(draft)
                };
                self.task_adder(p, [x, y, inner], "isle-plus-symbolic", &words, Hit::SubAdd);
            }
            y += STEP * s;
        }
        y + 4.0 * s
    }

    fn task_step(
        &self,
        p: &Painter,
        i: usize,
        sub: &Subtask,
        writable: bool,
        [x, y, inner]: [f64; 3],
    ) {
        let s = p.s;
        let ui = p.ui;
        let r = [x - 12.0 * s, y, inner + 24.0 * s, STEP * s];
        let (check, title) = (Hit::SubCheck(i), Hit::SubTitle(i));
        let lit = writable && [check, title, Hit::SubRemove(i)].iter().any(|h| p.lit(*h));
        if lit {
            let state = nav::State {
                hover: true,
                ..Default::default()
            };
            p.ink().tint(r, r[3] / 2.0, state);
        }
        let d = blocks::TICK * s;
        let mut state = p.state(check);
        state.focus = false;
        p.ink().tick((x + d / 2.0, y + r[3] / 2.0), sub.done, state);
        let words = [x + (WORDS - 4.0) * s, y, inner - (WORDS + 22.0) * s, r[3]];
        let renamed = self.edit == Some(Edit::RenameStep(i)) && self.step_id == sub.id;
        if renamed {
            self.entry(p, words, "Subtask", "Save", None);
        } else {
            let ink = if sub.done { ui.muted } else { ui.text };
            let most = inner - (WORDS + 26.0) * s;
            p.text_mid(&own(&sub.title), &p.f.body, x + WORDS * s, r, ink, most);
        }
        if !writable {
            return;
        }
        let at = [r[0] + 2.0 * s, y, (WORDS + 4.0) * s, r[3]];
        p.hit(at, check);
        let o = 3.0 * s;
        let ring = [x - o, y + (r[3] - d) / 2.0 - o, d + 2.0 * o, d + 2.0 * o];
        p.ring_if(check, ring, ring[3] / 2.0);
        if !renamed {
            p.hit(words, title);
            p.ring_if(title, words, blocks::CHIP_RADIUS * s);
        }
        let bin = [r[0] + r[2] - 34.0 * s, y + 3.0 * s, 28.0 * s, 28.0 * s];
        let remove = Hit::SubRemove(i);
        if lit || p.focus == Some(remove) {
            p.remove_button(bin, remove);
        } else {
            p.hit_hidden(bin, remove);
        }
    }

    /// Files: each opens on a press; those who may change the task put and take them.
    fn task_files(&self, p: &Painter, task: &planner::Task, [x, y, inner]: [f64; 3]) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let writable = self.board.task_writable(task.id);
        let mut y = y;
        let going = self.board.uploads.of(&task.hub).count();
        if !task.attachments.is_empty() || going > 0 {
            let count = match task.attachments.len() {
                0 => String::new(),
                n => n.to_string(),
            };
            y = self.task_section(p, "Files", &count, [x, y, inner]);
        }
        for (i, file) in task.attachments.iter().enumerate() {
            let r = [x - 12.0 * s, y, inner + 24.0 * s, STEP * s];
            let hit = Hit::FileOpen(i);
            let remove = Hit::FileRemove(i);
            p.ink().tint(r, r[3] / 2.0, p.state(hit));
            let icon = if file.mime.starts_with("image/") {
                "isle-image"
            } else {
                "isle-file"
            };
            let at = y + (STEP - 16.0) / 2.0 * s;
            p.icon(icon, x + s, at, 16.0 * s, ui.muted);
            let size = size_words(file.size);
            let sw = p.measure(&size, &p.f.small);
            let right = x + inner - if writable { 26.0 * s } else { 0.0 };
            let room = right - sw - 12.0 * s - x - WORDS * s;
            let words = x + WORDS * s;
            p.text_mid(
                &own(&file.name),
                &p.f.body,
                words,
                r,
                ui.text,
                room.max(40.0 * s),
            );
            p.text_mid(&size, &p.f.small, right - sw, r, ui.muted, sw + 2.0 * s);
            p.hit(r, hit);
            p.ring_if(hit, r, r[3] / 2.0);
            if writable {
                let bin = [r[0] + r[2] - 34.0 * s, y + 3.0 * s, 28.0 * s, 28.0 * s];
                if p.lit(hit) || p.lit(remove) || p.focus == Some(remove) {
                    p.remove_button(bin, remove);
                } else {
                    p.hit_hidden(bin, remove);
                }
            }
            y += STEP * s;
        }
        for one in self.board.uploads.of(&task.hub) {
            y = self.task_upload(p, one, [x, y, inner]);
        }
        if writable && self.board.online {
            self.task_adder(p, [x, y, inner], "isle-paperclip", "Add file", Hit::FileAdd);
            y += STEP * s;
        }
        y + 4.0 * s
    }

    /// The hub did not take what was changed here: said, and what can be done; the y under it.
    fn task_unheard(&self, p: &Painter, id: u32, [x, y, inner]: [f64; 3]) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let words =
            "The server has not confirmed the last change. So far only this computer has it.";
        let mut y = y + p.heeded(words, &p.f.body, x, y, inner, ui.danger) + 8.0 * s;
        let mut left = x;
        let back = self.board.at_hub(id);
        for (label, hit) in [
            ("Send again", Hit::SendAgain),
            ("As on the server", Hit::AsAtHub),
        ] {
            if hit == Hit::AsAtHub && !back {
                continue;
            }
            let label = tr(label);
            let wide = p.measure(&label, &p.f.body) + 28.0 * s;
            if left > x && left + wide > x + inner {
                left = x;
                y += 36.0 * s;
            }
            p.pill_button([left, y, wide, 30.0 * s], "", &label, hit, false);
            left += wide + 8.0 * s;
        }
        y + 30.0 * s
    }

    /// A file on its way: how much of it has gone, or why it did not get there and what to do; the y under it.
    fn task_upload(&self, p: &Painter, one: &Upload, [x, y, inner]: [f64; 3]) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let r = [x - 12.0 * s, y, inner + 24.0 * s, STEP * s];
        let at = y + (STEP - 16.0) / 2.0 * s;
        p.icon("isle-file", x + s, at, 16.0 * s, ui.muted);
        let words = x + WORDS * s;
        let failed = match one.state {
            State::Failed(status) => Some(status),
            _ => None,
        };
        let state = match (one.state, one.percent()) {
            (State::Waiting, _) => tr("Waits its turn"),
            (_, Some(percent)) => format!("{percent}%"),
            (State::Going, None) => tr("Sending\u{2026}"),
            _ => String::new(),
        };
        let sw = p.measure(&state, &p.f.small);
        let right = x + inner - 26.0 * s;
        let room = right - sw - 12.0 * s - words;
        p.text_mid(
            &own(&one.name()),
            &p.f.body,
            words,
            r,
            ui.text,
            room.max(40.0 * s),
        );
        p.text_mid(&state, &p.f.small, right - sw, r, ui.muted, sw + 2.0 * s);
        let stop = Hit::UploadStop(one.number);
        let b = [r[0] + r[2] - 34.0 * s, y + 3.0 * s, 28.0 * s, 28.0 * s];
        p.round_button(b, "isle-close-symbolic", 13.0, ui.muted, stop);
        let mut y = y + STEP * s;
        if let Some(status) = failed {
            let why = crate::uploads::refused(status);
            super::super::spoken::heed(&format!("{}: {}", one.name(), tr(why)));
            y += p.wrapped(why, &p.f.small, words, y, inner - WORDS * s, ui.danger) + 6.0 * s;
            if one.again() {
                let label = tr("Try again");
                let wide = p.measure(&label, &p.f.body) + 28.0 * s;
                let b = [words, y, wide, 30.0 * s];
                p.pill_button(b, "", &label, Hit::UploadAgain(one.number), false);
                y += 36.0 * s;
            }
        } else if one.state == State::Going {
            let wide = right - words;
            let line = [words, y - 3.0 * s, wide, 3.0 * s];
            p.fill(line, 1.5 * s, ui.line);
            let share = one.percent().unwrap_or(100) as f64 / 100.0;
            p.fill(
                [line[0], line[1], wide * share, line[3]],
                1.5 * s,
                ui.accent,
            );
            y += 4.0 * s;
        }
        y
    }

    /// Comments: where the space is shared, or there are some already (an assistant's word).
    fn task_comments(&self, p: &Painter, task: &planner::Task, [x, y, inner]: [f64; 3]) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let id = task.id;
        let shared = self
            .board
            .list(task.list)
            .is_some_and(|l| l.kind == Kind::Board);
        let none = Vec::new();
        let comments = self.board.comments.get(&id).unwrap_or(&none);
        if !shared && comments.is_empty() {
            return y;
        }
        let count = if comments.is_empty() {
            String::new()
        } else {
            comments.len().to_string()
        };
        let mut y = self.task_section(p, "Comments", &count, [x, y, inner]);
        if comments.is_empty() {
            y += p.wrapped("No comments yet", &p.f.body, x, y, inner, ui.muted) + 12.0 * s;
        }
        for (i, comment) in comments.iter().enumerate() {
            let mut when = at_of_ms(comment.created_ms)
                .map(|at| planner::at_words(at, p.now.day, p.lang, p.twelve))
                .unwrap_or_default();
            let who = if comment.by_name.is_empty() {
                self.board.person_name(&comment.by)
            } else {
                comment.by_name.clone()
            };
            let face = [x, y + 2.0 * s, 22.0 * s, 22.0 * s];
            // An assistant wrote it with that account: its name, on a square instead of a face, and whose the account is
            // among the small words, so that it is not taken for the writer.
            let who = match &comment.agent {
                Some(agent) => {
                    p.fill(face, 7.0 * s, ui.raised);
                    let (ax, ay) = (face[0] + 3.0 * s, face[1] + 3.0 * s);
                    p.icon(agent.icon(), ax, ay, 16.0 * s, ui.text);
                    let mark = tr(if agent.ai { "AI" } else { "API key" });
                    let through = tr("through {name}\u{2019}s account").replace("{name}", &who);
                    when = format!("{when} \u{b7} {through}");
                    format!("{} ({mark})", agent.name)
                }
                None => {
                    p.avatar(&who, face);
                    who
                }
            };
            let from = x + 32.0 * s;
            let room = inner - 32.0 * s;
            let line = [from, y, room, 20.0 * s];
            let mine = comment.by == self.board.me.0;
            let most = room - if mine { 30.0 * s } else { 0.0 };
            let used = p.text_mid(&who, &p.f.nav.strong, from, line, ui.text, most * 0.7);
            let at = from + used + 6.0 * s;
            p.text_mid(
                &own(&when),
                &p.f.small,
                at,
                line,
                ui.muted,
                from + most - at,
            );
            if mine {
                let bin = [x + inner - 24.0 * s, y - 4.0 * s, 28.0 * s, 28.0 * s];
                p.remove_button(bin, Hit::CommentRemove(i));
            }
            y += 20.0 * s;
            y += p.wrapped(&own(&comment.text), &p.f.body, from, y, room, ui.text) + 14.0 * s;
        }
        if self.board.task_writable(id) && self.board.online {
            let r = [x, y, inner, 40.0 * s];
            let hit = Hit::CommentAdd;
            p.hit(r, hit);
            if self.edit == Some(Edit::Comment) {
                self.entry(p, r, "Write a comment", "Send", None);
            } else {
                let radius = 20.0 * s;
                p.fill(r, radius, ui.island);
                if high_contrast() {
                    p.stroke(r, radius, ui.stroke);
                }
                p.ink().tint(r, radius, p.state(hit));
                let draft = self.board.comment_drafts.get(&id);
                let ink = if draft.is_some() { ui.text } else { ui.muted };
                let words = draft.map_or_else(|| "Write a comment".into(), |d| own(d));
                p.text_mid(&words, &p.f.body, x + 16.0 * s, r, ink, inner - 32.0 * s);
                p.ring_if(hit, r, radius);
            }
            y += 48.0 * s;
        }
        y
    }

    /// Done and delete at the end.
    fn task_end(&self, p: &Painter, task: &planner::Task, [x, y, inner]: [f64; 3]) -> f64 {
        let s = p.s;
        let h = 36.0 * s;
        let words = if task.done {
            "Mark as not done"
        } else {
            "Mark as done"
        };
        let room = (inner - 8.0 * s) / 2.0;
        let own = p.ink().capsule_width(true, &tr(words));
        let wide = own.max(p.ink().capsule_width(true, &tr("Delete")));
        // Side by side, or one under the other where their words need the whole width.
        let stacked = wide > room;
        let wide = if stacked { inner } else { wide };
        let check = [x, y, wide, h];
        if task.done {
            p.pill_button(check, "isle-check-symbolic", words, Hit::Done, false);
        } else {
            p.main_button(check, "isle-check-symbolic", words, Hit::Done);
        }
        let mut bottom = y + h;
        if self.board.task_writable(task.id) {
            let at = if stacked {
                bottom += h + 8.0 * s;
                [x, y + h + 8.0 * s, wide, h]
            } else {
                [x + wide + 8.0 * s, y, wide, h]
            };
            p.pill_button(at, "isle-trash", "Delete", Hit::Delete, false);
        }
        bottom + 8.0 * s
    }

    /// How wide the open task (or Suggestions) is.
    pub(super) fn panel_width(&self) -> f64 {
        let s = self.scale();
        let w = f64::from(self.size.0);
        let left = match self.menu_width() {
            0.0 => self.edge(),
            wide => wide + 12.0 * s,
        };
        let free = w - self.edge() - left;
        let most = free - (LEAST_MIDDLE + GAP) * s;
        if most < PANEL * s {
            // Over the page.
            return (440.0 * s).min(w - 16.0 * s);
        }
        if self.panels.task != 0 {
            return (f64::from(self.panels.task) * s).min(most);
        }
        (free * 0.33).clamp(PANEL * s, (520.0 * s).min(most))
    }

    /// Whether what is open comes over the page (the window too narrow for both).
    pub(super) fn panel_over(&self) -> bool {
        let s = self.scale();
        let left = match self.menu_width() {
            0.0 => self.edge(),
            wide => wide + 12.0 * s,
        };
        f64::from(self.size.0) - self.edge() - left < (LEAST_MIDDLE + GAP + PANEL) * s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_room_has_a_second_column_only_where_both_are_wide_enough() {
        for s in [1.0, 1.5, 2.0] {
            assert_eq!(
                columns(10.0, 392.0 * s, false, s),
                ([10.0, 392.0 * s], None)
            );
            assert!(columns(10.0, 700.0 * s, true, s).1.is_none());
            for width in [780.0, 1180.0] {
                let ([x, first], second) = columns(48.0 * s, width * s, true, s);
                let [at, wide] = second.unwrap();
                assert!(first >= 380.0 * s && wide >= 320.0 * s);
                assert!(at >= x + first + 32.0 * s);
                assert!((at + wide - x - width * s).abs() < 0.01);
            }
        }
    }
}
