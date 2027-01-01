// SPDX-License-Identifier: GPL-3.0-or-later

//! What is dragged in the Tasks window, and where it may be let go: a task (among its list's or column's, to another
//! column, day, hour or list, into My day), a step of the open task, a list or a space in the menu, and files from
//! Explorer onto a task. Every place says beforehand what will happen: a line where it goes between two, a frame
//! round what takes it. A board's columns are dragged by themselves (`ColumnDrag`).

use windows::Win32::Foundation::{HWND, POINT, POINTL};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::{
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
use windows::core::{Ref, Result, implement};

use super::{BAR, COLUMN_TIMER, Hit, Painter, RADIUS, Side, TasksWindow, inside, tr};
use crate::calendar::Day;
use crate::planner::{self, Due, View};
use crate::win::shelf::os::{Carried, carried};
use crate::win::with_app;

/// What is held.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Held {
    Task(u32),
    /// A step of the open task: its place, and its words.
    Step(usize, String),
    Space(String),
    /// A list in its place among its space's, or among the pinned ones.
    List(u32),
    Pinned(u32),
}

/// Where a task can be let go, as drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Zone {
    Column(usize),
    /// A day's block, or a group of a list seen by date (today's block takes the overdue).
    Day(Day),
    /// "Overdue": nothing is put there, what is there can be taken away.
    Overdue,
    /// "Upcoming": no one day.
    Later,
    NoDate,
    /// A list in the order made by hand.
    Order,
    /// A person's or a priority's group of a list: an order is made within it, and a drag takes nothing into it.
    Group,
    /// The calendar: an hour of a day, or the day without a time.
    Slot(Day, Option<u32>),
    /// The pinned lists (for those alone).
    Pinned,
}

type Gap = (Option<u32>, Option<u32>);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Landing {
    List(u32),
    MyDay,
    Due(Option<Due>),
    Column(usize, Option<Gap>),
    Order(Gap),
    Step(usize),
    Space(usize),
    Place(usize),
    Pinned(usize),
    /// Among its own, where the order is by date: said, not done.
    Sorted,
}

/// What letting go would do, and how it shows.
struct Mark {
    landing: Landing,
    area: Option<[f64; 4]>,
    line: Option<[f64; 4]>,
}

/// Rows with their places among the rest: the place `y` is at, and where the line goes.
fn slot(rows: &mut [([f64; 4], usize)], y: f64, gap: f64) -> Option<(usize, f64)> {
    rows.sort_by(|a, b| a.0[1].total_cmp(&b.0[1]));
    match rows.iter().find(|(r, _)| y < r[1] + r[3] / 2.0) {
        Some((r, at)) => Some((*at, r[1] - gap)),
        None => rows.last().map(|(r, at)| (at + 1, r[1] + r[3] + gap)),
    }
}

impl TasksWindow {
    pub(super) fn zone(&self, p: &Painter, r: [f64; 4], zone: Zone) {
        if let Some(r) = p.in_clip(r) {
            self.zones.borrow_mut().push((r, zone));
        }
    }

    /// Where the rail ends, the drawer's in a narrow window while it is open.
    fn menu_reach(&self) -> f64 {
        self.rail_width(self.menu_over && self.narrow())
    }

    pub(super) fn held_task(&self) -> Option<u32> {
        match self.dragging {
            Some(Held::Task(id)) => Some(id),
            _ => None,
        }
    }

    /// What was pressed, once the pointer has gone far enough with it.
    pub(super) fn pick_up(&mut self) -> bool {
        let held = match self.pressed {
            Some(Hit::Row(_)) if self.picking() => return false,
            Some(Hit::Row(id)) if self.board.task_writable(id) => Held::Task(id),
            Some(Hit::SubCheck(i) | Hit::SubTitle(i)) => {
                let Side::Task(id) = self.side else {
                    return false;
                };
                if !self.board.task_writable(id) {
                    return false;
                }
                self.finish_edit(true);
                let Some(step) = self.board.task(id).and_then(|t| t.subtasks.get(i)) else {
                    return false;
                };
                Held::Step(i, step.title.clone())
            }
            Some(Hit::Workspace(i)) if self.board.menu.is_some() => {
                let Some(id) = self.board.shared_spaces().get(i).map(|s| s.id.clone()) else {
                    return false;
                };
                Held::Space(id)
            }
            Some(Hit::Nav(View::List(id))) => {
                let (x, y) = self.press_at;
                let pinned = self
                    .zones
                    .borrow()
                    .iter()
                    .any(|(r, z)| *z == Zone::Pinned && inside(*r, x, y));
                if pinned && self.board.menu.is_some() {
                    Held::Pinned(id)
                } else if !pinned && self.board.list_movable(id) {
                    Held::List(id)
                } else {
                    return false;
                }
            }
            _ => return false,
        };
        self.dragging = Some(held);
        self.hover = None;
        self.toast = None;
        unsafe {
            SetTimer(Some(self.hwnd), COLUMN_TIMER, 20, None);
        }
        true
    }

