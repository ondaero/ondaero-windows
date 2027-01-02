// SPDX-License-Identifier: GPL-3.0-or-later

//! The window of the search: lists, tasks, then what was written under tasks, as one list that scrolls.

use std::cell::Cell;

use super::{BAR, Edit, Hit, Kind, Painter, RADIUS, TasksWindow, View, lang, planner, tr};
use crate::planner::Ask;

/// As many rows as the window shows at once.
const SHOWN: f64 = 8.0;

#[derive(Default)]
pub(super) struct State {
    scroll: f64,
    limit: Cell<f64>,
    /// How much of the list is in sight.
    room: Cell<f64>,
    /// The list or board it was opened over, and whether only that one is looked through.
    list: Option<u32>,
    here: bool,
}

impl TasksWindow {
    /// What was found, in its order on the screen.
    fn found_rows(&self) -> Vec<Hit> {
        let only = self.found.list.filter(|_| self.found.here);
        let lists = self.board.search_lists(&self.text).into_iter();
        let lists = lists.filter(|_| only.is_none());
        let fits = |task: &planner::Task| only.is_none_or(|list| task.list == list);
        let tasks = self.board.search(&self.text).into_iter();
        let tasks = tasks.filter(|task| fits(task));
        let there = |hub: &str| (self.board.task_by_hub(hub)).and_then(|id| self.board.task(id));
        let said = self.board.said.found.iter().enumerate();
        lists
            .map(|list| Hit::FoundList(list.id))
            .chain(tasks.map(|task| Hit::Found(task.id)))
            .chain(
                said.filter(|(_, one)| there(&one.task).is_some_and(fits))
                    .map(|(at, _)| Hit::FoundSaid(at)),
            )
            .collect()
    }

    /// Where row `at` of `rows` starts: what was written under tasks has a heading over it.
    fn found_y(rows: &[Hit], at: usize, s: f64) -> f64 {
        let first = rows.iter().position(|hit| matches!(hit, Hit::FoundSaid(_)));
        let heading = first.is_some_and(|first| at >= first);
        at as f64 * 48.0 * s + if heading { 36.0 * s } else { 0.0 }
    }

    /// Opened: over a list it can be looked through by itself.
    pub(super) fn search_opened(&mut self) {
        self.found.list = match self.view {
            View::List(id) => Some(id),
            _ => None,
        };
        self.found.here = false;
        self.search_typed();
    }

    pub(super) fn searches_here(&self) -> bool {
        self.found.here
    }

    /// Everywhere, or only in the list it was opened over; the words stay.
    pub(super) fn search_here(&mut self, here: bool) {
        self.found.here = here;
        self.found.scroll = 0.0;
        self.edit = Some(Edit::Search);
        self.focus = Some(Hit::SearchField);
    }

    /// Other words: the list from its start, and the hub asked what was written with them.
    pub(super) fn search_typed(&mut self) {
        self.found.scroll = 0.0;
        let online = self.board.online;
        if let Some(request) = self.board.said.look(&self.text, online) {
            self.board.asks.push(Ask::Said(request));
        }
    }

    pub(super) fn search_open_first(&mut self) {
        if let Some(first) = self.found_rows().first() {
            self.activate(*first, true);
        }
    }

    pub(super) fn search_wheel(&mut self, step: f64) -> bool {
        let before = self.found.scroll;
        self.found.scroll = (before - step).clamp(0.0, self.found.limit.get());
        before != self.found.scroll
    }

