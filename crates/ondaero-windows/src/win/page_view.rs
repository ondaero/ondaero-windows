// SPDX-License-Identifier: GPL-3.0-or-later

//! The Tasks window's page: its name and tools, the lists of tasks in one block, a board's columns, the next seven
//! days and the calendar; at the right in black, what a day holds.

use super::*;
use crate::win::ru::{list_name, own};

/// The page's name, the line under it, its tools, and where its blocks start (from the window's top).
const TITLE: (f64, f64) = (76.0, 38.0);
const SUB: f64 = 116.0;
const TOOLS_AT: f64 = 152.0;
/// A tool's height, and the room to the next line of them; a tab's own room at each side.
const TOOL: f64 = 36.0;
const TOOL_LINE: f64 = 44.0;
const TAB_PAD: f64 = 11.0;
/// Between two blocks, and between the page and what is open beside it.
pub(super) const GAP: f64 = 14.0;
/// A page's blocks run past the window's bottom: only their upper corners are round.
const PAST: f64 = 40.0;
/// In a list's block: its sides, a task's row, a heading over a group, the row that adds.
const SIDE: f64 = 24.0;
const ROW: f64 = 52.0;
const HEADING: f64 = 46.0;
/// The column of times before the circle, and the least width of a block that has it.
const TIME: f64 = 66.0;
const TIMED: f64 = 560.0;
/// From the circle's left to the title's.
const TITLE_AT: f64 = 32.0;
/// The day in black beside the page, and the least the page keeps beside it.
const AGENDA: f64 = 320.0;
const LEAST_BESIDE: f64 = 480.0;
/// A board's column: its name's row, the row that adds, its sides, and the room under its last task.
const COLUMN_HEAD: f64 = 42.0;
const COLUMN_ADD: f64 = 40.0;
const COLUMN_SIDE: f64 = 20.0;
const COLUMN_FOOT: f64 = 12.0;
/// The line that pans a board wider than the window, at its bottom.
const PAN: f64 = 44.0;

/// An event of the person's calendars, for a day's black panel.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// When it starts and ends that day, in minutes; none for a whole day.
    pub start: Option<u32>,
    pub end: Option<u32>,
    pub title: String,
}

/// Where the things of one day go beside each other, each `(top, bottom)`: its place from the left, and how many
/// share the width there.
fn lanes(spans: &[(f64, f64)]) -> Vec<(usize, usize)> {
    let mut order: Vec<usize> = (0..spans.len()).collect();
    order.sort_by(|a, b| spans[*a].0.total_cmp(&spans[*b].0));
    let mut places = vec![(0, 1); spans.len()];
    let mut group: Vec<usize> = Vec::new();
    // The bottom of the last thing in each place, of those that touch.
    let mut ends: Vec<f64> = Vec::new();
    for i in order {
        let (top, bottom) = spans[i];
        if ends.iter().all(|end| *end <= top) {
            for one in group.drain(..) {
                places[one].1 = ends.len();
            }
            ends.clear();
        }
        let free = ends.iter().position(|end| *end <= top);
        let at = free.unwrap_or(ends.len());
        if free.is_some() {
            ends[at] = bottom;
        } else {
            ends.push(bottom);
        }
        places[i].0 = at;
        group.push(i);
    }
    for one in group {
        places[one].1 = ends.len();
    }
    places
}

/// A small thing said of a task: its icon, its words, their ink.
struct Bit {
    icon: Option<&'static str>,
    words: String,
    ink: D2D1_COLOR_F,
}

/// One of a line of tabs: its words, its icon ("" for none), what it does, whether it is chosen.
type Tab = (String, &'static str, Hit, bool);

/// Where the parts of a task's row go, from its block's left and width.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RowPlaces {
    time: Option<f64>,
    check: f64,
    title: f64,
    more: f64,
}

impl RowPlaces {
    fn new(x: f64, width: f64, s: f64) -> Self {
        let timed = width >= TIMED * s;
        let side = if timed { SIDE } else { 16.0 } * s;
        let check = x + side + if timed { TIME * s } else { 0.0 };
        Self {
            time: timed.then_some(x + side),
            check,
            title: check + TITLE_AT * s,
            more: x + width - side + 6.0 * s - 28.0 * s,
        }
    }
}

/// A card's parts in a board's column: how tall its title and what is said of it are.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CardPlaces {
    details: f64,
    height: f64,
}

impl CardPlaces {
    /// `title` tall, `details` tall (0 for none).
    fn new(title: f64, details: f64, s: f64) -> Self {
        let under = 12.0 * s + title;
        let details_at = under + 6.0 * s;
        Self {
            details: details_at,
            height: if details > 0.0 {
                details_at + details
            } else {
                under
            } + 12.0 * s,
        }
    }
}

/// What a column takes: its name, the row that adds, and its cards.
fn column_height(head: f64, cards: impl Iterator<Item = f64>, s: f64) -> f64 {
    head + cards.sum::<f64>() + COLUMN_FOOT * s
}

/// How long something is: "45 min", "1 h 30 min".
fn length_words(minutes: u32) -> String {
    let (h, m) = (minutes / 60, minutes % 60);
    let hours = || format!("{h} {}", tr("h"));
    let rest = || format!("{m} {}", tr("min"));
    match (h, m) {
        (0, _) => rest(),
        (_, 0) => hours(),
        _ => format!("{} {}", hours(), rest()),
    }
}

impl TasksWindow {
    /// The room at the page's sides.
    pub(super) fn edge(&self) -> f64 {
        let wide = if self.narrow() { 20.0 } else { 32.0 };
        wide * self.scale()
    }

    /// The page's blocks: their left and right, clear of the rail and of what is open beside them.
    pub(super) fn middle(&self) -> (f64, f64) {
        let left = match self.menu_width() {
            0.0 => self.edge(),
            wide => wide + 12.0 * self.scale(),
        };
        let mut right = f64::from(self.size.0) - self.edge();
        if self.side_open() && !self.panel_over() {
            right -= self.panel_width() + GAP * self.scale();
        }
        (left, right)
    }

    /// The days whose events the page shows: beside it in black, and in the calendar itself.
    pub fn agenda_days(&self) -> Vec<Day> {
        let today = now().day;
        match self.view {
            View::MyDay => vec![today, today.add(1)],
            View::Calendar => (0..i64::from(self.period.max(1)))
                .map(|i| self.cal_start.add(i))
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn set_agenda(&mut self, days: Vec<(Day, Vec<Event>)>) {
        self.agenda = days;
    }

    /// The calendar's chosen day: today, or the first in sight, until another is pressed.
    pub(super) fn agenda_day(&self, today: Day) -> Day {
        let shown = |day: Day| {
            day >= self.cal_start && day < self.cal_start.add(i64::from(self.period.max(1)))
        };
        let (own, first) = if self.period == MONTH {
            (self.month_has(today), self.cal_month())
        } else {
            (shown(today), self.cal_start)
        };
        self.cal_day
            .filter(|day| shown(*day))
            .unwrap_or(if own { today } else { first })
    }

    /// Whether a day is of the month shown, not one of the days around it.
    pub(super) fn month_has(&self, day: Day) -> bool {
        let month = self.cal_month();
        (day.year, day.month) == (month.year, month.month)
    }

    /// The hub out of reach, and how much waits for it: a bar over the page, as on the site. How much of the page it
    /// takes.
    fn draw_cut_off(&self, p: &Painter, x: f64, y: f64, width: f64) -> f64 {
        let p = &p.on_island();
        let (s, ui) = (p.s, p.ui);
        let words = self.cut_off_words();
        let left = x + 42.0 * s;
        let most = (width - 60.0 * s).max(60.0 * s);
        let high = (p.wrapped_height(&words, &p.f.body, most) + 24.0 * s).max(44.0 * s);
        let r = [x, y, width, high];
        p.ink().black(r);
        if high_contrast() {
            p.stroke(r, blocks::ISLAND_RADIUS * s, ui.line);
        }
        let middle = y + (high - 16.0 * s) / 2.0;
        p.icon(
            "isle-wifi-off-symbolic",
            x + 16.0 * s,
            middle,
            16.0 * s,
            ui.danger,
        );
        p.wrapped(&words, &p.f.body, left, y + 12.0 * s, most, ui.text);
        high + 12.0 * s
    }

    pub(super) fn draw_middle(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let (x, right) = self.middle();
        let h = f64::from(self.size.1);
        // The head and the tools go over what is open beside the page.
        let full = (f64::from(self.size.0) - self.edge() - x).max(80.0 * s);
        let width = (right - x).max(80.0 * s);
        let title = self.view_name();
        let sub = self.page_sub(p, &title);
        let end = self.draw_head_tools(p, x, full);
        let most = (end - x - 16.0 * s).max(60.0 * s);
        match self.view {
            View::List(id) => self.draw_head(p, id, x, &title, &sub, most),
            _ => {
                let line = [x, TITLE.0 * s, most, TITLE.1 * s];
                p.text_mid(&title, &p.f.nav.page, x, line, ui.text, most);
                p.text(&sub, &p.f.body, x, SUB * s, ui.muted, most);
            }
        }
        let mut top = TOOLS_AT * s;
        // While nothing has come from it yet, the page's block is about that alone.
        if self.cut_off_long() && !self.waiting() {
            top += self.draw_cut_off(p, x, top, full);
        }
        top += self.draw_time_bar(p, x, top, full);
        if self.view == View::MyDay && !self.waiting() {
            top += self.draw_routine_bar(p, x, top, full);
        }
        top = self.draw_tools(p, x, top, full) + 4.0 * s;
        self.block_top.set(top);
        self.strip.set(BoardStrip::default());
        // While several tasks are picked, their bar stands under the page.
        let h = h - self.pick_room(p, x, width);
        match self.view {
            // Nothing has come yet: nothing to say of any day.
            _ if self.waiting() => {
                p.ink().block([x, top, width, h - top + PAST * s]);
                self.draw_waiting(p, [x, top, width]);
            }
            View::MyDay | View::All | View::Hot | View::Custom(_) => {
                self.draw_list_page(p, [x, top, width, h - top]);
            }
            View::List(id) => match self.look(id) {
                BoardLook::Columns => self.draw_board(p, id, [x, top, width, h - top]),
                BoardLook::Calendar => {
                    self.draw_calendar(p, [x, top, width, h - top], Some(id), false);
                }
                BoardLook::Rows => self.draw_list_page(p, [x, top, width, h - top]),
            },
            View::Next7 => self.draw_week(p, [x, top, width, h - top]),
            View::Calendar => {
                let mut wide = width;
                let beside = !self.side_open() && width >= (AGENDA + GAP + 560.0) * s;
                if beside {
                    wide -= (AGENDA + GAP) * s;
                    let r = [x + wide + GAP * s, top, AGENDA * s, h - top + PAST * s];
                    let day = self.agenda_day(p.now.day);
                    self.draw_agenda(p, r, &[(day, day_name(day, p))]);
                }
                self.draw_calendar(p, [x, top, wide, h - top], None, beside);
            }
        }
        self.draw_picks(p, x, width);
    }

    /// The line under the page's name.
    fn page_sub(&self, p: &Painter, title: &str) -> String {
        match self.view {
            View::MyDay => sentence(&planner::long_date(p.now.day, p.lang)),
            View::Calendar if self.period == MONTH => {
                planner::month_title(self.cal_month(), p.lang)
            }
            View::Calendar => {
                let last = self.cal_start.add(i64::from(self.period.max(1)) - 1);
                planner::months_title(self.cal_start, last, p.lang)
            }
            View::Next7 => {
                let today = p.now.day;
                let to = today.add(6);
                format!(
                    "{} \u{2013} {}",
                    planner::short_date(today, p.lang),
                    planner::short_date(to, p.lang)
                )
            }
            View::List(id) => match self.board.list(id).map(|l| l.kind) {
                Some(Kind::Board) => {
                    let space = self
                        .board
                        .list(id)
                        .map(|l| self.board.space_name(&l.space))
                        .unwrap_or_default();
                    let people = format!("{} {}", tr("People:"), self.people(id).len());
                    if list_name(&space) == title || space.is_empty() {
                        people
                    } else {
                        format!("{space}, {}", people.to_lowercase())
                    }
                }
                _ => tr("My lists"),
            },
            View::All if self.mine() => tr("From every list you can see"),
            View::All if self.left_out() > 0 => tr("From the lists you chose"),
            View::All => tr("From every list you can see"),
            View::Hot => tr("What to do first"),
            View::Custom(id) => match self.saved_view(id) {
                Some(view) => {
                    let words = self.choice_words(view);
                    if super::super::ru::bare(&words) == view.name {
                        String::new()
                    } else {
                        words
                    }
                }
                None => tr("Views"),
            },
        }
    }

    /// What is at the right of the page's name: who is in the list, and the rest of what is done with the page. Its
    /// left end.
    fn draw_head_tools(&self, p: &Painter, x: f64, width: f64) -> f64 {
        let s = p.s;
        let y = (TITLE.0 + 12.0) * s;
        let mut right = x + width;
        let least = x + 180.0 * s;
        let mut round = |icon: &'static str, hit: Hit| {
            right -= TOOL * s;
            p.button_icon([right, y, TOOL * s, TOOL * s], icon, hit);
            right -= 4.0 * s;
            right
        };
        let mut right = round("isle-more", Hit::Gear);
        let capsule = |right: f64, words: &str, icon: &'static str, hit: Hit, on: bool| {
            let whole = p.ink().capsule_width(true, &tr(words));
            let worded = right - whole - least >= 0.0;
            let wide = if worded { whole } else { TOOL * s };
            let r = [right - wide, y, wide, TOOL * s];
            p.pill_button(r, icon, if worded { words } else { "" }, hit, on);
            r[0] - 8.0 * s
        };
        match self.view {
            View::MyDay => {
                if self.board.may_order(View::MyDay) {
                    let on = self.board.by_hand(View::MyDay);
                    right = capsule(right, "Own order", "isle-order", Hit::OwnOrder, on);
                }
                let on = self.side == Side::Suggestions;
                right = capsule(
                    right,
                    "Suggestions",
                    "isle-sparkle-symbolic",
                    Hit::Suggest,
                    on,
                );
                if let Some(words) = self.time_today() {
                    let hit = Hit::Time(super::time_view::Press::Open);
                    right = capsule(right, &words, "isle-timer-symbolic", hit, false);
                }
            }
            View::List(id) => {
                let Some(list) = self.board.list(id).filter(|l| l.kind == Kind::Board) else {
                    return right;
                };
                if self.board_capable()
                    && self.board.teams()
                    && self.board.role(&list.space) == "owner"
                {
                    right = capsule(right, "Invite", "isle-invite", Hit::InviteBoard(id), false);
                }
                right -= TOOL * s;
                let r = [right, y, TOOL * s, TOOL * s];
                p.button_icon(r, "isle-people", Hit::BoardTeam(id));
                right -= 4.0 * s;
                right = self.draw_people_filter(p, id, right, y, least);
            }
            _ => {}
        }
        right
    }