    /// Lets go of what is held without doing anything; whether something was.
    pub(super) fn put_down(&mut self) -> Option<Held> {
        let held = self.dragging.take()?;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), COLUMN_TIMER);
        }
        Some(held)
    }

    /// Held near an edge, what is under it scrolls.
    pub(super) fn drag_tick(&mut self) -> bool {
        let Some(held) = &self.dragging else {
            return false;
        };
        let s = self.scale();
        let (x, y) = self.pointer;
        let h = f64::from(self.size.1);
        let step = |top: f64, bottom: f64| {
            if y < top + 34.0 * s && y > top - 60.0 * s {
                -9.0 * s
            } else if y > bottom - 34.0 * s {
                9.0 * s
            } else {
                0.0
            }
        };
        let turn = |now: &mut f64, by: f64, most: f64| {
            let before = *now;
            *now = (before + by).clamp(0.0, most.max(0.0));
            before != *now
        };
        let in_menu = x < self.menu_reach() && !self.full_task();
        if matches!(held, Held::Step(..)) {
            let r = self.panel_rect.get();
            return turn(
                &mut self.panel_scroll,
                step(r[1], r[1] + r[3]),
                self.most_panel.get(),
            );
        }
        if in_menu {
            let by = step(BAR * s, h);
            return turn(&mut self.menu_scroll, by, self.most_menu.get());
        }
        if self.held_task().is_none() {
            return false;
        }
        let by = step(self.block_top.get() + 60.0 * s, h);
        let mut changed = turn(&mut self.scroll, by, self.most_scroll.get());
        let toward = self.pan_toward(x);
        if self.strip.get().limit > 0.0 && toward != 0.0 {
            changed |= self.pan_to(self.pan.get() + toward * 12.0 * s);
        }
        changed
    }

    /// Whether the row of `id` is in sight in `r`.
    fn within(&self, r: [f64; 4], id: u32) -> bool {
        let own = self.rect_of(Hit::Row(id));
        inside(r, own[0] + own[2] / 2.0, own[1] + own[3] / 2.0)
    }

    /// Between which two of the tasks drawn in `r` the pointer is, and where the line goes; none where the task is.
    fn gap(&self, r: [f64; 4], id: u32) -> Option<(Gap, Option<[f64; 4]>)> {
        let (_, y) = self.pointer;
        let mut rows: Vec<([f64; 4], u32)> = self
            .targets
            .borrow()
            .iter()
            .filter_map(|(at, hit)| match hit {
                Hit::Row(task) if inside(r, at[0] + at[2] / 2.0, at[1] + at[3] / 2.0) => {
                    Some((*at, *task))
                }
                _ => None,
            })
            .collect();
        rows.sort_by(|a, b| a.0[1].total_cmp(&b.0[1]));
        let own = rows.iter().position(|(_, task)| *task == id);
        rows.retain(|(_, task)| *task != id);
        let at = rows
            .iter()
            .take_while(|(r, _)| r[1] + r[3] / 2.0 <= y)
            .count();
        if own == Some(at) {
            return None;
        }
        let prev = at.checked_sub(1).and_then(|i| rows.get(i));
        let next = rows.get(at);
        let s = self.scale();
        // Rows touch: the line is on the edge between two, clear of their block's sides.
        let side = 16.0 * s;
        let line = match (prev, next) {
            (_, Some((r, _))) => Some([r[0] + side, r[1] - 1.5 * s, r[2] - 2.0 * side, 3.0 * s]),
            (Some((r, _)), None) => Some([
                r[0] + side,
                r[1] + r[3] - 1.5 * s,
                r[2] - 2.0 * side,
                3.0 * s,
            ]),
            _ => None,
        };
        Some(((prev.map(|p| p.1), next.map(|n| n.1)), line))
    }

    fn task_mark(&self, id: u32) -> Option<Mark> {
        let task = self.board.task(id)?;
        let (x, y) = self.pointer;
        let area = |landing, r| {
            Some(Mark {
                landing,
                area: Some(r),
                line: None,
            })
        };
        let said = |landing| {
            Some(Mark {
                landing,
                area: None,
                line: None,
            })
        };
        match self.hit_at(x, y) {
            Some(Hit::Nav(View::List(list))) => {
                let local = self.board.local_lists();
                let takes = list != task.list
                    && self.board.writable(list)
                    && local.contains(&list) == local.contains(&task.list);
                return takes
                    .then(|| {
                        area(
                            Landing::List(list),
                            self.rect_of(Hit::Nav(View::List(list))),
                        )
                    })
                    .flatten();
            }
            Some(Hit::Nav(View::MyDay)) => {
                return (!task.my_day && self.board.may_plan_my_day(id))
                    .then(|| area(Landing::MyDay, self.rect_of(Hit::Nav(View::MyDay))))
                    .flatten();
            }
            _ => {}
        }
        if x < self.menu_reach() {
            return None;
        }
        let (r, zone) = self
            .zones
            .borrow()
            .iter()
            .rev()
            .find(|(r, z)| *z != Zone::Pinned && inside(*r, x, y))
            .copied()?;
        // Where the order is by date, a task among its own stays: that is said, if an order can be made here.
        let sorted = || {
            self.board
                .may_order(self.view)
                .then(|| said(Landing::Sorted))
                .flatten()
        };
        let on = |day| {
            Some(Due {
                day,
                minute: task.due.and_then(|d| d.minute),
            })
        };
        let today = super::now().day;
        match zone {
            Zone::Column(i) if self.board.by_hand(self.view) => {
                let gap = self.gap(r, id);
                if gap.is_none() && i == task.column {
                    return None;
                }
                let (gap, line) = gap.unwrap_or(((None, None), None));
                Some(Mark {
                    landing: Landing::Column(i, Some(gap)),
                    area: (i != task.column).then_some(r),
                    line,
                })
            }
            Zone::Column(i) if i != task.column => area(Landing::Column(i, None), r),
            Zone::Group if !self.within(r, id) => None,
            Zone::Group | Zone::Order if !self.board.by_hand(self.view) => sorted(),
            Zone::Order | Zone::Group => {
                let (gap, line) = self.gap(r, id)?;
                Some(Mark {
                    landing: Landing::Order(gap),
                    area: None,
                    line,
                })
            }
            Zone::Day(day) => {
                // Next 7 days has the overdue in today's block; a list has them apart, and lets go of them there.
                // The month's page: put back where it was, nothing is said.
                let pages = match self.view {
                    View::Calendar => true,
                    View::List(list) => self.look(list) == planner::BoardLook::Calendar,
                    _ => false,
                };
                if pages {
                    return (task.due.map(|d| d.day) != Some(day))
                        .then(|| area(Landing::Due(on(day)), r))
                        .flatten();
                }
                let kept = self.view == View::Next7 || task.done;
                let same = task
                    .due
                    .is_some_and(|d| d.day == day || (kept && day == today && d.day < today));
                // In My day, what has no date or another one is among today's already.
                let picked = self.view == View::MyDay
                    && day == today
                    && task.due.is_none_or(|d| d.day >= today);
                if same || picked {
                    sorted()
                } else {
                    area(Landing::Due(on(day)), r)
                }
            }
            Zone::NoDate if task.due.is_some() => area(Landing::Due(None), r),
            Zone::Slot(day, None) => {
                let due = Due { day, minute: None };
                (task.due != Some(due))
                    .then(|| area(Landing::Due(Some(due)), r))
                    .flatten()
            }
            Zone::Slot(day, Some(hour)) => {
                let late = y > r[1] + r[3] / 2.0;
                let due = Due {
                    day,
                    minute: Some(hour * 60 + if late { 30 } else { 0 }),
                };
                let half = [
                    r[0],
                    r[1] + if late { r[3] / 2.0 } else { 0.0 },
                    r[2],
                    r[3] / 2.0,
                ];
                (task.due != Some(due))
                    .then(|| area(Landing::Due(Some(due)), half))
                    .flatten()
            }
            Zone::Overdue if !task.due.is_some_and(|d| d.day < today && !task.done) => None,
            Zone::Column(_) | Zone::NoDate | Zone::Later | Zone::Overdue => sorted(),
            Zone::Pinned => None,
        }
    }

    fn mark(&self) -> Option<Mark> {
        let s = self.scale();
        let (x, y) = self.pointer;
        // Its place among the others, itself left out.
        let without = |at: usize, own: usize| if at > own { at - 1 } else { at };
        let reach = self.menu_reach();
        let menu = [30.0 * s, 0.0, reach - 40.0 * s, 3.0 * s];
        let lined = |landing, at: f64, r: [f64; 4]| {
            Some(Mark {
                landing,
                area: None,
                line: Some([r[0], at - 1.5 * s, r[2], 3.0 * s]),
            })
        };
        match self.dragging.as_ref()? {
            Held::Task(id) => self.task_mark(*id),
            Held::Step(from, _) => {
                if !inside(self.panel_rect.get(), x, y) {
                    return None;
                }
                let mut wide: Option<[f64; 4]> = None;
                let mut rows = Vec::new();
                for (r, hit) in self.targets.borrow().iter() {
                    match hit {
                        Hit::SubCheck(i) if i != from => rows.push((*r, without(*i, *from))),
                        Hit::SubTitle(_) => wide = Some(*r),
                        _ => {}
                    }
                }
                let (to, at) = slot(&mut rows, y, 0.0)?;
                (to != *from)
                    .then(|| lined(Landing::Step(to), at, wide?))
                    .flatten()
            }
            Held::Space(id) => {
                if x > reach {
                    return None;
                }
                let spaces = self.board.shared_spaces();
                let own = spaces.iter().position(|s| s.id == *id)?;
                let mut rows = Vec::new();
                let mut foot = 0.0_f64;
                for (r, hit) in self.targets.borrow().iter() {
                    match hit {
                        Hit::Workspace(i) if *i != own => rows.push((*r, without(*i, own))),
                        Hit::Nav(View::List(_)) | Hit::NewTeamList(_) | Hit::EmptyList(_) => {}
                        _ => continue,
                    }
                    if r[1] + r[3] < f64::from(self.size.1) {
                        foot = foot.max(r[1] + r[3]);
                    }
                }
                let (to, at) = slot(&mut rows, y, 5.0 * s)?;
                let last = to + 1 == spaces.len();
                (to != own)
                    .then(|| {
                        let at = if last { foot + 4.0 * s } else { at };
                        lined(Landing::Space(to), at, menu)
                    })
                    .flatten()
            }
            Held::List(id) | Held::Pinned(id) => {
                if x > reach {
                    return None;
                }
                let pinned = matches!(self.dragging, Some(Held::Pinned(_)));
                let space = &self.board.list(*id)?.space;
                let ids: Vec<u32> = if pinned {
                    self.board.pinned_lists().iter().map(|l| l.id).collect()
                } else {
                    let all = self.board.lists.iter();
                    all.filter(|l| l.space == *space).map(|l| l.id).collect()
                };
                let own = ids.iter().position(|one| one == id)?;
                let zones = self.zones.borrow();
                let among = |r: &[f64; 4]| {
                    zones.iter().any(|(z, zone)| {
                        *zone == Zone::Pinned && inside(*z, r[0] + 1.0, r[1] + 1.0)
                    })
                };
                let mut rows = Vec::new();
                for (r, hit) in self.targets.borrow().iter() {
                    if let Hit::Nav(View::List(one)) = hit
                        && one != id
                        && among(r) == pinned
                        && let Some(at) = ids.iter().position(|id| id == one)
                    {
                        rows.push((*r, without(at, own)));
                    }
                }
                let (to, at) = slot(&mut rows, y, s)?;
                let landing = if pinned {
                    Landing::Pinned(to)
                } else {
                    Landing::Place(to)
                };
                (to != own).then(|| lined(landing, at, menu)).flatten()
            }
        }
    }

    /// The button let go over it: what the mark said.
    pub(super) fn land(&mut self) {
        let mark = self.mark();
        let Some(held) = self.put_down() else {
            return;
        };
        let Some(Mark { landing, .. }) = mark else {
            return;
        };
        // While it was held, the person may have become one who only looks.
        let task = match (&held, self.side) {
            (Held::Task(id), _) => Some(*id),
            (Held::Step(..), Side::Task(id)) => Some(id),
            _ => None,
        };
        if task.is_some_and(|id| !self.board.task_writable(id)) {
            self.toast = Some(tr("You can no longer change this task"));
            return;
        }
        let was = task.and_then(|id| Some((id, self.board.placed(id)?)));
        let moved = |name: &str| Some(format!("{} \u{2192} {}", tr("Moved"), tr(name)));
        let request = crate::win::tasks_hub::new_id();
        let now_ms = crate::win::tasks_hub::now_ms();
        match (held, landing) {
            (Held::Task(id), Landing::List(list)) => {
                if self.board.move_to(id, list) {
                    let name = self.board.list(list).map(|l| l.name.clone());
                    self.toast = moved(&name.unwrap_or_default());
                }
            }
            (Held::Task(id), Landing::MyDay) => {
                self.change_my_day(id, Some(true));
                self.toast = moved("My day");
            }
            (Held::Task(id), Landing::Due(due)) => {
                if let Some(task) = self.board.task_mut(id) {
                    task.set_due(due);
                }
                let words = due.map_or_else(
                    || tr("No date"),
                    |due| {
                        planner::due_words(due, super::now().day, super::lang(), self.twelve.get())
                    },
                );
                self.toast = moved(&words);
            }
            (Held::Task(id), Landing::Column(column, gap)) => {
                let from = self.board.task(id).map(|t| t.column);
                if let Some(gap) = gap.filter(|gap| *gap != (None, None)) {
                    self.board.put_between(id, self.view, gap, now_ms, request);
                }
                if from != Some(column) {
                    self.enter_column(id, column);
                }
            }
            (Held::Task(id), Landing::Order(gap)) => {
                self.board.put_between(id, self.view, gap, now_ms, request);
            }
            (Held::Task(_), Landing::Sorted) => {
                let by_priority = self.board.sort_of(self.view) == crate::planner::Sort::Priority;
                self.toast = Some(tr(if by_priority {
                    "Tasks are sorted by priority here. To arrange them yourself, choose \u{201C}Own order\u{201D} above"
                } else {
                    "Tasks are sorted by date here. To arrange them yourself, press \u{201C}Own order\u{201D} above"
                }));
            }
            (Held::Step(from, title), Landing::Step(to)) => {
                if let Side::Task(id) = self.side
                    && self
                        .board
                        .task(id)
                        .and_then(|t| t.subtasks.get(from))
                        .is_some_and(|s| s.title == title)
                {
                    self.board.move_step(id, from, to);
                }
            }
            (Held::Space(id), Landing::Space(to)) => self.board.place_space(&id, to),
            (Held::List(id), Landing::Place(to)) => {
                self.board.place_list(id, to);
            }
            (Held::Pinned(id), Landing::Pinned(to)) => self.board.place_pinned_list(id, to),
            _ => {}
        }
        if let Some((id, was)) = was {
            self.offer_back(id, was);
        }
    }

    /// The keyboard's way to the next column, left or right.
    pub(super) fn step_column(&mut self, right: bool) -> bool {
        let (Some(Hit::Row(id)), Some(list)) = (self.focus, self.board_shown()) else {
            return false;
        };
        let count = self.board.list(list).map_or(0, |l| l.columns.len());
        let Some(was) = self
            .board
            .placed(id)
            .filter(|_| self.board.task_writable(id))
        else {
            return false;
        };
        let Some(from) = self.board.task(id).map(|t| t.column) else {
            return false;
        };
        let to = if right {
            from + 1
        } else {
            from.wrapping_sub(1)
        };
        if to < count {
            self.enter_column(id, to);
            self.offer_back(id, was);
            self.show_column(to);
        }
        true
    }

    fn enter_column(&mut self, id: u32, column: usize) {
        let finished = self.board.put_in_column(id, column);
        let Some(task) = self.board.task(id) else {
            return;
        };
        let (list, title) = (task.list, task.title.clone());
        let next = task.next_due(super::now().day);
        let name = self
            .board
            .list(list)
            .and_then(|l| l.columns.get(column))
            .map(|c| c.name.clone())
            .unwrap_or_default();
        self.toast = Some(match finished {
            Some(done) => super::finished_words(done, &title, next),
            None => format!("{} \u{2192} {}", tr("Moved"), tr(&name)),
        });
    }

    /// Moved from `was`, if it was: said with an Undo.
    pub(super) fn offer_back(&mut self, id: u32, was: planner::Placed) {
        if let Some(is) = self.board.placed(id).filter(|is| *is != was) {
            let words = self.toast.take().unwrap_or_else(|| tr("Moved"));
            self.undos
                .push_move(words, vec![(was, is)], std::time::Instant::now());
            self.arm_undo_timer();
        }
    }

    /// The keyboard's way: the focused task or step one place up or down.
    pub(super) fn step_place(&mut self, down: bool) -> bool {
        let id = match (self.focus, self.side) {
            (Some(Hit::Row(id)), _)
            | (Some(Hit::SubCheck(_) | Hit::SubTitle(_)), Side::Task(id)) => id,
            _ => return false,
        };
        let was = self.board.placed(id);
        let took = self.step_by(down);
        if let Some(was) = was {
            self.toast = None;
            self.offer_back(id, was);
        }
        took
    }

    fn step_by(&mut self, down: bool) -> bool {
        match self.focus {
            Some(Hit::Row(id)) if self.board.by_hand(self.view) && self.board.task_writable(id) => {
                let mut rows: Vec<([f64; 4], u32)> = Vec::new();
                for (r, hit) in self.targets.borrow().iter() {
                    if let Hit::Row(task) = hit {
                        rows.push((*r, *task));
                    }
                }
                let Some(own) = rows.iter().find(|(_, t)| *t == id).map(|(r, _)| *r) else {
                    return false;
                };
                rows.retain(|(r, _)| (r[0] - own[0]).abs() < 1.0);
                // Among its own group's.
                let by = self.grouping();
                let part = |id| self.board.task(id).map(|t| self.board.part_of(t, by));
                let mine = part(id);
                rows.retain(|(_, t)| part(*t) == mine);
                rows.sort_by(|a, b| a.0[1].total_cmp(&b.0[1]));
                let at = rows.iter().position(|(_, t)| *t == id).unwrap_or(0);
                let beside = if down {
                    Some(at + 1)
                } else {
                    at.checked_sub(1)
                };
                let Some((_, beside)) = beside.and_then(|i| rows.get(i)) else {
                    return true;
                };
                let gap = if down {
                    (Some(*beside), None)
                } else {
                    (None, Some(*beside))
                };
                let request = crate::win::tasks_hub::new_id();
                let now_ms = crate::win::tasks_hub::now_ms();
                self.board.put_between(id, self.view, gap, now_ms, request);
                true
            }
            Some(hit @ (Hit::SubCheck(i) | Hit::SubTitle(i))) => {
                let Side::Task(id) = self.side else {
                    return false;
                };
                let to = if down { i + 1 } else { i.wrapping_sub(1) };
                if self.board.move_step(id, i, to) {
                    self.focus = Some(match hit {
                        Hit::SubCheck(_) => Hit::SubCheck(to),
                        _ => Hit::SubTitle(to),
                    });
                }
                true
            }
            _ => false,
        }
    }

    /// Over everything: where what is held would go, what takes the files, and what is held under the pointer.
    pub(super) fn draw_drag(&self, p: &Painter) {
        let (s, ui) = (p.s, p.ui);
        let soft = |mut ink: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F, a| {
            ink.a = a;
            ink
        };
        if let Some(id) = self.file_over {
            let r = if self.side == Side::Task(id) && self.panel_rect.get()[2] > 0.0 {
                self.panel_rect.get()
            } else {
                self.rect_of(Hit::Row(id))
            };
            p.fill(r, RADIUS * s, soft(ui.accent, 0.12));
            p.stroke_width(r, RADIUS * s, ui.accent, 2.0 * s);
            let words = tr("Drop the files to add them to the task");
            let wide = (p.measure(&words, &p.f.body) + 32.0 * s).min(r[2]);
            let at = [
                r[0] + (r[2] - wide) / 2.0,
                r[1] + (r[3] - 34.0 * s) / 2.0,
                wide,
                34.0 * s,
            ];
            p.fill(at, 17.0 * s, ui.accent);
            p.text_mid(
                &words,
                &p.f.body,
                at[0] + 16.0 * s,
                at,
                ui.on_accent,
                wide - 28.0 * s,
            );
        }
        let Some(held) = &self.dragging else {
            return;
        };
        // What is held shows pale where it was.
        let own = match held {
            Held::Task(id) => Some(Hit::Row(*id)),
            Held::Step(i, _) => Some(Hit::SubTitle(*i)),
            Held::Space(id) => {
                let spaces = self.board.shared_spaces();
                spaces.iter().position(|s| s.id == *id).map(Hit::Workspace)
            }
            Held::List(_) | Held::Pinned(_) => None,
        };
        if let Some(own) = own {
            for (r, hit) in self.targets.borrow().iter() {
                if *hit == own {
                    p.fill(*r, RADIUS * s, soft(ui.background, 0.6));
                }
            }
        }
        let mut when = String::new();
        if let Some(mark) = self.mark() {
            // In the calendar, the day and the hour it would have: too fine to be read off the grid.
            if self.view == View::Calendar
                && let Landing::Due(Some(due)) = mark.landing
            {
                let words = planner::due_words(due, p.now.day, p.lang, p.twelve);
                when = format!("{words} \u{2022} ");
            }
            if let Some(r) = mark.area {
                p.fill(r, RADIUS * s, soft(ui.accent, 0.1));
                p.stroke_width(r, RADIUS * s, ui.accent, 2.0 * s);
            }
            if let Some(r) = mark.line {
                p.fill(r, r[3] / 2.0, ui.accent);
            }
        }
        let title = match held {
            Held::Task(id) => self.board.task(*id).map(|t| crate::win::ru::own(&t.title)),
            Held::Step(_, title) => Some(title.clone()),
            Held::Space(id) => Some(self.board.space_name(id)),
            Held::List(id) | Held::Pinned(id) => self
                .board
                .list(*id)
                .map(|l| crate::win::ru::list_name(&l.name)),
        };
        self.draw_held(p, &(when + &title.unwrap_or_default()));
    }

    pub(super) fn draw_held(&self, p: &Painter, title: &str) {
        let (s, ui) = (p.s, p.ui);
        let (x, y) = self.pointer;
        // Beside the pointer, so that the line it points at stays in sight.
        let wide = (p.measure(title, &p.f.task) + 32.0 * s).clamp(120.0 * s, 360.0 * s);
        let left = (x + 12.0 * s).min(f64::from(self.size.0) - wide - 8.0 * s);
        let r = [left, y + 8.0 * s, wide, 44.0 * s];
        p.ink().raised(r, 14.0);
        p.stroke_width(r, 14.0 * s, ui.accent, 1.5 * s);
        let most = r[2] - 32.0 * s;
        p.text_mid(title, &p.f.task, r[0] + 16.0 * s, r, ui.text, most);
    }

    // Files

    /// The task files let go at (`x`, `y`) are added to: the open one, or a row's or card's.
    fn files_at(&self, x: f64, y: f64) -> Option<u32> {
        if self.over.is_some() || !self.board.online {
            return None;
        }
        let open = match self.side {
            Side::Task(id) if inside(self.panel_rect.get(), x, y) => Some(id),
            _ => None,
        };
        open.or_else(|| {
            self.targets
                .borrow()
                .iter()
                .rev()
                .take_while(|(_, hit)| *hit != Hit::Scrim)
                .find_map(|(r, hit)| match hit {
                    Hit::Row(id) if inside(*r, x, y) => Some(*id),
                    _ => None,
                })
        })
        .filter(|id| self.takes_files(*id))
    }

    pub(super) fn takes_files(&self, id: u32) -> bool {
        self.board.online
            && self.board.task_writable(id)
            && self
                .board
                .task(id)
                .is_some_and(|t| !t.hub.is_empty() && !self.board.local_lists().contains(&t.list))
    }

    /// Files held over the window (`None`: gone from it); whether what shows changed.
    pub fn files_over(&mut self, at: Option<(f64, f64)>) -> bool {
        let over = at.and_then(|(x, y)| self.files_at(x, y));
        // Let go over the note, they are put in its words.
        self.file_note = over.is_some_and(|id| self.side == Side::Task(id))
            && at.is_some_and(|(x, y)| inside(self.noted.sheet.get(), x, y));
        let changed = self.file_over != over;
        self.file_over = over;
        changed
    }

    pub fn files_taken(&self) -> bool {
        self.file_over.is_some()
    }

    /// Files let go over the task last said to take them.
    pub fn files_drop(&mut self, paths: Vec<String>) -> bool {
        let note = std::mem::take(&mut self.file_note);
        self.file_over
            .take()
            .is_some_and(|id| self.attach(id, paths, note))
    }

    /// Files added to a task: one after another, each told by the hub once it is there.
    pub(super) fn attach(&mut self, id: u32, paths: Vec<String>, note: bool) -> bool {
        if !self.takes_files(id) {
            return false;
        }
        let Some(task) = self.board.task(id).map(|t| t.hub.clone()) else {
            return false;
        };
        let files: Vec<std::path::PathBuf> = paths
            .into_iter()
            .map(std::path::PathBuf::from)
            .filter(|path| path.is_file())
            .collect();
        self.toast = Some(match files.as_slice() {
            [] => tr("A folder can\u{2019}t be added. Add the files in it"),
            [one] => {
                let name = one.file_name().map(|n| n.to_string_lossy().into_owned());
                format!(
                    "{} \u{201C}{}\u{201D}\u{2026}",
                    tr("Sending"),
                    name.unwrap_or_default()
                )
            }
            many => format!("{} {}\u{2026}", tr("Sending files:"), many.len()),
        });
        let any = !files.is_empty();
        for path in files {
            let size = path.metadata().map_or(0, |file| file.len());
            self.board.uploads.add(task.clone(), path, note, size);
        }
        self.board.send_files();
        any
    }
}