    /// Up and Down: the next one found, brought into sight.
    pub(super) fn search_step(&mut self, down: bool) {
        let rows = self.found_rows();
        let at = self.focus.and_then(|f| rows.iter().position(|h| *h == f));
        let next = match (at, down) {
            (None, true) => 0,
            (None, false) => return,
            (Some(0), false) => {
                self.found.scroll = 0.0;
                self.focus = Some(Hit::SearchField);
                self.edit = Some(Edit::Search);
                return;
            }
            (Some(at), false) => at - 1,
            (Some(at), true) => (at + 1).min(rows.len() - 1),
        };
        let Some(hit) = rows.get(next) else { return };
        self.focus = Some(*hit);
        self.edit = None;
        self.ringed = true;
        let s = self.scale();
        let y = Self::found_y(&rows, next, s);
        let lowest = y + 48.0 * s - self.found.room.get();
        let scroll = self.found.scroll.min(y).max(lowest);
        self.found.scroll = scroll.clamp(0.0, self.found.limit.get());
    }

    /// The task something was written under, opened.
    pub(super) fn found_said(&mut self, at: usize) {
        let said = self.board.said.found.get(at).map(|one| one.task.clone());
        if let Some(id) = said.and_then(|hub| self.board.task_by_hub(&hub)) {
            self.found(id);
        }
    }

    pub(super) fn draw_search(&self, p: &Painter) {
        let (s, ui) = (p.s, p.ui);
        let rows = self.found_rows();
        let said = &self.board.said;
        let typed = !self.text.trim().is_empty();
        let note = if said.failed {
            Some("Comments were not searched: no connection to the hub.")
        } else if said.more && !rows.is_empty() {
            Some("Only the newest comments are shown. Add a word to narrow it down.")
        } else {
            None
        };
        if let Some(note) = note.filter(|_| typed) {
            super::super::spoken::heed(&tr(note));
        }
        let scope = if self.found.list.is_some() {
            42.0 * s
        } else {
            0.0
        };
        let high = Self::found_y(&rows, rows.len(), s);
        let foot = if note.is_some() && typed {
            30.0 * s
        } else {
            0.0
        };
        let most = (f64::from(self.size.1) - (BAR + 22.0 + 92.0) * s - foot - scope).max(48.0 * s);
        let room = high.clamp(48.0 * s, SHOWN * 48.0 * s).min(most);
        let r = self.modal(p, 560.0 * s, 92.0 * s + scope + room + foot, true);
        let (x, inner) = (r[0] + 16.0 * s, r[2] - 32.0 * s);
        let f = [x, r[1] + 16.0 * s, inner, 38.0 * s];
        let asks = "Search lists, tasks, notes and tags";
        p.field(f, &self.text, asks, self.edit == Some(Edit::Search));
        let glass = [f[0] + f[2] - 28.0 * s, f[1] + 10.0 * s];
        p.icon("isle-search", glass[0], glass[1], 18.0 * s, ui.muted);
        p.hit(f, Hit::SearchField);
        if self.found.list.is_some() {
            let mut at = x;
            for (words, here) in [("Everywhere", false), ("In this list", true)] {
                let wide = p.ink().capsule_width(false, &tr(words));
                let r = [at, f[1] + 46.0 * s, wide, 32.0 * s];
                p.pill_button(r, "", words, Hit::SearchHere(here), self.found.here == here);
                at += wide + 8.0 * s;
            }
        }
        let top = f[1] + 50.0 * s + scope;
        self.found.room.set(room);
        self.found.limit.set((high - room).max(0.0));
        if !typed {
            let words = "Type to search. Enter opens the first result, Esc closes.";
            p.wrapped(words, &p.f.body, x, top + 8.0 * s, inner, ui.muted);
            return;
        }
        if rows.is_empty() {
            let (head, under) = if said.waits {
                ("Looking in comments\u{2026}", "")
            } else {
                ("No results", "Try another word or a part of one.")
            };
            super::super::spoken::heed(&tr(head));
            p.text(head, &p.f.head, x, top + 4.0 * s, ui.text, inner);
            p.text(under, &p.f.small, x, top + 26.0 * s, ui.muted, inner);
        } else {
            p.clip([x - 8.0 * s, top, inner + 16.0 * s, room]);
            // Fewer are found than the last time it was drawn: no empty room under them.
            let from = top - self.found.scroll.min(self.found.limit.get());
            for (at, hit) in rows.iter().enumerate() {
                let y = from + Self::found_y(&rows, at, s);
                let heads = matches!(hit, Hit::FoundSaid(_))
                    && !at
                        .checked_sub(1)
                        .is_some_and(|last| matches!(rows[last], Hit::FoundSaid(_)));
                if heads {
                    let under = y - 24.0 * s;
                    p.text(
                        "In comments and reports",
                        &p.f.small,
                        x,
                        under,
                        ui.muted,
                        inner,
                    );
                }
                if y < top + room && y + 48.0 * s > top {
                    self.draw_found(p, *hit, [x, y, inner]);
                }
            }
            p.unclip();
        }
        if let Some(words) = note {
            p.text(words, &p.f.small, x, top + room + 8.0 * s, ui.muted, inner);
        }
    }