    /// The people of a shared list as circles: a press shows only what is theirs, another shows all again. Who does
    /// not fit is a page away.
    fn draw_people_filter(&self, p: &Painter, id: u32, right: f64, y: f64, least: f64) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let mut all: Vec<(usize, String)> = vec![(usize::MAX, String::new())];
        for (i, m) in self.people(id).into_iter().enumerate() {
            if m.role != "viewer" {
                all.push((i, m.name.clone()));
            }
        }
        let step = 30.0 * s;
        let room = (((right - least) / step).floor().max(0.0) as usize).min(7);
        if room < 2 || all.len() < 2 {
            return right;
        }
        let paged = all.len() > room;
        let per = if paged { room - 1 } else { room };
        let last = (all.len() - 1) / per;
        let page = self.pages[0].min(last);
        let shown: Vec<_> = all.into_iter().skip(page * per).take(per).collect();
        let mut x = right - (shown.len() + usize::from(paged)) as f64 * step;
        let from = x;
        let d = 24.0 * s;
        for (i, name) in &shown {
            let hit = Hit::PersonFilter(*i);
            let r = [x + 3.0 * s, y + (TOOL * s - d) / 2.0, d, d];
            let on = match self.assignee.as_deref() {
                Some("") => *i == usize::MAX,
                Some(who) => self.people(id).get(*i).is_some_and(|m| m.person == who),
                None => false,
            };
            if *i == usize::MAX {
                if on {
                    p.fill(r, d / 2.0, ui.solid);
                } else {
                    p.stroke(r, d / 2.0, ui.muted);
                }
                let ink = if on { ui.on_solid } else { ui.muted };
                p.icon("isle-user", r[0] + 5.0 * s, r[1] + 5.0 * s, 14.0 * s, ink);
            } else {
                p.avatar(name, r);
            }
            // Theirs alone in sight: a ring off the circle.
            if on || p.lit(hit) {
                let o = 3.0 * s;
                let ring = [r[0] - o, r[1] - o, d + 2.0 * o, d + 2.0 * o];
                let ink = if on { ui.text } else { ui.muted };
                p.stroke_width(ring, ring[3] / 2.0, ink, if on { 2.0 * s } else { s });
            }
            p.hit([x, y, step, TOOL * s], hit);
            p.ring_if(hit, [x, y + 3.0 * s, step, step], step / 2.0);
            x += step;
        }
        if paged {
            let next = if page < last { page + 1 } else { 0 };
            let r = [x, y + 3.0 * s, step, step];
            p.button_icon(r, "isle-chevron-right-symbolic", Hit::Browse(false, next));
        }
        from - 8.0 * s
    }

    /// The page's ways of being shown at the left, its filters and what it takes at the right; where they end.
    fn draw_tools(&self, p: &Painter, x: f64, top: f64, width: f64) -> f64 {
        let s = p.s;
        let tabs = self.page_tabs();
        let mut tools = self.page_tools();
        // In a space's scope, where a new task goes is chosen under them.
        let adding = self.scoped() && self.scope.as_ref().is_some_and(|id| !id.is_empty());
        let bar = !tabs.is_empty() || !tools.is_empty();
        if !bar && !adding {
            return top;
        }
        let gap = 8.0 * s;
        let wide = |(words, icon, ..): &Tab| {
            if words.is_empty() {
                TOOL * s
            } else {
                p.ink().capsule_width(!icon.is_empty(), words).min(width)
            }
        };
        let long = |tools: &[Tab]| tools.iter().map(|t| wide(t) + gap).sum::<f64>() - gap;
        let named = self.tabs_width(p, &tabs, true);
        let iconic = !tabs.is_empty() && tabs.iter().all(|t| !t.1.is_empty());
        let bare = self.tabs_width(p, &tabs, false);
        let mut y = top;
        let mut worded = true;
        let mut left = named;
        // Short of room, the tools with an icon drop their words, the last first; then the tabs do.
        if named + 24.0 * s + long(&tools) > width {
            for i in (0..tools.len()).rev() {
                if named + 24.0 * s + long(&tools) <= width {
                    break;
                }
                if !tools[i].1.is_empty() && !tools[i].3 {
                    tools[i].0.clear();
                }
            }
            if iconic && named + 24.0 * s + long(&tools) > width {
                worded = false;
                left = bare;
            }
        }
        let apart = !tabs.is_empty() && left + 24.0 * s + long(&tools) > width;
        if !tabs.is_empty() {
            let room = if apart || tools.is_empty() {
                width
            } else {
                width - long(&tools) - 24.0 * s
            };
            self.draw_tabs(p, [x, y, room], &tabs, false, worded);
        }
        if apart {
            y += TOOL_LINE * s;
        }
        let mut tx = if apart {
            x
        } else {
            (x + width - long(&tools)).max(x)
        };
        for tool in &tools {
            let w = wide(tool);
            if tx > x && tx + w > x + width + 0.5 {
                tx = x;
                y += TOOL_LINE * s;
            }
            p.pill_button([tx, y, w, TOOL * s], tool.1, &tool.0, tool.2, tool.3);
            tx += w + gap;
        }
        if bar {
            y += TOOL_LINE * s;
        }
        if adding {
            let current = self.capture_list();
            let options: Vec<Tab> = self
                .destinations()
                .into_iter()
                .map(|l| {
                    let on = Some(l.id) == current;
                    (l.name.clone(), "", Hit::Destination(l.id), on)
                })
                .collect();
            let label = tr(if options.is_empty() {
                "No writable boards"
            } else {
                "Add to"
            });
            let line = [x, y, width, TOOL * s];
            let used = p.text_mid(&label, &p.f.body, x, line, p.ui.muted, width) + 18.0 * s;
            if !options.is_empty() {
                self.draw_tabs(p, [x + used, y, width - used], &options, true, true);
            }
            y += TOOL_LINE * s;
        }
        y + 8.0 * s
    }

    fn page_tabs(&self) -> Vec<Tab> {
        match self.view {
            View::List(id) => {
                let look = self.look(id);
                [
                    (BoardLook::Rows, "List", "isle-list"),
                    (BoardLook::Columns, "Board", "isle-board"),
                    (BoardLook::Calendar, "Calendar", "isle-calendar"),
                ]
                .into_iter()
                .map(|(l, words, icon)| (tr(words), icon, Hit::Look(l), look == l))
                .collect()
            }
            View::Calendar => PERIODS
                .into_iter()
                .map(|(n, words)| (tr(words), "", Hit::CalPeriod(n), self.period == n))
                .collect(),
            View::All | View::Next7 => {
                let spaces = self.board.shared_spaces();
                if (spaces.is_empty() && self.scope.is_none()) || self.mine() {
                    return Vec::new();
                }
                let own = self.scope.as_deref() == Some("");
                let mut tabs = vec![
                    (tr("Everything"), "", Hit::Scope(0), self.scope.is_none()),
                    (tr("My lists"), "", Hit::Scope(1), own),
                ];
                for (i, space) in spaces.iter().enumerate() {
                    // All tasks has nothing of a space that is left out of it.
                    if self.view == View::All
                        && (self.board.space_hidden(&space.id)
                            || !self.board.space_in_all(&space.id))
                    {
                        continue;
                    }
                    let on = self.scope.as_ref() == Some(&space.id);
                    tabs.push((space.name.clone(), "", Hit::Scope(i + 2), on));
                }
                tabs
            }
            _ => Vec::new(),
        }
    }

    fn page_tools(&self) -> Vec<Tab> {
        let mut tools: Vec<Tab> = Vec::new();
        // What a view of one's own holds stays as it was saved.
        if matches!(self.view, View::Custom(_)) {
            return tools;
        }
        let filtered = self.filtered();
        let theirs = self.assignee.is_some() && !self.mine();
        let moves = |tools: &mut Vec<Tab>| {
            tools.push((tr("Today"), "", Hit::CalToday, false));
            let (back, on) = ("isle-chevron-left-symbolic", "isle-chevron-right-symbolic");
            tools.push((String::new(), back, Hit::CalStep(false), false));
            tools.push((String::new(), on, Hit::CalStep(true), false));
        };
        if self.view != View::MyDay
            && (theirs || filtered || (self.scoped() && self.scope.is_some()))
        {
            tools.push((tr("Reset filters"), "", Hit::ResetFilters, false));
        }
        if self.may_save_view() {
            // A bare plus would read as a new task.
            tools.push((tr("Save as a view"), "", Hit::CreateView, false));
        }
        match self.view {
            View::MyDay => return tools,
            View::Calendar => {
                moves(&mut tools);
                tools.push((tr("Add"), "isle-plus-symbolic", Hit::CalAdd, false));
                return tools;
            }
            View::List(id) => {
                let look = self.look(id);
                if look == BoardLook::Calendar {
                    let name = PERIODS.iter().find(|(n, _)| *n == self.period);
                    let name = tr(name.map_or("Days shown", |(_, name)| name));
                    tools.push((name, "isle-calendar", Hit::PeriodButton, false));
                    moves(&mut tools);
                }
                if look == BoardLook::Columns && self.board.columns_editable(id) {
                    let bare = self.board.list(id).is_some_and(|l| l.columns.is_empty());
                    let plus = "isle-plus-symbolic";
                    tools.push(if bare {
                        (tr("Set up columns"), plus, Hit::MakeBoard, false)
                    } else {
                        let on = self.edit == Some(Edit::Column);
                        (tr("Add column"), plus, Hit::AddColumn, on)
                    });
                }
                if look == BoardLook::Rows && self.board.groupings(id).len() > 1 {
                    let by = self.grouping();
                    let name = match by {
                        GroupBy::Due => tr("Groups"),
                        _ => format!(
                            "{}: {}",
                            tr("Groups"),
                            grouping_name(by, false).to_lowercase()
                        ),
                    };
                    let on = by != GroupBy::Due;
                    tools.push((name, "isle-group", Hit::GroupButton, on));
                }
                if look != BoardLook::Calendar && self.board.may_order(View::List(id)) {
                    let sort = self.board.sort_of(View::List(id));
                    let words = if self.board.may_sort_by_priority(View::List(id)) {
                        super::sort_name(sort)
                    } else {
                        "Own order"
                    };
                    let on = sort != planner::Sort::Due;
                    tools.push((tr(words), "isle-order", Hit::OwnOrder, on));
                }
            }
            View::All => {
                let out = self.left_out();
                if out > 0 {
                    let words = format!("{} {out}", tr("Not shown:"));
                    tools.push((words, "isle-list-x", Hit::InAllMenu, false));
                }
                for (pc, label, icon, tag) in [
                    (true, "PC only", "isle-laptop-symbolic", "ondaero-pc"),
                    (
                        false,
                        "Phone only",
                        "isle-smartphone-symbolic",
                        "ondaero-phone",
                    ),
                ] {
                    let on = self.tag.as_deref() == Some(tag);
                    tools.push((tr(label), icon, Hit::DeviceFilter(pc), on));
                }
            }
            _ => {}
        }
        let state = (self.filter != Filter::Everything).then(|| filter_name(&self.filter));
        let parts = [
            state,
            self.more.priority.map(priority_filter),
            self.more.hot.then(|| tr("Hot")),
            self.tag.as_deref().map(tag_label),
        ];
        let name = match parts.into_iter().flatten().collect::<Vec<_>>() {
            none if none.is_empty() => filter_name(&Filter::Everything),
            some => some.join(" \u{B7} "),
        };
        tools.push((name, "isle-filter", Hit::FilterButton, filtered));
        tools
    }

    fn tab_width(&self, p: &Painter, (words, icon, ..): &Tab, worded: bool) -> f64 {
        let s = p.s;
        let icon = if icon.is_empty() { 0.0 } else { 16.0 * s };
        let words = if worded || icon == 0.0 {
            // As wide as when it is chosen: choosing one moves none of the others.
            p.measure(words, &p.f.nav.strong) + if icon > 0.0 { 7.0 * s } else { 0.0 }
        } else {
            0.0
        };
        icon + words + 2.0 * TAB_PAD * s
    }

    fn tabs_width(&self, p: &Painter, tabs: &[Tab], worded: bool) -> f64 {
        let all: f64 = tabs.iter().map(|t| self.tab_width(p, t, worded)).sum();
        (all - 2.0 * TAB_PAD * p.s).max(0.0)
    }

    /// Words in a line, the chosen one's in full ink. What does not fit is a page away. `destination`: whose page.
    fn draw_tabs(
        &self,
        p: &Painter,
        [x, y, width]: [f64; 3],
        tabs: &[Tab],
        destination: bool,
        worded: bool,
    ) {
        let (s, ui) = (p.s, p.ui);
        let ink = p.ink();
        let h = TOOL * s;
        let whole = self.tabs_width(p, tabs, worded) <= width + 0.5;
        // Pages of as many as fit between the two arrows.
        let room = width - 72.0 * s;
        let mut pages: Vec<Vec<&Tab>> = vec![Vec::new()];
        let mut used = 0.0;
        for tab in tabs {
            let wide = self.tab_width(p, tab, worded);
            if !whole && used + wide > room && pages.last().is_some_and(|page| !page.is_empty()) {
                pages.push(Vec::new());
                used = 0.0;
            }
            used += wide;
            if let Some(page) = pages.last_mut() {
                page.push(tab);
            }
        }
        let last = pages.len() - 1;
        let page = self.pages[usize::from(destination)].min(last);
        let mut tx = x - TAB_PAD * s;
        if last > 0 {
            for (at, icon, to) in [
                (
                    x - 8.0 * s,
                    "isle-chevron-left-symbolic",
                    page.checked_sub(1),
                ),
                (
                    x + width - h,
                    "isle-chevron-right-symbolic",
                    (page < last).then_some(page + 1),
                ),
            ] {
                if let Some(to) = to {
                    p.button_icon([at, y, h, h], icon, Hit::Browse(destination, to));
                }
            }
            tx = x + 28.0 * s;
        }
        for tab in &pages[page] {
            let (words, icon, hit, on) = *tab;
            let wide = self
                .tab_width(p, tab, worded)
                .min(x + width + TAB_PAD * s - tx);
            let r = [tx, y, wide, h];
            let state = p.state(*hit);
            ink.tint(r, h / 2.0, state);
            let tone = if *on { ui.text } else { ui.muted };
            let mut at = tx + TAB_PAD * s;
            if !icon.is_empty() {
                let mark = if *on { ui.accent } else { tone };
                p.icon(icon, at, y + (h - 16.0 * s) / 2.0, 16.0 * s, mark);
                at += 23.0 * s;
            }
            if worded || icon.is_empty() {
                let font = if *on { &p.f.nav.strong } else { &p.f.body };
                p.text_mid(words, font, at, r, tone, tx + wide - 6.0 * s - at);
            }
            p.hit(r, *hit);
            p.ring_if(*hit, r, h / 2.0);
            tx += wide;
        }
    }

    /// A list's name and the line under it: its name pressed to rename it there, its workspace's (by the owner) for
    /// that one's.
    fn draw_head(&self, p: &Painter, id: u32, x: f64, title: &str, sub: &str, most: f64) {
        let s = p.s;
        let ui = p.ui;
        if self.edit == Some(Edit::HeadName(id)) {
            let r = [x, TITLE.0 * s, most.min(460.0 * s), 40.0 * s];
            self.entry(p, r, "List name", "Save", Some(Hit::HeadName(id)));
            return;
        }
        let renamable = self.board.list_renamable(id);
        let room = if renamable { most - 34.0 * s } else { most };
        let line = [x, TITLE.0 * s, most, TITLE.1 * s];
        let hit = Hit::HeadName(id);
        let used = p.measure(title, &p.f.nav.page).min(room);
        if renamable {
            let r = [x - 10.0 * s, line[1], used + 48.0 * s, TITLE.1 * s];
            p.ink().tint(r, blocks::FIELD_RADIUS * s, p.state(hit));
            // The pencil says that the name can be pressed, once the pointer is there.
            if p.lit(hit) || p.focus == Some(hit) {
                let at = line[1] + (TITLE.1 - 16.0) / 2.0 * s;
                p.icon("isle-pencil", x + used + 12.0 * s, at, 16.0 * s, ui.muted);
            }
            p.hit(r, hit);
            p.ring_if(hit, r, blocks::FIELD_RADIUS * s);
        }
        p.text_mid(title, &p.f.nav.page, x, line, ui.text, room);
        let y = SUB * s;
        let space = self
            .board
            .list(id)
            .map(|l| self.board.space_name(&l.space))
            .unwrap_or_default();
        let hit = Hit::HeadSpace(id);
        match sub.strip_prefix(&space) {
            Some(rest) if !space.is_empty() && self.space_renamable(id).is_some() => {
                let wide = p.measure(&space, &p.f.body).min(most * 0.6);
                let r = [x - 8.0 * s, y - 2.0 * s, wide + 14.0 * s, 24.0 * s];
                p.ink().tint(r, blocks::CHIP_RADIUS * s, p.state(hit));
                let ink = if p.lit(hit) { ui.text } else { ui.muted };
                p.text(&space, &p.f.body, x, y, ink, wide + s);
                p.hit(r, hit);
                p.ring_if(hit, r, blocks::CHIP_RADIUS * s);
                let after = x + wide;
                p.text(rest, &p.f.body, after, y, ui.muted, most - wide);
            }
            _ => {
                p.text(sub, &p.f.body, x, y, ui.muted, most);
            }
        }
    }

    /// My day, All tasks, a view and a list: the field that adds, then the tasks, in one block; beside My day, in
    /// black, what the day holds.
    fn draw_list_page(&self, p: &Painter, [x, top, width, height]: [f64; 4]) {
        let s = p.s;
        let ui = p.ui;
        let mut width = width;
        if self.view == View::MyDay
            && !self.side_open()
            && width >= (LEAST_BESIDE + GAP + AGENDA) * s
        {
            width -= (AGENDA + GAP) * s;
            let r = [x + width + GAP * s, top, AGENDA * s, height + PAST * s];
            let today = p.now.day;
            let next = today.add(1);
            let mut days = vec![(today, tr("Schedule"))];
            if self.events_of(next).is_some_and(|e| !e.is_empty()) {
                days.push((next, tr("Tomorrow")));
            }
            self.draw_agenda(p, r, &days);
        }
        p.ink().block([x, top, width, height + PAST * s]);
        let places = RowPlaces::new(x, width, s);
        let mut y = top + 8.0 * s;
        // A list one may only look at has no field to add in, and says why.
        let closed = matches!(self.view, View::List(id) if !self.board.writable(id));
        if closed {
            p.icon("isle-lock", places.check, y + 13.0 * s, 16.0 * s, ui.muted);
            let words =
                "You can look at this list but not change it. Ask its owner for the right to edit.";
            let wide = x + width - 24.0 * s - places.title;
            y += p.wrapped(words, &p.f.body, places.title, y + 11.0 * s, wide, ui.muted) + 18.0 * s;
        } else if self.may_add_here() {
            y += self.draw_quick(p, [x, y, width, ROW * s], &places);
        }
        let bottom = top + height;
        p.clip([x, y, width, (bottom - y).max(0.0)]);
        let used = self.draw_grouped(p, [x, y - self.scroll, width], places);
        p.unclip();
        self.most_scroll
            .set((used - (bottom - y) + 16.0 * s).max(0.0));
    }

    /// What is added on the page of hot tasks is hot: no field where the list it goes to can't have such.
    pub(super) fn may_add_here(&self) -> bool {
        self.view != View::Hot
            || (self.capture_list()).is_some_and(|list| self.board.may_heat_in(list))
    }

    /// Signed in, and nothing has come from the hub yet: that, instead of saying that there are no tasks, and where
    /// the connection is looked after. There is no list yet to add a task to.
    fn draw_waiting(&self, p: &Painter, [x, top, width]: [f64; 3]) {
        let s = p.s;
        let line = "Your tasks show here once this computer reaches it.";
        let used = self.empty(p, [x, top, width], "Waiting for the hub\u{2026}", line);
        let wide = p.ink().capsule_width(true, "Devices");
        let at = top + used - 26.0 * s;
        let r = [x + (width - wide) / 2.0, at, wide, TOOL * s];
        p.pill_button(r, "isle-devices", "Devices", Hit::ConnectHub, false);
        self.most_scroll.set(0.0);
    }

    /// The field that adds a task, the block's first row; the height used.
    fn draw_quick(&self, p: &Painter, r: [f64; 4], places: &RowPlaces) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let hint = "What needs doing?";
        if self.edit == Some(Edit::Quick) {
            p.hit(r, Hit::Quick);
            let field = [r[0] + 14.0 * s, r[1] + 6.0 * s, r[2] - 28.0 * s, 40.0 * s];
            let hint = match self.view {
                View::MyDay => hint,
                View::Hot => "What cannot wait?",
                _ => "Add a task \u{b7} tomorrow 09:30 #work @pc",
            };
            self.entry(p, field, hint, "Add", None);
            // What is wrong with what is typed goes on its own line under the field.
            if let Some((Edit::Quick, words)) = self.error
                && !self.text.is_empty()
            {
                p.wrong(words, [field[0], field[1] + field[3], field[2], WRONG * s]);
                return r[3] + WRONG * s;
            }
            return r[3];
        }
        let hit = Hit::Quick;
        let lit = [
            r[0] + 8.0 * s,
            r[1] + 2.0 * s,
            r[2] - 16.0 * s,
            r[3] - 4.0 * s,
        ];
        p.ink().tint(lit, blocks::DRAG_RADIUS * s, p.state(hit));
        let from = places.time.unwrap_or(places.check);
        p.icon(
            "isle-plus-symbolic",
            from,
            r[1] + (r[3] - 18.0 * s) / 2.0,
            18.0 * s,
            ui.muted,
        );
        let draft = self.draft(Edit::Quick);
        let (words, ink) = if draft.is_empty() {
            (hint.to_owned(), ui.muted)
        } else {
            (own(draft), ui.text)
        };
        let mut end = r[0] + r[2] - SIDE * s;
        if self.view == View::MyDay && places.time.is_some() {
            let today = tr("Today");
            end -= p.measure(&today, &p.f.body);
            p.text_mid(&today, &p.f.body, end, r, ui.muted, 200.0 * s);
            end -= 22.0 * s;
            p.icon(
                "isle-calendar",
                end,
                r[1] + (r[3] - 15.0 * s) / 2.0,
                15.0 * s,
                ui.muted,
            );
        }
        let at = from + 30.0 * s;
        p.text_mid(&words, &p.f.body, at, r, ink, end - at - 12.0 * s);
        p.hit(r, hit);
        p.ring_if(hit, lit, blocks::DRAG_RADIUS * s);
        r[3]
    }

    /// A group's name over its rows, with how many they are.
    fn group_heading(
        &self,
        p: &Painter,
        words: &str,
        count: usize,
        at: [f64; 3],
        ink: D2D1_COLOR_F,
    ) {
        let s = p.s;
        let line = [at[0], at[1] + 18.0 * s, at[2], 20.0 * s];
        let used = p.text_mid(words, &p.f.nav.strong, at[0], line, ink, at[2] - 40.0 * s);
        if count > 0 {
            let quiet = if ink == p.ui.danger { ink } else { p.ui.muted };
            let count = count.to_string();
            let x = at[0] + used + 6.0 * s;
            p.text_mid(&count, &p.f.body, x, line, quiet, 60.0 * s);
        }
    }

    /// The tasks in groups by date; the height used.
    fn draw_grouped(&self, p: &Painter, at: [f64; 3], places: RowPlaces) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let [x, top, width] = at;
        let today = p.now.day;
        let mut tasks = self.board.tasks_for_filter(self.view, today, &self.filter);
        tasks.retain(|t| self.matches_scope(t));
        let mut y = top;
        let from = places.time.unwrap_or(places.check);
        let inner = x + width - SIDE * s - from;
        let (late, due) = if self.view == View::MyDay && self.side != Side::Suggestions {
            self.board.due_unpicked(today)
        } else {
            (0, 0)
        };
        // What is due but not picked: said here, or an empty day reads as a free one.
        if late + due > 0 {
            let r = [from, y, inner, 44.0 * s];
            let bw = p.ink().capsule_width(false, &tr("Show"));
            let end = from + inner - bw;
            let mut at = from;
            // Only what is overdue is red: being due today is no trouble yet.
            for (count, words, ink) in [
                (due, "Also due today:", ui.muted),
                (late, "Overdue tasks:", ui.danger),
            ] {
                if count > 0 {
                    let words = format!("{} {count}", tr(words));
                    at += p.text_mid(&words, &p.f.body, at, r, ink, end - at) + 20.0 * s;
                }
            }
            let b = [end, y + 5.0 * s, bw, 34.0 * s];
            p.pill_button(b, "", "Show", Hit::Suggest, false);
            y += r[3];
        }
        if tasks.is_empty() {
            let (head, line) = self.empty_words(late + due > 0, today);
            return y - top + self.empty(p, [x, y, width], head, line);
        }
        let by = self.grouping();
        if let View::List(list) = self.view
            && by != GroupBy::Due
        {
            let whole = self.filter == Filter::Completed;
            let (done, open): (Vec<_>, Vec<_>) = tasks.into_iter().partition(|t| t.done && !whole);
            let parts = self.board.parts(&open, by).into_iter().map(|part| {
                let zone = match by {
                    GroupBy::Column => Zone::Column(part.key.0),
                    _ => Zone::Group,
                };
                (self.part_title(list, by, &part.key), part.tasks, Some(zone))
            });
            let done = (!done.is_empty()).then(|| (tr("Completed"), done, None));
            for (name, tasks, zone) in parts.chain(done) {
                let start = y;
                self.group_heading(p, &name, tasks.len(), [from, y, inner], ui.text);
                y += HEADING * s;
                y += self.rows(p, &tasks, [x, y, width], places, true);
                if let Some(zone) = zone {
                    self.zone(p, [x, start, width, y - start], zone);
                }
            }
            return y - top;
        }
        if self.board.sort_of(self.view) != planner::Sort::Due {
            // In the order made by hand or by priority, dates do not part them.
            let used = self.rows(p, &tasks, [x, y, width], places, true);
            self.zone(p, [x, y - 10.0 * s, width, used + 28.0 * s], Zone::Order);
            return y + used - top;
        }
        let (done, open): (Vec<_>, Vec<_>) = tasks.into_iter().partition(|t| t.done);
        let groups = self.board.groups(&open, today);
        let mut shown: Vec<(&str, Vec<&planner::Task>, Option<Zone>)> = Vec::new();
        let ids = |ids: &[u32]| -> Vec<&planner::Task> {
            ids.iter().filter_map(|id| self.board.task(*id)).collect()
        };
        if self.view == View::Hot {
            // One after another: what comes first is what matters most.
            y += self.rows(p, &open, [x, y, width], places, true);
        } else if self.view == View::MyDay {
            // Picked for today: when each is due matters only once it is past.
            shown.push(("Overdue", ids(&groups[0]), Some(Zone::Overdue)));
            shown.push(("Today", ids(&groups[1..].concat()), Some(Zone::Day(today))));
        } else {
            for (group, (name, zone)) in groups.iter().zip([
                ("Overdue", Zone::Overdue),
                ("Today", Zone::Day(today)),
                ("Tomorrow", Zone::Day(today.add(1))),
                ("Upcoming", Zone::Later),
                ("No date", Zone::NoDate),
            ]) {
                shown.push((name, ids(group), Some(zone)));
            }
        }
        shown.push(("Completed", done, None));
        for (name, tasks, zone) in shown.iter().filter(|(_, tasks, _)| !tasks.is_empty()) {
            let start = y;
            let overdue = *zone == Some(Zone::Overdue);
            let ink = if overdue { ui.danger } else { ui.text };
            self.group_heading(p, name, tasks.len(), [from, y, inner], ink);
            y += HEADING * s;
            let dated = matches!(zone, Some(Zone::Overdue | Zone::Later));
            y += self.rows(p, tasks, [x, y, width], places, dated);
            if let Some(zone) = zone {
                self.zone(p, [x, start, width, y - start], *zone);
            }
        }
        y - top
    }

    fn part_title(&self, list: u32, by: GroupBy, (at, names): &planner::PartKey) -> String {
        match by {
            GroupBy::Due => String::new(),
            GroupBy::Column => {
                let column = self.board.list(list).and_then(|l| l.columns.get(*at));
                column.map_or_else(String::new, |c| own(&c.name))
            }
            GroupBy::Priority => tr(PRIORITIES.get(*at).map_or("", |one| one.1)),
            GroupBy::Person if *at == 1 => tr("Unassigned"),
            GroupBy::Person => {
                let said = |name: &String| match name.as_str() {
                    "" => tr("Former member"),
                    name => own(name),
                };
                names.iter().map(said).collect::<Vec<_>>().join(", ")
            }
        }
    }

    fn empty_words(&self, due: bool, today: Day) -> (&'static str, &'static str) {
        match self.view {
            View::MyDay if due => (
                "Nothing picked for today yet",
                "Pick tasks from Suggestions; nothing is added for you.",
            ),
            View::MyDay => (
                "Your day is clear",
                if !self.board.suggestions(today).is_empty() {
                    "Open Suggestions to pick what to do today, or add a task above."
                } else if self.board.tasks.iter().any(|task| !task.done) {
                    "The other tasks are in All tasks."
                } else {
                    "Add what you want to do today above."
                },
            ),
            View::Hot if !self.filtered() => (
                "No hot tasks now",
                "Mark one in its menu or in the open task.",
            ),
            View::Custom(_) => (
                "Nothing here now",
                "Tasks that fit this view show here by themselves.",
            ),
            _ if self.filtered()
                || (self.assignee.is_some() && !self.mine())
                || (self.scoped() && self.scope.is_some()) =>
            {
                (
                    "Nothing matches the filter",
                    "Choose another filter, or show everything.",
                )
            }
            View::All if self.mine() => (
                "Nothing is assigned to you",
                "Tasks others give you in shared lists show here.",
            ),
            View::List(id) if !self.board.writable(id) => ("No tasks here yet", ""),
            _ => ("No tasks here yet", "Type a title above to add one."),
        }
    }

    /// A block with nothing in it says so, and what to do about it; the height used.
    pub(super) fn empty(
        &self,
        p: &Painter,
        [x, y, width]: [f64; 3],
        head: &str,
        line: &str,
    ) -> f64 {
        let s = p.s;
        let most = (width - 2.0 * SIDE * s).max(60.0 * s);
        let mut at = y + 56.0 * s;
        for (words, font, ink, lines) in [
            (head, &p.f.nav.block, p.ui.text, 2),
            (line, &p.f.body, p.ui.muted, 3),
        ] {
            if words.is_empty() {
                continue;
            }
            if let Ok(t) = Text::lines(p.g, words, font, most.min(420.0 * s), lines) {
                let _ = t.draw(p.c, x + (width - t.width) / 2.0, at, ink);
                at += t.height + 6.0 * s;
            }
        }
        at - y + 40.0 * s
    }

    /// Tasks' rows one under another; the height used. `dated`: the day itself before each, not only its hour.
    fn rows(
        &self,
        p: &Painter,
        tasks: &[&planner::Task],
        [x, y, width]: [f64; 3],
        places: RowPlaces,
        dated: bool,
    ) -> f64 {
        let h = ROW * p.s;
        for (i, task) in tasks.iter().enumerate() {
            let r = [x, y + i as f64 * h, width, h];
            if p.in_clip(r).is_some() {
                self.row(p, task, r, places, dated);
            }
        }
        tasks.len() as f64 * h
    }

    /// When a task is due, for the column before its circle; and whether that says it all.
    fn when(&self, p: &Painter, task: &planner::Task, dated: bool) -> (String, bool) {
        let time = |minute| planner::time_words(minute, p.twelve);
        if task.done
            && let Some(at) = task.done_at_ms.and_then(at_of_ms)
            && at.day == p.now.day
        {
            return (time(at.minute), false);
        }
        match task.due {
            Some(due) if dated && due.day != p.now.day => (
                planner::short_date(due.day, p.lang),
                // The day and month alone are plain for a day not far off.
                due.minute.is_none() && (due.day.number() - p.now.day.number()).abs() < 300,
            ),
            Some(due)
                if due.day == p.now.day
                    || (!dated && self.view == View::Next7 && due.day > p.now.day) =>
            {
                match due.minute {
                    Some(minute) => (time(minute), true),
                    None => ("\u{2014}".to_owned(), true),
                }
            }
            Some(due) => (planner::short_date(due.day, p.lang), due.minute.is_none()),
            None if self.view == View::MyDay => ("\u{2014}".to_owned(), true),
            None => (String::new(), true),
        }
    }

    /// A task's row: when, its circle, its title with what is said of it under it, who does it, and its menu.
    fn row(&self, p: &Painter, task: &planner::Task, r: [f64; 4], places: RowPlaces, dated: bool) {
        let s = p.s;
        let ui = p.ui;
        let hit = Hit::Row(task.id);
        let menu = Hit::RowMenu(task.id);
        let delete = Hit::RowDelete(task.id);
        let picking = self.picking();
        p.row_box(
            r,
            self.side == Side::Task(task.id) || self.is_picked(task.id),
            hit,
        );
        p.hit(r, hit);
        let mid = r[1] + r[3] / 2.0;
        let late = task
            .due
            .is_some_and(|due| !task.done && due.day < p.now.day);
        let (when, said) = self.when(p, task, dated);
        if let Some(x) = places.time {
            let ink = if late { ui.danger } else { ui.muted };
            p.text_mid(&when, &p.f.body, x, r, ink, (TIME - 6.0) * s);
        }
        self.check(p, task.id, task.done, places.check, mid - 9.0 * s);
        // Under the pointer (or the focus), its delete; its menu always. Tab reaches both.
        let lit = [hit, menu, delete].into_iter().any(|a| p.lit(a))
            || [menu, delete].into_iter().any(|a| p.focus == Some(a));
        // While several are picked, a row is only picked.
        let renaming = self.edit == Some(Edit::RowTitle(task.id));
        if !picking && !renaming {
            let m = [places.more, mid - 14.0 * s, 28.0 * s, 28.0 * s];
            p.button_small(m, "isle-more", menu);
        }
        let mut right = places.more - 8.0 * s;
        for person in task.assignees.iter().take(3).rev() {
            right -= 22.0 * s;
            let at = [right, mid - 11.0 * s, 22.0 * s, 22.0 * s];
            p.avatar(&self.board.person_name(person), at);
            right += 4.0 * s;
        }
        if !task.assignees.is_empty() {
            right -= 10.0 * s;
        }
        if self.board.task_writable(task.id) && !picking && !renaming {
            let b = [right - 28.0 * s, mid - 14.0 * s, 28.0 * s, 28.0 * s];
            if lit {
                p.remove_button(b, delete);
                right = b[0] - 4.0 * s;
            } else {
                p.hit_hidden(b, delete);
            }
        }
        let bits = self.bits(p, task, places.time.is_some() && said, false);
        let x = places.title;
        let room = (right - x - 8.0 * s).max(20.0 * s);
        let ink = if task.done { ui.muted } else { ui.text };
        let line = if bits.is_empty() {
            r
        } else {
            [r[0], mid - 21.0 * s, r[2], 22.0 * s]
        };
        if renaming {
            let middle = line[1] + line[3] / 2.0;
            self.title_field(p, task.id, [x, middle, room]);
        } else {
            p.text_mid(&own(&task.title), &p.f.task, x, line, ink, room);
        }
        if !bits.is_empty() {
            p.bits(&bits, x, mid + 4.0 * s, room, 1, true);
        }
    }

    /// A title written over where it stands, from `x` and around `middle`.
    fn title_field(&self, p: &Painter, id: u32, [x, middle, room]: [f64; 3]) {
        let s = p.s;
        // Clear of the tick beside it.
        let r = [x - 6.0 * s, middle - 15.0 * s, room + 6.0 * s, 30.0 * s];
        p.field(r, &self.text, "Task title", true);
        p.hit(r, Hit::RowTitle(id));
    }

    /// What is said of a task under its title. `said`: when it is due shows elsewhere; `card`: in a board, where the
    /// list is the page and little fits.
    fn bits(&self, p: &Painter, task: &planner::Task, said: bool, card: bool) -> Vec<Bit> {
        let ui = p.ui;
        let mut bits = Vec::new();
        let mut put = |icon: Option<&'static str>, words: String, ink| {
            bits.push(Bit { icon, words, ink });
        };
        if let Some(due) = task.due.filter(|_| !said) {
            let words = planner::due_words(due, p.now.day, p.lang, p.twelve);
            let days = due.day.number() - p.now.day.number();
            let ink = match days {
                _ if task.done => ui.muted,
                ..0 => ui.danger,
                0..=1 => ui.accent,
                _ => ui.muted,
            };
            put(Some("isle-calendar"), words, ink);
        }
        if task.repeat.is_some() && !task.done {
            put(Some("isle-repeat"), String::new(), ui.muted);
        }
        if !matches!(self.view, View::List(_))
            && let Some(list) = self.board.list(task.list)
        {
            let words = if list.kind == Kind::Board {
                format!(
                    "{} \u{203a} {}",
                    self.board.space_name(&list.space),
                    list.name
                )
            } else {
                list_name(&list.name)
            };
            put(None, words, ui.muted);
        }
        if !task.subtasks.is_empty() {
            let done = task.subtasks.iter().filter(|step| step.done).count();
            let words = format!("{done}/{}", task.subtasks.len());
            put(Some("isle-all"), words, ui.muted);
        }
        if !task.attachments.is_empty() {
            let words = task.attachments.len().to_string();
            put(Some("isle-paperclip"), words, ui.muted);
        }
        if let Some(remind) = task.remind {
            let words = if card {
                String::new()
            } else {
                planner::at_words(remind.at, p.now.day, p.lang, p.twelve)
            };
            put(Some("isle-bell"), words, ui.muted);
        }
        if task.my_day && self.view != View::MyDay && !task.done {
            let words = if card { String::new() } else { tr("My day") };
            put(Some("isle-sun-symbolic"), words, ui.muted);
        }
        if self.board.is_hot(task) && self.view != View::Hot {
            put(Some("isle-flame"), tr("Hot task"), ui.text);
        }
        let (priority, blocked) = self.board.marks(task);
        if let Some(one) = priority {
            let ink = if one == 0 { ui.danger } else { ui.text };
            put(Some("isle-flag"), priority_name(Some(one)), ink);
        }
        if blocked {
            put(None, tr("Blocked"), ui.text);
        }
        if let Some((words, icon)) = self.holder_words(task) {
            put(Some(icon), words, ui.muted);
        }
        for tag in &task.tags {
            put(None, tag_label(tag), ui.muted);
        }
        bits
    }

    pub(super) fn check(&self, p: &Painter, id: u32, done: bool, x: f64, y: f64) {
        let s = p.s;
        let d = blocks::TICK * s;
        let hit = Hit::Check(id);
        if self.picking() {
            let o = (d - 16.0 * s) / 2.0;
            self.small_check(p, [x + o, y + o], self.is_picked(id));
            p.hit([x - 7.0 * s, y - 7.0 * s, d + 14.0 * s, d + 14.0 * s], hit);
            p.ring_if(hit, [x - o, y - o, d + 2.0 * o, d + 2.0 * o], 7.0 * s);
            return;
        }
        let mut state = p.state(hit);
        // One that can't be ticked does not answer the pointer.
        if !self.board.task_writable(id) {
            state = nav::State::default();
        }
        state.focus = false;
        p.ink().tick((x + d / 2.0, y + d / 2.0), done, state);
        p.hit([x - 7.0 * s, y - 7.0 * s, d + 14.0 * s, d + 14.0 * s], hit);
        let o = 3.0 * s;
        let ring = [x - o, y - o, d + 2.0 * o, d + 2.0 * o];
        p.ring_if(hit, ring, ring[3] / 2.0);
    }

    /// The next seven days in one block: each day's name, its tasks, and its own "Add task".
    fn draw_week(&self, p: &Painter, [x, top, width, height]: [f64; 4]) {
        let s = p.s;
        let ui = p.ui;
        let today = p.now.day;
        p.ink().block([x, top, width, height + PAST * s]);
        let places = RowPlaces::new(x, width, s);
        let from = places.time.unwrap_or(places.check);
        let inner = x + width - SIDE * s - from;
        // Clear of the block's round corners.
        let clip = [x, top + 8.0 * s, width, (height - 8.0 * s).max(0.0)];
        p.clip(clip);
        let start = clip[1] - self.scroll;
        let mut y = start;
        for n in 0..7 {
            let day = today.add(n);
            let mut tasks = self.board.due_on(day, today);
            tasks.retain(|t| self.visible_task(t, today));
            let begun = y;
            if n > 0 {
                p.fill([from, y + 8.0 * s, inner, s], 0.0, ui.line);
                y += 8.0 * s;
            }
            self.group_heading(p, &day_name(day, p), tasks.len(), [from, y, inner], ui.text);
            y += HEADING * s;
            // Today's block has the overdue too: those say their day.
            y += self.rows(p, &tasks, [x, y, width], places, false);
            let number = day.number();
            let edit = Edit::QuickDay(number);
            let hit = Hit::QuickDay(number);
            let add = [x, y, width, 48.0 * s];
            if self.edit == Some(edit) {
                p.hit(add, hit);
                let field = [
                    x + 14.0 * s,
                    y + 4.0 * s,
                    width - 28.0 * s,
                    add[3] - 8.0 * s,
                ];
                self.entry(p, field, "Task title", "Add", None);
                if let Some((failed, words)) = self.error
                    && failed == edit
                    && !self.text.is_empty()
                {
                    p.wrong(words, [field[0], y + add[3] - 4.0 * s, field[2], WRONG * s]);
                    y += WRONG * s;
                }
            } else {
                let draft = self.draft(edit);
                let words = if draft.is_empty() { "Add task" } else { draft };
                self.adder(p, add, places.check, places.title, words, hit);
            }
            y += add[3] + 8.0 * s;
            self.zone(p, [x, begun, width, y - begun], Zone::Day(day));
        }
        p.unclip();
        self.most_scroll
            .set((y - start - clip[3] + 16.0 * s).max(0.0));
    }

    /// The row that adds a task where it stands.
    fn adder(&self, p: &Painter, r: [f64; 4], icon: f64, title: f64, words: &str, hit: Hit) {
        let s = p.s;
        let lit = [
            r[0] + 8.0 * s,
            r[1] + 2.0 * s,
            r[2] - 16.0 * s,
            r[3] - 4.0 * s,
        ];
        let radius = blocks::FIELD_RADIUS * s;
        p.ink().tint(lit, radius, p.state(hit));
        let size = 16.0 * s;
        let ink = if p.lit(hit) { p.ui.text } else { p.ui.muted };
        p.icon(
            "isle-plus-symbolic",
            icon + s,
            r[1] + (r[3] - size) / 2.0,
            size,
            ink,
        );
        p.text_mid(
            words,
            &p.f.body,
            title,
            r,
            ink,
            r[0] + r[2] - 16.0 * s - title,
        );
        p.hit(r, hit);
        p.ring_if(hit, lit, radius);
    }

    /// A board: its columns, each one block with its tasks as rows.
    fn draw_board(&self, p: &Painter, id: u32, [x, top, width, height]: [f64; 4]) {
        let s = p.s;
        let Some(list) = self.board.list(id) else {
            return;
        };
        let mut top = top;
        let mut bottom = top + height;
        let strip = BoardStrip::new(width, s, list.columns.len());
        self.strip.set(strip);
        self.pan.set(self.pan.get().min(strip.limit));
        if self.edit == Some(Edit::Column) {
            let r = [x, top, width.min(560.0 * s), 40.0 * s];
            self.entry(p, r, "Column name", "Create", None);
            p.symbols([x, top + 44.0 * s, width.min(396.0 * s), 34.0 * s]);
            top += 90.0 * s;
        }
        if strip.limit > 0.0 {
            bottom -= PAN * s;
            self.draw_pan(p, x, bottom + 6.0 * s, width);
        }
        p.clip([x, top, width, (bottom - top).max(0.0)]);
        let used = self.draw_columns(p, id, [x, top, bottom]);
        p.unclip();
        self.most_scroll
            .set((used - (bottom - top) + 16.0 * s).max(0.0));
    }

    /// Where a board wider than its room is: arrows, and a bar to drag.
    fn draw_pan(&self, p: &Painter, x: f64, y: f64, width: f64) {
        let s = p.s;
        let strip = self.strip.get();
        let offset = self.pan.get();
        for (right, icon, enabled) in [
            (false, "isle-chevron-left-symbolic", offset > 0.0),
            (
                true,
                "isle-chevron-right-symbolic",
                offset < strip.limit - 0.5,
            ),
        ] {
            let at = if right { x + width - 32.0 * s } else { x };
            let r = [at, y, 32.0 * s, 32.0 * s];
            if enabled {
                p.button_icon(r, icon, Hit::Pan(right));
            } else {
                p.icon(icon, r[0] + 7.0 * s, y + 7.0 * s, 18.0 * s, p.ui.line);
            }
        }
        let start = x + 42.0 * s;
        let tx = start + strip.travel() * offset / strip.limit;
        p.fill(
            [start, y + 14.0 * s, strip.track, 4.0 * s],
            2.0 * s,
            p.ui.line,
        );
        p.hit([start, y, strip.track, 32.0 * s], Hit::Track);
        let active = p.lit(Hit::Thumb) || self.pressed == Some(Hit::Thumb);
        p.fill(
            [tx, y + 13.0 * s, strip.thumb, 6.0 * s],
            3.0 * s,
            if active { p.ui.text } else { p.ui.muted },
        );
        p.hit([tx, y, strip.thumb, 32.0 * s], Hit::Thumb);
    }

    fn draw_columns(&self, p: &Painter, id: u32, [x, top, bottom]: [f64; 3]) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let today = p.now.day;
        let Some(list) = self.board.list(id) else {
            return 0.0;
        };
        let strip = self.strip.get();
        self.strip_top.set(top);
        let column_width = strip.pitch - GAP * s;
        let mut most: f64 = 0.0;
        // A single display column keeps the list usable without writing to the hub.
        let preview = [planner::Column {
            hub: String::new(),
            name: tr("Tasks"),
        }];
        let columns = if list.columns.is_empty() {
            &preview[..]
        } else {
            &list.columns[..]
        };
        let editable = self.board.columns_editable(id) && !list.columns.is_empty();
        let movable =
            editable && self.board.online && self.board.board_columns() && columns.len() > 1;
        let moving = self
            .column_drag
            .as_ref()
            .filter(|d| d.active && d.list == id && d.original == list.columns);
        let destination = moving.and_then(|_| self.column_at(self.pointer.0, self.pointer.1));
        let mut grouped = vec![Vec::new(); columns.len()];
        for task in self
            .board
            .tasks_for_filter(View::List(id), today, &self.filter)
        {
            if self.matches_scope(task)
                && let Some(rows) = grouped.get_mut(task.column)
            {
                rows.push(task);
            }
        }
        let sort = self.board.sort_of(View::List(id));
        for (i, column) in columns.iter().enumerate() {
            let cx = x + i as f64 * strip.pitch - self.pan.get();
            if cx + column_width <= x || cx >= self.middle().1 {
                continue;
            }
            let cards = &mut grouped[i];
            // Those just added first, then the pinned, the dated by date, and the rest, the newest above.
            cards.sort_by_key(|t| {
                if sort == planner::Sort::Hand {
                    // Already in the order made by hand.
                    return (t.done, false, 0, false, false, None, std::cmp::Reverse(0));
                }
                let rank = match sort {
                    planner::Sort::Priority => self.board.rank_of(t),
                    _ => 0,
                };
                let fresh = self.fresh.contains(&t.id);
                let due = t.due.filter(|_| !fresh);
                (
                    t.done,
                    !fresh,
                    if fresh { 0 } else { rank },
                    !t.pinned && !fresh,
                    due.is_none(),
                    due,
                    std::cmp::Reverse(t.id),
                )
            });
            let renaming = self.edit == Some(Edit::RenameColumn(i));
            let adding = self.edit == Some(Edit::QuickColumn(i));
            let name_h = if renaming { 134.0 } else { COLUMN_HEAD } * s;
            let add_h = if adding { 92.0 } else { COLUMN_ADD } * s;
            // Each as tall as what it holds: three lines of its title at most, and what is said of it.
            let laid: Vec<Card> = cards
                .iter()
                .map(|task| self.lay_card(p, task, column_width))
                .collect();
            let height = column_height(name_h + add_h, laid.iter().map(|c| c.at.height), s);
            // The cards go by under the column's name and the row that adds, which stay; short columns keep still when
            // their taller neighbour scrolls.
            let gone = self
                .scroll
                .min((height + 16.0 * s - (bottom - top)).max(0.0));
            let col = [cx, top, column_width, height - gone];
            let dropping = destination == Some(i);
            self.zone(p, col, Zone::Column(i));
            p.ink().block(col);
            if dropping {
                let radius = blocks::BLOCK_RADIUS * s;
                p.chosen(col, radius);
                p.stroke_width(col, radius, ui.accent, 2.0 * s);
            }
            if let Some(d) = moving
                && dropping
                && i != d.from
            {
                let edge = if i < d.from {
                    cx + 2.0 * s
                } else {
                    cx + column_width - 5.0 * s
                };
                let line = [edge, top + 22.0 * s, 3.0 * s, col[3] - 44.0 * s];
                p.fill(line, 1.5 * s, ui.accent);
            }
            p.hit(col, Hit::Column(i));
            if renaming {
                let field = [
                    cx + 12.0 * s,
                    top + 12.0 * s,
                    column_width - 24.0 * s,
                    36.0 * s,
                ];
                p.field(field, &self.text, "Column name", true);
                p.symbols([field[0], top + 50.0 * s, field[2], 34.0 * s]);
                self.entry_buttons(p, [field[0], top + 88.0 * s, field[2], 34.0 * s], "Save");
            } else {
                let count = cards.len();
                self.column_name(p, i, &column.name, count, col, (editable, movable));
            }
            let mut y = top + name_h;
            // A new task is written above the rest, where it then is.
            let hit = Hit::QuickColumn(i);
            if adding {
                let hint = match self.error {
                    Some((Edit::QuickColumn(_), words)) => words,
                    _ => "Task title",
                };
                let add = [cx + 12.0 * s, y, column_width - 24.0 * s, 38.0 * s];
                p.field(add, &self.text, hint, true);
                p.hit(add, hit);
                self.entry_buttons(p, [add[0], y + 44.0 * s, add[2], 36.0 * s], "Add");
            } else {
                let draft = self.draft(Edit::QuickColumn(i));
                let words = if draft.is_empty() { "Add task" } else { draft };
                let add = [cx, y, column_width, 36.0 * s];
                let from = cx + COLUMN_SIDE * s;
                self.adder(p, add, from, from + 26.0 * s, words, hit);
            }
            y += add_h;
            let under = p.clip_within([cx, y, column_width, (bottom - y).max(0.0)]);
            let edge = y;
            y -= gone;
            for (n, (&task, card)) in cards.iter().zip(&laid).enumerate() {
                let r = [cx, y, column_width, card.at.height];
                y += r[3];
                // Out of sight: nothing to draw, and nothing to press.
                if p.in_clip(r).is_some() {
                    self.draw_card(p, task, r, card, n + 1 == cards.len());
                }
            }
            p.clip_back(under);
            if gone > 0.0 {
                let side = COLUMN_SIDE * s;
                p.fill(
                    [cx + side, edge, column_width - 2.0 * side, s],
                    0.0,
                    ui.line,
                );
            }
            most = most.max(height);
        }
        most
    }

    /// A column's name with how many it has; its ⋯.
    fn column_name(
        &self,
        p: &Painter,
        i: usize,
        name: &str,
        count: usize,
        [x, top, width, _]: [f64; 4],
        (editable, movable): (bool, bool),
    ) {
        let s = p.s;
        let ui = p.ui;
        let head = [x, top, width, (COLUMN_HEAD - 2.0) * s];
        if movable {
            p.hit(head, Hit::ColumnHead(i));
        }
        let line = [x, top + 16.0 * s, width, 24.0 * s];
        let from = x + COLUMN_SIDE * s;
        let count = count.to_string();
        let counted = p.measure(&count, &p.f.nav.block) + 8.0 * s;
        let end = x + width - if editable { 52.0 } else { COLUMN_SIDE } * s;
        let most = end - from - counted;
        let used = p.text_mid(name, &p.f.nav.block, from, line, ui.text, most);
        p.text_mid(
            &count,
            &p.f.count,
            from + used + 8.0 * s,
            line,
            ui.muted,
            counted,
        );
        if editable {
            let at = [x + width - 42.0 * s, top + 14.0 * s, 28.0 * s, 28.0 * s];
            p.button_small(at, "isle-more", Hit::ColumnMenu(i));
        }
    }

    fn lay_card(&self, p: &Painter, task: &planner::Task, width: f64) -> Card {
        let s = p.s;
        let room = width - (2.0 * COLUMN_SIDE + 28.0) * s;
        let title = Text::lines(p.g, &own(&task.title), &p.f.task, room.max(10.0), 3).ok();
        let tall = title.as_ref().map_or(20.0 * s, |t| t.height);
        let bits = self.bits(p, task, false, true);
        let people = task.assignees.len().min(3) as f64 * 22.0 * s;
        let (mut lines, end) = p.bits(&bits, 0.0, 0.0, room, 3, false);
        // Who does it stands at the right of the last line, or under it when there is no room.
        let below = people > 0.0 && (lines == 0 || end + people + 8.0 * s > room);
        if below {
            lines += 1;
        }
        let line = if people > 0.0 { 24.0 } else { 20.0 } * s;
        let details = if lines == 0 {
            0.0
        } else {
            (lines - 1) as f64 * 20.0 * s + line
        };
        Card {
            at: CardPlaces::new(tall, details, s),
            title,
            bits,
            lines,
        }
    }

    fn draw_card(&self, p: &Painter, task: &planner::Task, r: [f64; 4], card: &Card, last: bool) {
        let s = p.s;
        let ui = p.ui;
        let hit = Hit::Row(task.id);
        let held = self.held_task() == Some(task.id);
        let open = self.side == Side::Task(task.id) || held || self.is_picked(task.id);
        if last && !high_contrast() {
            // Its block's corners begin beside the last one: what is behind it keeps inside them.
            let around = p.clip.get();
            p.clip(r);
            if open {
                p.chosen(p.above(r), COLUMN_FOOT * s);
            } else {
                p.ink().tint(p.above(r), COLUMN_FOOT * s, p.state(hit));
            }
            p.unclip();
            p.clip.set(around);
            p.row_ring(r, hit);
        } else {
            p.row_box(r, open, hit);
        }
        p.hit(r, hit);
        let from = r[0] + COLUMN_SIDE * s;
        self.check(p, task.id, task.done, from, r[1] + 13.0 * s);
        let x = from + 28.0 * s;
        let room = r[2] - (2.0 * COLUMN_SIDE + 28.0) * s;
        let ink = if task.done { ui.muted } else { ui.text };
        let renaming = self.edit == Some(Edit::RowTitle(task.id));
        if renaming {
            self.title_field(p, task.id, [x, r[1] + 22.0 * s, room]);
        } else if let Some(title) = &card.title {
            let _ = title.draw(p.c, x, r[1] + 12.0 * s, ink);
        }
        let details = r[1] + card.at.details;
        let (_, last) = p.bits(&card.bits, x, details, room, 3, true);
        if !task.assignees.is_empty() {
            let mut right = x + room;
            let y = details + (card.lines.max(1) - 1) as f64 * 20.0 * s - s;
            for person in task.assignees.iter().take(3).rev() {
                right -= 22.0 * s;
                let at = [right, y, 22.0 * s, 22.0 * s];
                p.avatar(&self.board.person_name(person), at);
            }
        }
        // Where the words of its last line end.
        let words = match &card.title {
            Some(title) if card.bits.is_empty() => x + title.width,
            _ => x + last,
        };
        if !self.picking() && !renaming {
            self.card_actions(p, task, r, words);
        }
    }

    /// What is done with a card without opening it, on its lower right corner under the pointer; Tab reaches it.
    /// Where they would lie on the card's `words`, its menu comes alone, and the rest once the pointer is on that.
    fn card_actions(&self, p: &Painter, task: &planner::Task, r: [f64; 4], words: f64) {
        let s = p.s;
        let id = task.id;
        let writable = self.board.task_writable(id);
        let mut actions = Vec::new();
        if self.board.may_plan_my_day(id) {
            actions.push((Hit::CardDay(id), "isle-sun-symbolic", task.my_day));
        }
        if writable {
            actions.push((Hit::CardDue(id), "isle-calendar", task.due.is_some()));
            if !self.board.assignable(task.list).is_empty() {
                let on = !task.assignees.is_empty();
                actions.push((Hit::CardAssign(id), "isle-assigned", on));
            }
        }
        actions.push((Hit::RowMenu(id), "isle-more", false));
        let near = |hit| p.lit(hit) || p.focus == Some(hit);
        let busy = actions.iter().any(|(hit, ..)| near(*hit));
        let lit = busy || p.lit(Hit::Row(id)) || p.lit(Hit::Check(id));
        let d = 30.0 * s;
        let wide = actions.len() as f64 * d + 6.0 * s;
        let bar = [
            r[0] + r[2] - wide - 10.0 * s,
            r[1] + r[3] - d - 10.0 * s,
            wide,
            d + 4.0 * s,
        ];
        let lit = lit && self.dragging.is_none();
        let alone = lit && !busy && words + 6.0 * s > bar[0];
        let first = if alone { actions.len() - 1 } else { 0 };
        if lit {
            let skip = first as f64 * d;
            let bar = [bar[0] + skip, bar[1], bar[2] - skip, bar[3]];
            p.fill(bar, bar[3] / 2.0, p.ui.raised);
            p.stroke(bar, bar[3] / 2.0, p.ui.line);
        }
        for (i, (hit, icon, on)) in actions.into_iter().enumerate() {
            let b = [
                bar[0] + 3.0 * s + i as f64 * d,
                bar[1] + 3.0 * s,
                d,
                d - 2.0 * s,
            ];
            if !lit || i < first {
                p.hit_hidden(b, hit);
                continue;
            }
            p.ink().tint(b, b[3] / 2.0, p.state(hit));
            let size = 16.0 * s;
            let ink = if on { p.ui.accent } else { p.ui.text };
            let (dx, dy) = ((b[2] - size) / 2.0, (b[3] - size) / 2.0);
            p.icon(icon, b[0] + dx, b[1] + dy, size, ink);
            p.hit(b, hit);
            p.ring_if(hit, b, b[3] / 2.0);
        }
    }

    /// The calendar in one block: the days and their hours; a day's tasks without a time above them, the timed ones
    /// where their hour is.
    fn draw_calendar(
        &self,
        p: &Painter,
        [x, top, width, height]: [f64; 4],
        only: Option<u32>,
        beside: bool,
    ) {
        if self.period == MONTH {
            return self.draw_month(p, [x, top, width, height], only, beside);
        }
        let s = p.s;
        let ui = p.ui;
        let bottom = top + height;
        p.ink().block([x, top, width, height + PAST * s]);
        let today = p.now.day;
        let period = i64::from(self.period);
        let start = self.cal_start;
        let (x, width) = (x + 12.0 * s, width - 24.0 * s);
        let gutter = 58.0 * s;
        let col_w = (width - gutter) / period as f64;
        let chosen = self.agenda_day(today);
        for i in 0..period {
            let day = start.add(i);
            let cx = x + gutter + i as f64 * col_w;
            let head = [
                cx + 2.0 * s,
                top + 10.0 * s,
                (col_w - 4.0 * s).min(92.0 * s),
                36.0 * s,
            ];
            let hit = Hit::CalDay(day.number());
            if beside {
                p.ink().tint(head, 18.0 * s, p.state(hit));
                p.hit(head, hit);
                p.ring_if(hit, head, 18.0 * s);
            }
            let round = [head[0] + 4.0 * s, head[1] + 4.0 * s, 28.0 * s, 28.0 * s];
            let ink = if day == today {
                p.fill(round, 14.0 * s, ui.solid);
                ui.on_solid
            } else {
                if beside && day == chosen {
                    p.stroke(round, 14.0 * s, ui.muted);
                }
                ui.text
            };
            p.text_center(&day.day.to_string(), &p.f.nav.strong, round, ink);
            let name = planner::weekday_short(day, p.lang);
            let at = round[0] + 34.0 * s;
            let ink = if day == today { ui.text } else { ui.muted };
            p.text_mid(name, &p.f.body, at, head, ink, cx + col_w - at);
        }
        let tasks: Vec<&planner::Task> = self
            .board
            .tasks_for_filter(View::Calendar, today, &self.filter)
            .into_iter()
            .filter(|t| only.is_none_or(|id| t.list == id) && self.matches_scope(t))
            .filter(|t| {
                t.due
                    .is_some_and(|d| d.day >= start && d.day < start.add(period))
            })
            .collect();
        // The calendars' events too, only to see what the time is taken by; a board's calendar has its tasks alone.
        let events = |day: Day| {
            self.events_of(day)
                .filter(|_| only.is_none())
                .into_iter()
                .flatten()
        };
        // All day.
        let shown = if period == 1 { 10 } else { 3 };
        let mut band = 0usize;
        for i in 0..period {
            let n = tasks
                .iter()
                .filter(|t| {
                    t.due
                        .is_some_and(|d| d.day == start.add(i) && d.minute.is_none())
                })
                .count()
                + events(start.add(i)).filter(|e| e.start.is_none()).count();
            band = band.max(if n > shown { shown + 1 } else { n });
        }
        let band_top = top + 56.0 * s;
        let band_h = (band.max(1) as f64) * 28.0 * s + 8.0 * s;
        p.wrapped(
            "All day",
            &p.f.small,
            x + 8.0 * s,
            band_top + 4.0 * s,
            gutter - 10.0 * s,
            ui.muted,
        );
        for i in 0..period {
            let day = start.add(i);
            let cx = x + gutter + i as f64 * col_w;
            let mut y = band_top + 2.0 * s;
            self.zone(p, [cx, band_top, col_w, band_h], Zone::Slot(day, None));
            let list: Vec<&&planner::Task> = tasks
                .iter()
                .filter(|t| t.due.is_some_and(|d| d.day == day && d.minute.is_none()))
                .collect();
            for task in list.iter().take(shown) {
                let r = [cx + 3.0 * s, y, col_w - 6.0 * s, 25.0 * s];
                self.chip(p, task, r, None);
                y += 28.0 * s;
            }
            let whole: Vec<&Event> = events(day).filter(|e| e.start.is_none()).collect();
            for event in whole.iter().take(shown.saturating_sub(list.len())) {
                let r = [cx + 3.0 * s, y, col_w - 6.0 * s, 25.0 * s];
                self.event_chip(p, event, r, beside.then_some(Hit::CalDay(day.number())));
                y += 28.0 * s;
            }
            let all = list.len() + whole.len();
            if all > shown {
                // The rest of the day's, a press away.
                let hit = Hit::CalMore(day.number());
                let r = [cx + 3.0 * s, y, col_w - 6.0 * s, 25.0 * s];
                let more = all - shown;
                let words = format!("{} {more}", tr("More:"));
                let words = if p.measure(&words, &p.f.small) > r[2] - 18.0 * s {
                    format!("+{more}")
                } else {
                    words
                };
                p.ink().tint(r, blocks::CHIP_RADIUS * s, p.state(hit));
                let ink = if p.lit(hit) { ui.text } else { ui.muted };
                p.text_mid(&words, &p.f.small, r[0] + 9.0 * s, r, ink, r[2] - 14.0 * s);
                p.hit(r, hit);
                p.ring_if(hit, r, blocks::CHIP_RADIUS * s);
            }
        }
        // Hours.
        let grid_top = band_top + band_h;
        p.fill([x, grid_top, width, s], 0.0, ui.line);
        // From 7 to 23, and as far as a task before or after needs.
        let hours = tasks
            .iter()
            .filter_map(|t| t.due.and_then(|d| d.minute))
            .map(|m| m / 60);
        let first = hours.clone().min().unwrap_or(7).min(7);
        let taken = || {
            (0..period)
                .flat_map(|i| events(start.add(i)))
                .filter_map(|e| e.start.map(|from| (from, e.end.unwrap_or(from))))
        };
        let first = taken().map(|(from, _)| from / 60).fold(first, u32::min);
        let late = taken().any(|(from, to)| from >= 23 * 60 || to > 23 * 60);
        let last = if late || hours.max() >= Some(23) {
            24
        } else {
            23
        };
        let hour_h = ((bottom - grid_top - 16.0 * s) / f64::from(last - first)).max(44.0 * s);
        // Room for the first hour's words above its line.
        let gy = grid_top + 10.0 * s - self.scroll;
        let grid = [x, grid_top + s, width, (bottom - grid_top - s).max(0.0)];
        p.clip(grid);
        for hour in first..=last {
            let y = gy + f64::from(hour - first) * hour_h;
            p.text(
                &planner::time_words(hour % 24 * 60, p.twelve),
                &p.f.small,
                x + 8.0 * s,
                y - 8.0 * s,
                ui.muted,
                gutter - 10.0 * s,
            );
            if hour < last {
                for i in 0..period {
                    let cx = x + gutter + i as f64 * col_w;
                    let r = [cx, y, col_w, hour_h];
                    self.zone(p, r, Zone::Slot(start.add(i), Some(hour)));
                    let hit = Hit::CalSlot(start.add(i).number(), hour);
                    p.hit(r, hit);
                    let inner = [cx + 3.0 * s, y + s, col_w - 6.0 * s, hour_h - 2.0 * s];
                    p.ink().tint(inner, blocks::CHIP_RADIUS * s, p.state(hit));
                    p.ring_if(hit, inner, blocks::CHIP_RADIUS * s);
                }
            }
        }
        for i in 1..period {
            let cx = x + gutter + i as f64 * col_w;
            p.fill([cx, grid[1], s, grid[3]], 0.0, ui.line);
        }
        let y_of = |minute: u32| gy + (f64::from(minute) / 60.0 - f64::from(first)) * hour_h;
        for i in 0..period {
            let day = start.add(i);
            let timed: Vec<(u32, &planner::Task)> = tasks
                .iter()
                .filter_map(|t| {
                    let due = t.due.filter(|due| due.day == day)?;
                    due.minute.map(|minute| (minute, *t))
                })
                .collect();
            let met: Vec<(u32, &Event)> = events(day)
                .filter_map(|e| e.start.map(|from| (from, e)))
                .collect();
            let tall = (hour_h - 3.0 * s).clamp(26.0 * s, 42.0 * s);
            let mut spans: Vec<(f64, f64)> = met
                .iter()
                .map(|(from, event)| {
                    let top = y_of(*from) + s;
                    let end = event.end.map_or(top, |to| y_of(to) - 2.0 * s);
                    (top, end.max(top + 26.0 * s))
                })
                .collect();
            spans.extend(timed.iter().map(|(minute, _)| {
                let top = y_of(*minute) + s;
                (top, top + tall)
            }));
            let cx = x + gutter + i as f64 * col_w + 3.0 * s;
            let places = lanes(&spans);
            let rects = spans.iter().zip(places).map(|((top, end), (at, of))| {
                let wide = (col_w - 6.0 * s) / of as f64;
                let gap = if at + 1 < of { 2.0 * s } else { 0.0 };
                [cx + at as f64 * wide, *top, wide - gap, end - top]
            });
            let rects: Vec<[f64; 4]> = rects.collect();
            for ((_, event), r) in met.iter().zip(&rects) {
                self.event_chip(p, event, *r, beside.then_some(Hit::CalDay(day.number())));
            }
            for ((minute, task), r) in timed.iter().zip(&rects[met.len()..]) {
                self.chip(p, task, *r, Some(*minute));
            }
        }
        // Now: a line across today.
        if today >= start && today < start.add(period) {
            let i = today.number() - start.number();
            let y = gy + (f64::from(p.now.minute) / 60.0 - f64::from(first)) * hour_h;
            let cx = x + gutter + i as f64 * col_w;
            p.fill([cx, y, col_w, 2.0 * s], 1.0 * s, ui.danger);
            p.circle(cx, y + 1.0 * s, 4.0 * s, ui.danger);
        }
        p.unclip();
        let used = grid_top - top + 12.0 * s + f64::from(last - first) * hour_h;
        self.most_scroll.set((used - height + 16.0 * s).max(0.0));
    }

    /// A month: a cell for each day with its first tasks. A press on a day shows all of it beside the page, or, with no
    /// room there, as the day's own page.
    fn draw_month(
        &self,
        p: &Painter,
        [x, top, width, height]: [f64; 4],
        only: Option<u32>,
        beside: bool,
    ) {
        let s = p.s;
        let ui = p.ui;
        let bottom = top + height;
        p.ink().block([x, top, width, height + PAST * s]);
        let today = p.now.day;
        let start = self.cal_start;
        let (x, width) = (x + 12.0 * s, width - 24.0 * s);
        let col_w = width / 7.0;
        for i in 0..7 {
            let name = planner::weekday_short(start.add(i), p.lang);
            let at = x + i as f64 * col_w + 10.0 * s;
            let r = [at, top + 8.0 * s, col_w - 14.0 * s, 28.0 * s];
            p.text_mid(name, &p.f.small, at, r, ui.muted, r[2]);
        }
        let grid_top = top + 40.0 * s;
        p.fill([x, grid_top, width, s], 0.0, ui.line);
        let line = 22.0 * s;
        let head = 32.0 * s;
        let cell_h = ((bottom - grid_top) / 6.0).max(head + 3.0 * line + 4.0 * s);
        let fits = ((cell_h - head - 3.0 * s) / line).floor().max(1.0) as usize;
        let mut tasks: Vec<&planner::Task> = self
            .board
            .tasks_for_filter(View::Calendar, today, &self.filter)
            .into_iter()
            .filter(|t| only.is_none_or(|id| t.list == id) && self.matches_scope(t))
            .collect();
        tasks.sort_by_key(|t| (t.done, t.due.and_then(|d| d.minute)));
        let chosen = self.agenda_day(today);
        let gy = grid_top + s - self.scroll;
        p.clip([x, grid_top + s, width, (bottom - grid_top - s).max(0.0)]);
        for i in 0..42usize {
            let day = start.add(i as i64);
            let (row, col) = (i / 7, i % 7);
            let cell = [
                x + col as f64 * col_w,
                gy + row as f64 * cell_h,
                col_w,
                cell_h,
            ];
            // Over an open task the day takes its place.
            let hit = if beside || (only.is_none() && self.side_open()) {
                Hit::CalDay(day.number())
            } else {
                Hit::CalMore(day.number())
            };
            self.zone(p, cell, Zone::Day(day));
            p.hit(cell, hit);
            let inner = [
                cell[0] + 2.0 * s,
                cell[1] + 2.0 * s,
                cell[2] - 4.0 * s,
                cell[3] - 4.0 * s,
            ];
            let radius = blocks::FIELD_RADIUS * s;
            if beside && day == chosen {
                p.fill(inner, radius, ui.nav_on);
                if high_contrast() {
                    p.stroke(inner, radius, ui.accent);
                }
            }
            p.ink().tint(inner, radius, p.state(hit));
            p.ring_if(hit, inner, radius);
            if row > 0 {
                p.fill([cell[0], cell[1], cell[2], s], 0.0, ui.line);
            }
            if col > 0 {
                p.fill([cell[0], cell[1], s, cell[3]], 0.0, ui.line);
            }
            let round = [cell[0] + 5.0 * s, cell[1] + 4.0 * s, 26.0 * s, 26.0 * s];
            let ink = if day == today {
                p.fill(round, 13.0 * s, ui.solid);
                ui.on_solid
            } else if self.month_has(day) {
                ui.text
            } else {
                ui.muted
            };
            p.text_center(&day.day.to_string(), &p.f.body, round, ink);
            let events: Vec<&Event> = self
                .events_of(day)
                .filter(|_| only.is_none())
                .into_iter()
                .flatten()
                .collect();
            let of_day: Vec<&&planner::Task> = tasks
                .iter()
                .filter(|t| t.due.is_some_and(|d| d.day == day))
                .collect();
            let all = events.len() + of_day.len();
            // The last line says how many there are more.
            let room = if all > fits { fits - 1 } else { all };
            let met = events
                .len()
                .min(room.saturating_sub(usize::from(!of_day.is_empty())));
            let mut y = cell[1] + head;
            let mut next = || {
                let r = [cell[0] + 4.0 * s, y, col_w - 8.0 * s, line - 2.0 * s];
                y += line;
                r
            };
            for event in &events[..met] {
                self.event_chip(p, event, next(), Some(hit));
            }
            let listed = of_day.len().min(room - met);
            for task in &of_day[..listed] {
                self.chip(p, task, next(), None);
            }
            let more = all - met - listed;
            if more > 0 {
                let r = next();
                let words = format!("{} {more}", tr("More:"));
                p.text_mid(
                    &words,
                    &p.f.small,
                    r[0] + 8.0 * s,
                    r,
                    ui.muted,
                    r[2] - 10.0 * s,
                );
            }
        }
        p.unclip();
        let used = grid_top - top + 6.0 * cell_h;
        self.most_scroll.set((used - height).max(0.0));
    }

    /// A task in the calendar: a bar at its start, its title, and its time when it has one and there is room.
    fn chip(&self, p: &Painter, task: &planner::Task, r: [f64; 4], minute: Option<u32>) {
        let s = p.s;
        let ui = p.ui;
        let hit = Hit::Row(task.id);
        let radius = 8.0 * s;
        let bar = if task.done { ui.muted } else { ui.accent };
        // Solid under the tint: the hours' lines do not run through the words.
        p.fill(r, radius, ui.surface);
        if high_contrast() {
            p.stroke(r, radius, ui.line);
        } else {
            p.fill(r, radius, D2D1_COLOR_F { a: 0.14, ..bar });
        }
        if self.side == Side::Task(task.id) {
            p.stroke_width(r, radius, ui.accent, 2.0 * s);
        }
        p.ink().tint(r, radius, p.state(hit));
        p.fill(
            [r[0] + 4.0 * s, r[1] + 5.0 * s, 3.0 * s, r[3] - 10.0 * s],
            1.5 * s,
            bar,
        );
        let x = r[0] + 12.0 * s;
        let room = r[2] - 18.0 * s;
        let ink = if task.done { ui.muted } else { ui.text };
        match minute.filter(|_| r[3] >= 38.0 * s) {
            Some(minute) => {
                p.text(&own(&task.title), &p.f.small, x, r[1] + 3.0 * s, ink, room);
                let words = planner::time_words(minute, p.twelve);
                let y = r[1] + 20.0 * s;
                let used = p.text(&words, &p.f.small, x, y, ui.muted, room);
                if task.remind.is_some() && used + 20.0 * s < room {
                    let at = x + used + 6.0 * s;
                    p.icon("isle-bell", at, y + 2.0 * s, 12.0 * s, ui.muted);
                }
            }
            None => {
                p.text_mid(&own(&task.title), &p.f.small, x, r, ink, room);
            }
        }
        p.hit(r, hit);
        p.ring_if(hit, r, radius);
    }

    /// An event of the person's calendars: outlined, for it is no task and opens nowhere here; a press shows its day
    /// beside the page.
    fn event_chip(&self, p: &Painter, event: &Event, r: [f64; 4], hit: Option<Hit>) {
        let s = p.s;
        let ui = p.ui;
        let radius = 8.0 * s;
        p.fill(r, radius, ui.surface);
        p.stroke(r, radius, ui.muted);
        let x = r[0] + 9.0 * s;
        let room = r[2] - 14.0 * s;
        match event.start.filter(|_| r[3] >= 38.0 * s) {
            Some(start) => {
                p.text(
                    &own(&event.title),
                    &p.f.small,
                    x,
                    r[1] + 3.0 * s,
                    ui.text,
                    room,
                );
                let words = planner::time_words(start, p.twelve);
                p.text(&words, &p.f.small, x, r[1] + 20.0 * s, ui.muted, room);
            }
            None => {
                p.text_mid(&own(&event.title), &p.f.small, x, r, ui.text, room);
            }
        }
        if let Some(hit) = hit {
            p.hit(r, hit);
        }
    }

    fn events_of(&self, day: Day) -> Option<&Vec<Event>> {
        let found = self.agenda.iter().find(|(of, _)| *of == day);
        found.map(|(_, events)| events)
    }

    /// In black beside the page: each day of `days` under its name, with the calendars' events and the tasks due
    /// at an hour, in order.
    fn draw_agenda(&self, page: &Painter, r: [f64; 4], days: &[(Day, String)]) {
        page.ink().black(r);
        page.hit(r, Hit::Scrim.not_scrim());
        let p = &page.on_island();
        let (s, ui) = (p.s, p.ui);
        let x = r[0] + SIDE * s;
        let room = r[2] - 2.0 * SIDE * s;
        let hours = 76.0 * s;
        let clip = [
            r[0],
            r[1] + 10.0 * s,
            r[2],
            f64::from(self.size.1) - r[1] - 10.0 * s,
        ];
        p.clip(clip);
        let whole = self.view == View::Calendar && self.period == MONTH;
        let mut y = r[1] + 26.0 * s;
        for (day, name) in days {
            p.text(name, &p.f.nav.strong, x, y, ui.text, room);
            y += 36.0 * s;
            // (when, its words, the line under them, the task)
            let mut all: Vec<(Option<u32>, String, String, Option<u32>)> = Vec::new();
            for event in self.events_of(*day).into_iter().flatten() {
                let long = event.start.zip(event.end).filter(|(a, b)| b > a);
                let long = long.map_or_else(String::new, |(a, b)| length_words(b - a));
                all.push((event.start, event.title.clone(), long, None));
            }
            for task in self
                .board
                .tasks
                .iter()
                .filter(|t| !t.done && t.due.is_some_and(|d| d.day == *day))
            {
                match task.due.and_then(|d| d.minute) {
                    Some(minute) => {
                        let due = tr("due then");
                        all.push((Some(minute), task.title.clone(), due, Some(task.id)));
                    }
                    // The month's page has room for a few a day: here they are all.
                    None if whole => {
                        all.push((None, task.title.clone(), String::new(), Some(task.id)));
                    }
                    None => {}
                }
            }
            all.sort_by_key(|(at, ..)| *at);
            if all.is_empty() {
                let words = if whole {
                    "Nothing that day."
                } else {
                    "Nothing at a set time."
                };
                y += p.wrapped(words, &p.f.body, x, y, room, ui.muted) + 26.0 * s;
                continue;
            }
            for (at, words, under, task) in all {
                let title = Text::lines(p.g, &words, &p.f.task, room - hours - 4.0 * s, 2);
                let tall = title.as_ref().map_or(20.0 * s, |t| t.height);
                let h = tall + if under.is_empty() { 0.0 } else { 18.0 * s };
                if let Some(id) = task {
                    let hit = Hit::AgendaTask(id);
                    let lit = [r[0] + 12.0 * s, y - 7.0 * s, r[2] - 24.0 * s, h + 14.0 * s];
                    p.ink().tint(lit, blocks::FIELD_RADIUS * s, p.state(hit));
                    p.hit(lit, hit);
                    p.ring_if(hit, lit, blocks::FIELD_RADIUS * s);
                }
                let when = at.map_or_else(|| tr("All day"), |m| planner::time_words(m, p.twelve));
                p.text(&when, &p.f.body, x, y, ui.muted, hours - 6.0 * s);
                if let Ok(title) = title {
                    let _ = title.draw(p.c, x + hours, y, ui.text);
                }
                p.text(
                    &under,
                    &p.f.small,
                    x + hours,
                    y + tall + 2.0 * s,
                    ui.muted,
                    room - hours,
                );
                y += h + 16.0 * s;
            }
            y += 10.0 * s;
        }
        p.unclip();
    }

    /// What could go into My day, in a block beside it.
    pub(super) fn draw_suggestions(&self, p: &Painter) {
        let s = p.s;
        // Over the page it is a lighter ground.
        let raised = self.panel_over().then(|| p.on_raised());
        let p = raised.as_ref().unwrap_or(p);
        let ui = p.ui;
        let r = self.side_rect();
        let h = f64::from(self.size.1);
        if self.panel_over() {
            self.scrim(p);
            p.ink().raised(r, blocks::BLOCK_RADIUS);
        } else {
            p.ink().block(r);
        }
        p.hit(r, Hit::Scrim.not_scrim());
        let x = r[0] + SIDE * s;
        let inner = r[2] - 2.0 * SIDE * s;
        let mut y = r[1] + 14.0 * s;
        let line = [x, y, inner, TOOL * s];
        p.text_mid(
            "Suggestions",
            &p.f.nav.block,
            x,
            line,
            ui.text,
            inner - 40.0 * s,
        );
        let close = [r[0] + r[2] - TOOL * s - 14.0 * s, y, TOOL * s, TOOL * s];
        p.button_icon(close, "isle-close-symbolic", Hit::Close);
        y += 40.0 * s;
        y += p.wrapped(
            "Overdue, due today and soon. Press + to add one to My day; nothing is added by itself.",
            &p.f.small,
            x,
            y,
            inner,
            ui.muted,
        ) + 10.0 * s;
        let today = p.now.day;
        let found = self.board.suggestions(today);
        if found.is_empty() {
            self.empty(p, [r[0], y, r[2]], "Nothing to suggest right now.", "");
            return;
        }
        p.clip([r[0], y, r[2], (h - y).max(0.0)]);
        let from = y;
        y -= self.panel_scroll;
        for task in found {
            let row = [r[0], y, r[2], ROW * s];
            let hit = Hit::Row(task.id);
            p.row_box(row, false, hit);
            p.hit(row, hit);
            let mut bits = self.bits(p, task, false, true);
            bits.truncate(2);
            let room = inner - 44.0 * s;
            let title = [x, y + 5.0 * s, room, 22.0 * s];
            p.text_mid(&own(&task.title), &p.f.task, x, title, ui.text, room);
            p.bits(&bits, x, y + 30.0 * s, room, 1, true);
            let d = 32.0 * s;
            let add = [r[0] + r[2] - SIDE * s - d + 4.0 * s, y + 10.0 * s, d, d];
            let hit = Hit::SuggestAdd(task.id);
            let ink = nav::push_box(p.c, add, Push::Plain, p.state(hit), &ui, s);
            p.icon(
                "isle-plus-symbolic",
                add[0] + 8.0 * s,
                add[1] + 8.0 * s,
                16.0 * s,
                ink,
            );
            p.hit(add, hit);
            p.ring_if(hit, add, d / 2.0);
            y += ROW * s;
        }
        p.unclip();
        let used = y + self.panel_scroll - from;
        self.most_panel.set((used - (h - from) + 16.0 * s).max(0.0));
    }

    /// The page dimmed behind what lies over it: a press there closes that.
    pub(super) fn scrim(&self, p: &Painter) {
        let r = [0.0, 0.0, f64::from(self.size.0), f64::from(self.size.1)];
        p.fill(r, 0.0, color(0.0, 0.0, 0.0, blocks::SCRIM));
        p.hit(r, Hit::Scrim);
    }

    /// Where what is open beside the page goes: at its right from its blocks' top to the window's bottom; over it in
    /// a window too narrow for both.
    pub(super) fn side_rect(&self) -> [f64; 4] {
        let s = self.scale();
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let past = h + PAST * s;
        if self.panel_over() {
            let width = self.panel_width();
            let top = BAR * s + 2.0 * s;
            return [w - width - 8.0 * s, top, width, past - top];
        }
        let width = self.panel_width();
        let top = self.block_top.get();
        [w - self.edge() - width, top, width, past - top]
    }
}