/// The window as a place to drop files on.
#[implement(IDropTarget)]
pub struct Target {
    hwnd: HWND,
}

// OLE calls it only on the thread that registered it, the window's.
unsafe impl Send for Target {}
unsafe impl Sync for Target {}

impl Target {
    pub fn new(hwnd: HWND) -> Self {
        Self { hwnd }
    }

    fn over(&self, at: Option<&POINTL>, files: bool) -> DROPEFFECT {
        let at = at.filter(|_| files).map(|at| self.inside(at));
        if with_app(|app| app.tasks_files_over(at)).unwrap_or(false) {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        }
    }

    fn inside(&self, at: &POINTL) -> (f64, f64) {
        let mut point = POINT { x: at.x, y: at.y };
        unsafe {
            let _ = ScreenToClient(self.hwnd, &mut point);
        }
        (f64::from(point.x), f64::from(point.y))
    }
}

fn answer(out: *mut DROPEFFECT, effect: DROPEFFECT) {
    if !out.is_null() {
        unsafe { *out = effect };
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let files = matches!(data.as_ref().map(carried), Some(Carried::Files(f)) if !f.is_empty());
        FILES.with(|held| held.set(files));
        answer(effect, self.over(Some(at), files));
        Ok(())
    }

    fn DragOver(
        &self,
        _keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        answer(
            effect,
            self.over(Some(at), FILES.with(std::cell::Cell::get)),
        );
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.over(None, false);
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let mut done = DROPEFFECT_NONE;
        if let Some(Carried::Files(paths)) = data.as_ref().map(carried) {
            let at = self.inside(at);
            if with_app(|app| app.tasks_files_drop(paths, at)).unwrap_or(false) {
                done = DROPEFFECT_COPY;
            }
        }
        self.over(None, false);
        answer(effect, done);
        Ok(())
    }
}