    fn draw_found(&self, p: &Painter, hit: Hit, [x, y, inner]: [f64; 3]) {
        let (s, ui) = (p.s, p.ui);
        let row = [x - 6.0 * s, y, inner + 12.0 * s, 44.0 * s];
        p.ink().tint(row, RADIUS * s, p.state(hit));
        let mut faded = false;
        let mut right = None;
        let (icon, name, under) = match hit {
            Hit::FoundList(id) => {
                let Some(list) = self.board.list(id) else {
                    return;
                };
                let board = list.kind == Kind::Board;
                let under = if board {
                    self.board.space_name(&list.space)
                } else {
                    tr("My lists")
                };
                let icon = if board { "isle-board" } else { list.icon };
                (icon, super::super::ru::list_name(&list.name), under)
            }
            Hit::Found(id) => {
                let Some(task) = self.board.task(id) else {
                    return;
                };
                let list = self.board.list(task.list);
                let mut under =
                    list.map_or_else(String::new, |l| super::super::ru::list_name(&l.name));
                if task.done {
                    under = format!("{under} \u{2022} {}", tr("Completed"));
                }
                faded = task.done;
                right = (task.due).map(|due| planner::due_words(due, p.now.day, p.lang, p.twelve));
                let icon = list.map_or("isle-checks", |l| l.icon);
                (icon, super::super::ru::own(&task.title), under)
            }
            Hit::FoundSaid(at) => {
                let Some(one) = self.board.said.found.get(at) else {
                    return;
                };
                let task = self
                    .board
                    .task_by_hub(&one.task)
                    .and_then(|id| self.board.task(id));
                let title =
                    task.map_or_else(String::new, |task| super::super::ru::own(&task.title));
                let day = super::super::tasks_hub::at_of(one.at_ms);
                let day = day.map(|at| planner::plain_date(at.day, lang()));
                let whose = [Some(title), one.by.clone(), day].into_iter().flatten();
                let whose = whose.collect::<Vec<_>>().join(" \u{b7} ");
                let icon = if one.report {
                    "isle-checks"
                } else {
                    "isle-chat"
                };
                (icon, one.words.clone(), whose)
            }
            _ => return,
        };
        p.icon(icon, x, y + 13.0 * s, 18.0 * s, ui.muted);
        let words = inner - if right.is_some() { 180.0 } else { 28.0 } * s;
        let ink = if faded { ui.muted } else { ui.text };
        p.text(&name, &p.f.body, x + 28.0 * s, y + 4.0 * s, ink, words);
        p.text(
            &under,
            &p.f.small,
            x + 28.0 * s,
            y + 24.0 * s,
            ui.muted,
            words,
        );
        if let Some(due) = right {
            p.text_right(&due, &p.f.small, x + inner, row, ui.muted);
        }
        p.hit(row, hit);
        p.ring_if(hit, row, RADIUS * s);
    }

    /// A search result picked: its list shown, the task open in it.
    pub(super) fn found(&mut self, id: u32) {
        let list = self.board.task(id).map(|t| t.list);
        self.close_over(false);
        if let Some(list) = list {
            self.go(View::List(list));
        }
        self.open_task(id, Some(Hit::Search));
    }
}