/// A card laid out.
struct Card {
    title: Option<Text>,
    bits: Vec<Bit>,
    lines: usize,
    at: CardPlaces,
}

/// "Today, Friday, January 1", or the date alone.
fn day_name(day: Day, p: &Painter) -> String {
    let long = planner::long_date(day, p.lang);
    match day.number() - p.now.day.number() {
        0 => format!("{}, {long}", tr("Today")),
        1 => format!("{}, {long}", tr("Tomorrow")),
        _ => sentence(&long),
    }
}

/// With a capital first letter.
fn sentence(words: &str) -> String {
    let mut letters = words.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    }
}

impl Painter<'_> {
    /// Behind a task: chosen, a breath of the accent; under the pointer, of the words' colour. From edge to edge of
    /// its block.
    pub(super) fn row_box(&self, r: [f64; 4], open: bool, hit: Hit) {
        if open {
            self.chosen(r, 0.0);
        } else {
            self.ink().tint(r, 0.0, self.state(hit));
        }
        self.row_ring(r, hit);
    }

    /// `r` with its upper corners past its top.
    fn above(&self, r: [f64; 4]) -> [f64; 4] {
        let more = 24.0 * self.s;
        [r[0], r[1] - more, r[2], r[3] + more]
    }

    /// The focus on a task's row: inside it, as rows touch.
    fn row_ring(&self, r: [f64; 4], hit: Hit) {
        let o = 3.0 * self.s;
        let ring = [r[0] + o, r[1] + o, r[2] - 2.0 * o, r[3] - 2.0 * o];
        self.ring_if(hit, ring, blocks::ROW_RADIUS * self.s);
    }

    /// `bits` one after another from (`x`, `y`), over `most` lines at most; how many lines, and where the last ends.
    fn bits(
        &self,
        bits: &[Bit],
        x: f64,
        y: f64,
        width: f64,
        most: usize,
        draw: bool,
    ) -> (usize, f64) {
        if bits.is_empty() {
            return (0, 0.0);
        }
        let s = self.s;
        let (mut at, mut line) = (0.0, 0);
        for bit in bits {
            let icon = if bit.icon.is_some() { 13.0 * s } else { 0.0 };
            let between = if bit.icon.is_some() && !bit.words.is_empty() {
                5.0 * s
            } else {
                0.0
            };
            let whole = icon + between + self.measure(&bit.words, &self.f.small);
            if at > 0.0 && at + whole > width {
                if line + 1 == most {
                    break;
                }
                at = 0.0;
                line += 1;
            }
            let r = [x + at, y + line as f64 * 20.0 * s, width, 18.0 * s];
            if draw {
                if let Some(name) = bit.icon {
                    self.icon(name, r[0], r[1] + 2.5 * s, icon, bit.ink);
                }
                let from = r[0] + icon + between;
                let room = width - at - icon - between;
                self.text_mid(&bit.words, &self.f.small, from, r, bit.ink, room);
            }
            at += whole.min(width) + 12.0 * s;
        }
        (line + 1, (at - 12.0 * s).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_at_one_hour_stands_side_by_side() {
        assert_eq!(lanes(&[]), []);
        assert_eq!(lanes(&[(0., 10.), (10., 20.)]), [(0, 1), (0, 1)]);
        assert_eq!(lanes(&[(0., 10.), (0., 10.)]), [(0, 2), (1, 2)]);
        // The third begins when the first has ended, while the second goes on.
        assert_eq!(
            lanes(&[(10., 20.), (0., 10.), (5., 30.), (40., 50.)]),
            [(0, 2), (0, 2), (1, 2), (0, 1)]
        );
    }

    #[test]
    fn a_row_s_parts_stand_in_order_and_the_times_go_first_in_a_narrow_block() {
        for s in [1.0, 1.25, 1.5, 2.0] {
            let wide = RowPlaces::new(220.0 * s, 854.0 * s, s);
            // As the picture of the look has them.
            assert_eq!(wide.time, Some(244.0 * s));
            assert_eq!(wide.check, 310.0 * s);
            assert_eq!(wide.title, 342.0 * s);
            let close = RowPlaces::new(20.0 * s, 480.0 * s, s);
            assert_eq!(close.time, None);
            for (at, x, w) in [(wide, 220.0, 854.0), (close, 20.0, 480.0)] {
                assert!(at.check >= x * s && at.check < at.title && at.title < at.more);
                assert!(at.more + 28.0 * s <= (x + w) * s);
            }
        }
    }

    #[test]
    fn a_card_is_as_tall_as_what_it_holds() {
        for s in [1.0, 1.5] {
            let bare = CardPlaces::new(20.0 * s, 0.0, s);
            assert_eq!(bare.height, 44.0 * s);
            let full = CardPlaces::new(40.0 * s, 24.0 * s, s);
            assert!(full.details >= 52.0 * s);
            assert_eq!(full.height, full.details + 36.0 * s);
            let head = (COLUMN_HEAD + COLUMN_ADD) * s;
            let all = column_height(head, [bare.height, full.height].into_iter(), s);
            assert_eq!(all, head + bare.height + full.height + COLUMN_FOOT * s);
        }
    }

    #[test]
    fn how_long_an_event_is_is_said_in_hours_and_minutes() {
        assert!(length_words(30).starts_with("30 "));
        assert!(length_words(60).starts_with("1 "));
        assert_eq!(length_words(90).split(' ').count(), 4);
    }
}