thread_local! {
    /// Whether what is held over the window now is files.
    static FILES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::*;
    use super::*;
    use crate::planner::Ask;
    use crate::win::shelf::tests::{picture, run_for};
    use crate::win::{App, with_app};

    // Everything that is dragged, dragged with the pointer's own calls, on made-up tasks. Its pictures are looked at.
    #[test]
    #[ignore = "needs a desktop: ONDAERO_TEST_HOME"]
    fn everything_dragged_lands_where_it_shows() {
        let home = std::path::PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap());
        let dir = crate::win::paths::roaming();
        assert!(dir.starts_with(&home));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            r#"{"language": "russian", "check_updates": false, "voice_assistant": false, "clipboard_history": false}"#,
        )
        .unwrap();
        unsafe {
            crate::win::RoInitialize(crate::win::RO_INIT_SINGLETHREADED).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let app = crate::win::start().unwrap();
            crate::win::APP.with(|slot| *slot.borrow_mut() = Some(app));
        }
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
        };
        with_app(App::open_tasks);
        let today = now().day;
        let day = |n: i64| today.add(n).key();
        window(&mut |w| {
            let clock = planner::Clock {
                at_of: &|_| None,
                ms_of: &|_| None,
                today,
            };
            let task = |id: &str,
                        list: &str,
                        title: &str,
                        column: &str,
                        due: Option<String>,
                        n: i64| {
                json!({"id": id, "list_id": list, "title": title, "column_id": column, "due_date": due,
                    "created_ms": n, "updated_ms": n, "rank": null, "subtasks": []})
            };
            let mut card = task("t1", "b", "Обновить меню на сайте", "c1", Some(day(1)), 1);
            card["note"] = json!(
                "Новые цены взять здесь: https://example.test/menu?v=2 и сверить с кухней.\n\nФото десертов уже готовы, осталось подписать."
            );
            card["subtasks"] = json!([
                {"id": "s1", "title": "Собрать цены", "done": true},
                {"id": "s2", "title": "Подписать фото", "done": false},
                {"id": "s3", "title": "Показать Ольге", "done": false}]);
            card["tags"] = json!(["сайт"]);
            card["attachments"] = json!([{"id": "f", "name": "Меню зима.pdf", "size": 248000, "mime": "application/pdf"}]);
            w.board_mut().hub_welcome(&json!({
                "me": {"person_id": "anna", "name": "Анна"},
                "team_capabilities": {"team": true, "board_columns": true, "task_order": true, "navigation": true,
                    "list_delete": true, "space_manage": true, "board_invites": true},
                "order": {"sorts": {"b": "manual"}, "day_ranks": {}},
                "navigation": {"spaces": ["s", "z"], "pinned_spaces": [], "pinned_lists": []},
                "spaces": [{"id": "h", "name": "Личное", "role": "owner"},
                    {"id": "s", "name": "Пекарня", "role": "owner"}, {"id": "z", "name": "Ремонт", "role": "owner"}],
                "members": [{"space_id": "s", "person_id": "anna", "name": "Анна", "role": "owner"},
                    {"space_id": "s", "person_id": "olga", "name": "Ольга", "role": "editor"}],
                "lists": [{"id": "p", "space_id": "h", "name": "Личные дела", "default": true, "position": 0},
                    {"id": "q", "space_id": "h", "name": "🛒 Покупки", "position": 1},
                    {"id": "b", "space_id": "s", "name": "💻 Сайт", "position": 0, "columns": [
                        {"id": "c1", "name": "Сделать"}, {"id": "c2", "name": "В работе"}, {"id": "c3", "name": "Готово"}]},
                    {"id": "r", "space_id": "s", "name": "🎂 Рецепты", "position": 1},
                    {"id": "m", "space_id": "s", "name": "🚚 Поставки", "position": 2},
                    {"id": "k", "space_id": "z", "name": "Кухня", "position": 0}],
                "tasks": [card,
                    task("t2", "b", "Проверить форму заказа", "c1", None, 2),
                    task("t3", "b", "Написать о доставке", "c1", None, 3),
                    task("t4", "b", "Выбрать шрифт", "c2", None, 4),
                    task("p1", "p", "Записаться к врачу", "", Some(day(0)), 5),
                    task("p2", "p", "Оплатить счёт за свет", "", Some(day(1)), 6),
                    task("p3", "p", "Разобрать балкон", "", None, 7),
                    task("q1", "q", "Молоко", "", None, 8)]
            }), &clock);
        });
        let hwnd = with_app(|app| app.tasks_window.as_ref().unwrap().hwnd).unwrap();
        // The person's own pointer, passing over it, is not the test's.
        unsafe {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(hwnd, false);
        }
        let size = |wide: i32, high: i32| unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{
                SWP_NOACTIVATE, SWP_NOMOVE, SetWindowPos,
            };
            SetWindowPos(hwnd, None, 0, 0, wide, high, SWP_NOMOVE | SWP_NOACTIVATE).unwrap();
        };
        let shot = |name: &str| {
            with_app(App::draw_tasks);
            run_for(250);
            picture(name, hwnd);
        };
        let show = |view: &dyn Fn(&TasksWindow) -> View| {
            window(&mut |w| {
                let view = view(w);
                w.go(view);
            });
            with_app(App::draw_tasks);
        };
        let list =
            |w: &TasksWindow, hub: &str| w.board.lists.iter().find(|l| l.hub == hub).unwrap().id;
        let task = |w: &TasksWindow, hub: &str| w.board.task_by_hub(hub).unwrap();
        // From the middle of one place to a point of another, as a hand does it; a picture on the way.
        type At<'a> = &'a dyn Fn(&TasksWindow) -> (f64, f64);
        let middle = |r: [f64; 4], part: f64| {
            assert!(r[2] > 1.0, "not on the screen");
            (r[0] + r[2] / 2.0, r[1] + r[3] * part)
        };
        let drag = |name: &str, from: At, to: At| {
            window(&mut |w| {
                let ((a, b), (x, y)) = (from(w), to(w));
                w.press(a as i32, b as i32);
                for n in 1..=6 {
                    let t = f64::from(n) / 6.0;
                    w.pointer((a + (x - a) * t) as i32, (b + (y - b) * t) as i32, true);
                }
                assert!(w.dragging.is_some(), "{name}: nothing was picked up");
            });
            shot(name);
            window(&mut |w| {
                let (x, y) = w.pointer;
                w.release(x as i32, y as i32);
                assert!(w.dragging.is_none());
            });
            with_app(App::draw_tasks);
        };
        let titles = |w: &TasksWindow, column: usize| -> Vec<String> {
            let tasks = w.board.tasks_in(View::List(list(w, "b")), today);
            tasks
                .iter()
                .filter(|t| t.column == column)
                .map(|t| t.hub.clone())
                .collect()
        };
        let row = |hub: &'static str, part: f64| {
            move |w: &TasksWindow| {
                middle(w.rect_of(Hit::Row(w.board.task_by_hub(hub).unwrap())), part)
            }
        };
        // The same layout whatever the screen's scale.
        let mut scale = 1.0;
        window(&mut |w| scale = w.scale());
        let by = |n: i32| (f64::from(n) * scale) as i32;
        size(by(1366), by(820));
        run_for(400);
        show(&|w| View::List(list(w, "b")));
        shot("d00-board");
        // A card among its column's, then to another column at a place in it.
        drag("d01-card-order", &row("t3", 0.5), &row("t1", 0.2));
        window(&mut |w| assert_eq!(titles(w, 0), ["t3", "t1", "t2"]));
        // Undone, it is where it was.
        window(&mut |w| {
            assert!(w.key(0x5A, false, true));
            assert_eq!(titles(w, 0), ["t1", "t2", "t3"]);
            // The keyboard's way to the next column and back, the focus going with the card.
            let id = task(w, "t3");
            w.focus = Some(Hit::Row(id));
            assert!(w.key(VK_RIGHT.0, false, true));
            assert_eq!(titles(w, 1).len(), 2);
            assert!(w.key(VK_RIGHT.0, false, true));
            assert!(w.board.task(id).unwrap().done && w.undos.count() == 2);
            assert!(w.key(VK_RIGHT.0, false, true) && w.undos.count() == 2);
            assert_eq!(w.focus, Some(Hit::Row(id)));
        });
        shot("d01-keys");
        window(&mut |w| {
            assert!(w.key(0x5A, false, true) && w.key(0x5A, false, true));
            assert!(!w.board.task(task(w, "t3")).unwrap().done);
            assert_eq!(titles(w, 0), ["t1", "t2", "t3"]);
            assert!(w.undos.count() == 0 && !w.key(0x5A, false, true));
        });
        with_app(App::draw_tasks);
        drag("d01-card-again", &row("t3", 0.5), &row("t1", 0.2));
        drag("d02-card-column", &row("t1", 0.3), &row("t4", 0.9));
        window(&mut |w| {
            assert_eq!(
                (titles(w, 0), titles(w, 1)),
                (
                    vec!["t3".into(), "t2".into()],
                    vec!["t4".to_owned(), "t1".into()]
                )
            );
        });
        // Let go over the page's head, or a place of the island that takes no task: nothing.
        let before = {
            let mut kept = None;
            window(&mut |w| kept = w.board.task(task(w, "t1")).cloned());
            kept
        };
        for (name, to) in [
            (
                "d03-card-nowhere",
                &(|_: &TasksWindow| (600.0 * scale, 100.0 * scale)) as At,
            ),
            ("d03-card-calendar", &|w| {
                middle(w.rect_of(Hit::Nav(View::Calendar)), 0.5)
            }),
        ] {
            drag(name, &row("t1", 0.3), to);
            window(&mut |w| {
                assert_eq!(titles(w, 1), ["t4", "t1"]);
                assert_eq!(w.board.task(task(w, "t1")).cloned(), before);
                assert_eq!(w.view, View::List(list(w, "b")));
            });
        }
        // As a list grouped by column: over another group's rows it goes to that column, at that place.
        window(&mut |w| {
            w.activate(Hit::Look(crate::planner::BoardLook::Rows), false);
            w.groupings.insert("b".into(), GroupBy::Column);
        });
        with_app(App::draw_tasks);
        drag("d03-group-column", &row("t1", 0.3), &row("t3", 0.2));
        window(&mut |w| {
            assert_eq!(titles(w, 0), ["t1", "t3", "t2"]);
            // The keyboard's order stays within the group.
            w.focus = Some(Hit::Row(task(w, "t4")));
            assert!(w.key(VK_UP.0, false, true));
            assert_eq!(titles(w, 1), ["t4"]);
        });
        drag("d03-group-back", &row("t1", 0.3), &row("t4", 0.9));
        window(&mut |w| {
            assert_eq!(
                (titles(w, 0), titles(w, 1)),
                (
                    vec!["t3".into(), "t2".into()],
                    vec!["t4".to_owned(), "t1".into()]
                )
            );
            // By person, another's group takes nothing; its own is put in order.
            let id = task(w, "t4");
            w.board.task_mut(id).unwrap().assignees = vec!["olga".into()];
            w.groupings.insert("b".into(), GroupBy::Person);
        });
        with_app(App::draw_tasks);
        drag("d03-group-person", &row("t1", 0.3), &row("t4", 0.8));
        drag("d03-group-own", &row("t2", 0.3), &row("t3", 0.2));
        window(&mut |w| {
            assert_eq!(
                (titles(w, 0), titles(w, 1)),
                (
                    vec!["t2".into(), "t3".into()],
                    vec!["t4".to_owned(), "t1".into()]
                )
            );
        });
        drag("d03-group-own", &row("t3", 0.3), &row("t2", 0.2));
        window(&mut |w| {
            w.groupings.clear();
            w.activate(Hit::Look(crate::planner::BoardLook::Columns), false);
        });
        with_app(App::draw_tasks);
        // Onto a list in the menu.
        window(&mut |w| {
            for id in ["s", "z"] {
                w.open_space(id, true);
            }
        });
        with_app(App::draw_tasks);
        drag("d04-card-to-list", &row("t2", 0.3), &|w| {
            middle(w.rect_of(Hit::Nav(View::List(list(w, "m")))), 0.5)
        });
        window(&mut |w| {
            let id = task(w, "t2");
            assert_eq!(w.board.task(id).unwrap().list, list(w, "m"));
            w.activate(Hit::ToastUndo, false);
            let back = w.board.task(id).unwrap();
            assert_eq!((back.list, back.column), (list(w, "b"), 0));
            assert_eq!(titles(w, 0), ["t3", "t2"]);
        });
        shot("d04-put-back");
        drag("d04-card-to-list", &row("t2", 0.3), &|w| {
            middle(w.rect_of(Hit::Nav(View::List(list(w, "m")))), 0.5)
        });
        drag("d05-card-to-my-day", &row("t3", 0.3), &|w| {
            middle(w.rect_of(Hit::Nav(View::MyDay)), 0.5)
        });
        window(&mut |w| {
            let day = w.board.tasks_in(View::MyDay, today);
            assert!(day.iter().any(|t| t.hub == "t3"), "the island takes it");
        });
        // Lists and spaces in the menu.
        drag(
            "d06-list",
            &|w| middle(w.rect_of(Hit::Nav(View::List(list(w, "m")))), 0.5),
            &|w| middle(w.rect_of(Hit::Nav(View::List(list(w, "b")))), 0.1),
        );
        window(&mut |w| {
            let order: Vec<&str> = w
                .board
                .lists
                .iter()
                .filter(|l| l.space == "s")
                .map(|l| l.hub.as_str())
                .collect();
            assert_eq!(order, ["m", "b", "r"]);
            // The same from its menu, one place at a time.
            let it = list(w, "m");
            assert!(!w.list_actions(it).contains(&ListAction::Up));
            w.list_action(it, ListAction::Down, false);
            assert_eq!(w.board.list_beside(it, true), Some(0));
            w.list_action(it, ListAction::Up, false);
            assert_eq!(w.board.list_beside(it, true), None);
        });
        drag(
            "d07-space",
            &|w| middle(w.rect_of(Hit::Workspace(1)), 0.5),
            &|w| middle(w.rect_of(Hit::Workspace(0)), 0.1),
        );
        window(&mut |w| {
            let order: Vec<&str> = w
                .board
                .shared_spaces()
                .iter()
                .map(|s| s.id.as_str())
                .collect();
            assert_eq!(order, ["z", "s"]);
        });
        // The card: steps, a click in the note, an address, files over it.
        window(&mut |w| w.open_task(task(w, "t1"), None));
        shot("d08-task");
        window(&mut |w| {
            assert!(w.rect_of(Hit::NoteLink(0))[2] > 10.0);
            let r = w.rect_of(Hit::Note);
            w.press((r[0] + 60.0) as i32, (r[1] + r[3] - 24.0) as i32);
            w.release((r[0] + 60.0) as i32, (r[1] + r[3] - 24.0) as i32);
            assert_eq!(w.edit, Some(Edit::Note));
            let at = w.pad.as_ref().unwrap().caret;
            assert!(at > 100, "the caret goes where it is pressed: {at}");
            w.typed('!');
            w.keep_note();
            let note = &w.board.task(task(w, "t1")).unwrap().note;
            assert!(note.contains('!'), "kept while typed");
        });
        shot("d09-note");
        window(&mut |w| w.finish_edit(true));
        with_app(App::draw_tasks);
        // The steps are under the properties and the note: down to them, as the wheel goes.
        for _ in 0..40 {
            let mut seen = false;
            window(&mut |w| {
                let (step, panel) = (w.rect_of(Hit::SubTitle(2)), w.panel_rect.get());
                seen = step[2] > 1.0 && step[1] + step[3] <= panel[1] + panel[3];
                if !seen {
                    w.panel_scroll = (w.panel_scroll + 24.0 * scale).min(w.most_panel.get());
                }
            });
            if seen {
                break;
            }
            with_app(App::draw_tasks);
        }
        drag(
            "d10-step",
            &|w| middle(w.rect_of(Hit::SubTitle(2)), 0.5),
            &|w| middle(w.rect_of(Hit::SubTitle(0)), 0.1),
        );
        window(&mut |w| {
            let task = w.board.task(task(w, "t1")).unwrap();
            let steps: Vec<&str> = task.subtasks.iter().map(|s| s.id.as_str()).collect();
            assert_eq!(steps, ["s3", "s1", "s2"]);
            let r = w.panel_rect.get();
            assert!(w.files_over(Some((r[0] + 40.0, r[1] + 80.0))) && w.files_taken());
        });
        shot("d11-files-open-task");
        window(&mut |w| {
            w.close_side(false);
            w.files_over(None);
        });
        with_app(App::draw_tasks);
        window(&mut |w| {
            let at = middle(w.rect_of(Hit::Row(task(w, "t4"))), 0.5);
            assert!(w.files_over(Some(at)) && w.files_taken());
        });
        shot("d12-files-card");
        window(&mut |w| {
            let file = std::env::temp_dir().join("ondaero-drag-test.txt");
            std::fs::write(&file, "x").unwrap();
            assert!(w.files_drop(vec![file.to_string_lossy().into_owned()]));
            assert!(matches!(w.board.asks.as_slice(), [Ask::Upload { task, .. }] if task == "t4"));
            // Not sent: this window has no hub.
            w.board.asks.clear();
            w.board.uploads = crate::uploads::Uploads::default();
            assert!(!w.files_taken());
        });
        // A list by date: another group's date; among its own, how to have an order is said.
        show(&|w| View::List(list(w, "p")));
        shot("d13-list");
        drag("d14-list-date", &row("p3", 0.5), &row("p2", 0.5));
        window(&mut |w| {
            let due =
                |w: &TasksWindow, hub: &str| w.board.task(task(w, hub)).unwrap().due.map(|d| d.day);
            assert_eq!(due(w, "p3"), Some(today.add(1)));
        });
        drag("d15-list-sorted", &row("p3", 0.5), &row("p2", 0.4));
        window(&mut |w| assert!(w.toast.is_some()));
        shot("d16-list-says");
        window(&mut |w| w.activate(Hit::OwnOrder, false));
        with_app(App::draw_tasks);
        drag("d17-list-order", &row("p3", 0.5), &row("p1", 0.1));
        window(&mut |w| {
            let tasks = w.board.tasks_in(View::List(list(w, "p")), today);
            let order: Vec<&str> = tasks.iter().map(|t| t.hub.as_str()).collect();
            assert_eq!(order, ["p3", "p1", "p2"]);
            // The keyboard's way.
            w.focus = Some(Hit::Row(task(w, "p3")));
            assert!(w.step_place(true));
            let tasks = w.board.tasks_in(View::List(list(w, "p")), today);
            assert_eq!(tasks[1].hub, "p3");
        });
        // Days, and hours.
        show(&|_| View::Next7);
        drag("d18-day", &row("p1", 0.5), &|w| {
            middle(w.rect_of(Hit::QuickDay(today.add(1).number())), 0.5)
        });
        window(&mut |w| {
            assert_eq!(
                w.board.task(task(w, "p1")).unwrap().due.unwrap().day,
                today.add(1)
            );
            w.set_period(7);
            w.go(View::Calendar);
            w.cal_start = today;
        });
        with_app(App::draw_tasks);
        drag("d19-hour", &row("p1", 0.5), &|w| {
            middle(w.rect_of(Hit::CalSlot(today.add(3).number(), 11)), 0.75)
        });
        window(&mut |w| {
            let due = w.board.task(task(w, "p1")).unwrap().due.unwrap();
            assert_eq!((due.day, due.minute), (today.add(3), Some(11 * 60 + 30)));
            w.set_period(MONTH);
            w.cal_start = w.period_start(today.add(3));
        });
        // Over the month's days the hour stays.
        with_app(App::draw_tasks);
        // A day of that month, whichever day it is now.
        let to = Day {
            day: if today.add(3).day == 15 { 16 } else { 15 },
            ..today.add(3)
        };
        drag("d19-month", &row("p1", 0.5), &|w| {
            middle(w.rect_of(Hit::CalDay(to.number())), 0.9)
        });
        window(&mut |w| {
            let due = w.board.task(task(w, "p1")).unwrap().due.unwrap();
            assert_eq!((due.day, due.minute), (to, Some(11 * 60 + 30)));
            // Esc gives a drag up.
            let (a, b) = middle(w.rect_of(Hit::Nav(View::List(list(w, "q")))), 0.5);
            w.press(a as i32, b as i32);
            w.pointer(a as i32, b as i32 - 40, true);
            assert!(
                w.dragging.is_some() && w.key(VK_ESCAPE.0, false, false) && w.dragging.is_none()
            );
        });
        // A task with nothing on it, full size, light, and a narrow window.
        window(&mut |w| {
            w.go(View::List(list(w, "b")));
            w.open_task(task(w, "t4"), None);
        });
        shot("d20-empty-task");
        window(&mut |w| w.open_task(task(w, "t1"), None));
        window(&mut |w| w.activate(Hit::ExpandTask, false));
        shot("d21-full-task");
        window(&mut |w| w.theme_dark = Some(false));
        shot("d22-full-light");
        window(&mut |w| w.activate(Hit::ExpandTask, false));
        shot("d23-light");
        window(&mut |w| w.close_side(false));
        shot("d24-light-board");
        size(by(620), by(700));
        run_for(300);
        shot("d25-narrow");
        window(&mut |w| w.open_task(task(w, "t1"), None));
        shot("d26-narrow-task");
    }
}
