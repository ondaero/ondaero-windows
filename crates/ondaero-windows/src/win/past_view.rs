// SPDX-License-Identifier: GPL-3.0-or-later

//! The window of what a task said before each change, and the bin: each with a button that puts it back.

use std::cell::Cell;

use serde_json::Value;

use super::{Hit, Over, Painter, Side, TasksWindow, lang, planner, tr};
use crate::calendar::Day;
use crate::past::{Change, Gone, Of};
use crate::people_files::key;
use crate::planner::Ask;

/// The most of a note that is shown.
const MOST: usize = 1500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Press {
    /// What the open task said before.
    Task,
    Bin,
    Close,
    /// What could not be read.
    Again,
    /// By `people_files::key` of the change, or of the deleted task.
    Back(u64),
}

#[derive(Default)]
pub(super) struct State {
    pub scroll: f64,
    pub limit: Cell<f64>,
}

impl TasksWindow {
    pub(super) fn past_known(&self) -> bool {
        self.board.online && self.board.team.is_some_and(|team| team.task_past)
    }

    fn open_past(&mut self, of: Of) {
        if self.over.is_some() {
            self.close_over(false);
        }
        self.finish_edit(true);
        // What was deleted a moment ago is in the bin too.
        let ids = self.undos.drain();
        self.board.release(&ids);
        self.past = State::default();
        self.over = Some(Over::Past);
        self.focus = Some(Hit::Past(Press::Close));
        let request = self.board.past.open(of);
        self.board.asks.push(Ask::Past(request));
    }

    pub(super) fn past_press(&mut self, press: Press, keyboard: bool) {
        match press {
            Press::Task => {
                if let Side::Task(id) = self.side
                    && let Some(hub) = self.board.task(id).map(|task| task.hub.clone())
                    && !hub.is_empty()
                {
                    self.open_past(Of::Task(hub));
                }
            }
            Press::Bin => self.open_past(Of::Bin),
            Press::Close => self.close_over(keyboard),
            Press::Again => {
                // The button goes as it is read.
                self.focus = Some(Hit::Past(Press::Close));
                if let Some(request) = self.board.past.retry() {
                    self.board.asks.push(Ask::Past(request));
                }
            }
            Press::Back(at) => {
                let here = self.past_people();
                let here = |id: &str| here.iter().any(|one| one == id);
                let past = &mut self.board.past;
                let request = if past.of == Some(Of::Bin) {
                    let id = past.bin.iter().find(|gone| key(&gone.id) == at);
                    id.map(|gone| gone.id.clone())
                        .and_then(|id| past.restore(&id))
                } else {
                    let id = past.changes.iter().find(|change| key(&change.id) == at);
                    id.map(|change| change.id.clone())
                        .and_then(|id| past.go_back(&id, here))
                };
                if let Some(request) = request {
                    self.board.asks.push(Ask::Past(request));
                    self.focus = Some(Hit::Past(Press::Close));
                }
            }
        }
    }

    /// Who may be given the task the window is of.
    fn past_people(&self) -> Vec<String> {
        let task = match &self.board.past.of {
            Some(Of::Task(hub)) => self.board.task_by_hub(hub),
            _ => None,
        };
        let list = task
            .and_then(|id| self.board.task(id))
            .map(|task| task.list);
        let people = list.map(|list| self.board.assignable(list));
        let people = people.unwrap_or_default().into_iter();
        people.map(|one| one.person.clone()).collect()
    }

    pub(super) fn past_wheel(&mut self, step: f64) -> bool {
        let before = self.past.scroll;
        self.past.scroll = (before - step).clamp(0.0, self.past.limit.get());
        before != self.past.scroll
    }

    pub(super) fn past_named(&self, press: Press) -> Option<String> {
        Some(tr(match press {
            Press::Task => "Change history",
            Press::Bin => "Bin",
            Press::Close => "Close",
            Press::Again => "Try again",
            Press::Back(_) => self.back_words(),
        }))
    }

    fn back_words(&self) -> &'static str {
        if self.board.past.of == Some(Of::Bin) {
            "Put back"
        } else {
            "Put back as it was"
        }
    }

    /// The task or the moment a button belongs to.
    pub(super) fn past_whose(&self, press: Press) -> Option<String> {
        let Press::Back(at) = press else { return None };
        let past = &self.board.past;
        let gone = past.bin.iter().find(|gone| key(&gone.id) == at);
        gone.map(|gone| gone.title.clone()).or_else(|| {
            let change = past.changes.iter().find(|change| key(&change.id) == at)?;
            Some(self.past_time(change.at_ms))
        })
    }

    fn past_time(&self, at_ms: i64) -> String {
        super::super::tasks_hub::at_of(at_ms).map_or_else(String::new, |at| {
            format!(
                "{}, {}",
                planner::plain_date(at.day, lang()),
                planner::time_words(at.minute, self.twelve.get())
            )
        })
    }

    /// In the open task: the way to what it said before.
    pub(super) fn draw_past_line(
        &self,
        p: &Painter,
        task: &planner::Task,
        [x, y, _]: [f64; 3],
    ) -> f64 {
        if !self.past_known() || task.hub.is_empty() {
            return y;
        }
        let s = p.s;
        let wide = p.ink().capsule_width(true, &tr("Change history"));
        let r = [x, y, wide, 32.0 * s];
        let hit = Hit::Past(Press::Task);
        p.pill_button(r, "isle-history", "Change history", hit, false);
        y + 40.0 * s
    }

    pub(super) fn draw_past(&self, p: &Painter) {
        let (s, ui) = (p.s, p.ui);
        let past = &self.board.past;
        let bin = past.of == Some(Of::Bin);
        let r = self.modal(p, 560. * s, 620. * s, false);
        let (x, w) = (r[0] + 20. * s, r[2] - 40. * s);
        let mut y = r[1] + 16. * s;
        let close = [x + w - 32. * s, y, 32. * s, 32. * s];
        p.button_icon(close, "isle-close-symbolic", Hit::Past(Press::Close));
        let line = [x, y, w, 32. * s];
        let title = if bin { "Bin" } else { "Change history" };
        p.text_mid(title, &p.f.title, x, line, ui.text, w - 40. * s);
        y += 42. * s;
        let empty = if bin {
            past.bin.is_empty()
        } else {
            past.changes.is_empty()
        };
        let words = match (past.read, bin, empty) {
            (false, ..) if past.failed && !self.board.online => {
                "No connection to the hub. They show here once it is back."
            }
            (false, ..) if past.failed => "The hub could not be reached.",
            (false, ..) => "Loading\u{2026}",
            (_, true, _) => {
                "Deleted tasks stay here for {days} days and then are gone for good. Tasks of a deleted list do not \
                 come here."
            }
            (_, _, true) => "The task has not been changed in the last {days} days.",
            _ => "What the task said before each change. Kept for {days} days.",
        };
        let words = tr(words).replace("{days}", &past.days.to_string());
        let unread = past.failed && !past.read && self.board.online;
        let ink = if unread { ui.danger } else { ui.muted };
        y += p.heeded(&words, &p.f.body, x, y, w, ink) + 12. * s;
        if unread {
            y += p.again([x, y, w], Hit::Past(Press::Again));
        }
        let body = [x - 12. * s, y, w + 24. * s, r[1] + r[3] - 14. * s - y];
        p.clip(body);
        let top = y - self.past.scroll;
        let mut y = top;
        if past.read && bin && empty {
            y += p.wrapped("The bin is empty", &p.f.task, x, y, w, ui.text) + 12. * s;
        }
        for gone in &past.bin {
            y += self.draw_gone(p, gone, [x, y, w]);
        }
        let here = self.past_people();
        for change in &past.changes {
            y += self.draw_change(p, change, &here, [x, y, w]);
        }
        p.unclip();
        self.past.limit.set((y - top - body[3]).max(0.0));
    }

    fn draw_gone(&self, p: &Painter, gone: &Gone, [x, y, w]: [f64; 3]) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let wide = p.ink().capsule_width(true, &tr("Put back"));
        let most = w - wide - 16. * s;
        let name = gone.title.lines().next().unwrap_or_default();
        let upper = [x, y + 6. * s, most, 22. * s];
        p.text_mid(name, &p.f.task, x, upper, ui.text, most);
        let list = self.board.list_by_hub(&gone.list);
        let list = list.and_then(|id| self.board.list(id));
        let words = [
            list.map(|list| super::super::ru::list_name(&list.name)),
            Some(self.past_time(gone.at_ms)),
            gone.by.clone(),
        ];
        let words = words.into_iter().flatten().collect::<Vec<_>>();
        let lower = [x, y + 27. * s, most, 18. * s];
        p.text_mid(
            &words.join(" \u{b7} "),
            &p.f.small,
            x,
            lower,
            ui.muted,
            most,
        );
        if !self.board.past.busy {
            let button = [x + w - wide, y + 10. * s, wide, 32. * s];
            let hit = Hit::Past(Press::Back(key(&gone.id)));
            p.pill_button(button, "isle-undo", "Put back", hit, false);
        }
        52. * s
    }

    fn draw_change(
        &self,
        p: &Painter,
        change: &Change,
        here: &[String],
        [x, y, w]: [f64; 3],
    ) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let top = y;
        let when = self.past_time(change.at_ms);
        let line = [x, y, w, 24. * s];
        let used = p.text_mid(&when, &p.f.task, x, line, ui.text, w) + 8. * s;
        let by = change.by.clone().unwrap_or_else(|| tr("deleted account"));
        let who = match &change.agent {
            Some(agent) => format!(
                "{by} \u{b7} {}",
                tr("through {name}").replace("{name}", agent)
            ),
            None => by,
        };
        p.text_mid(&who, &p.f.small, x + used, line, ui.muted, w - used);
        let mut y = y + 30. * s;
        for (name, was) in self.past_rows(change) {
            y += p.wrapped(name, &p.f.small, x, y, w, ui.muted) + 1. * s;
            y += p.wrapped(&was, &p.f.body, x, y, w, ui.text) + 8. * s;
        }
        let writes = match &self.board.past.of {
            Some(Of::Task(hub)) => {
                let task = self.board.task_by_hub(hub);
                task.is_some_and(|id| self.board.task_writable(id))
            }
            _ => false,
        };
        let same = self
            .board
            .past
            .same(change, |id| here.iter().any(|one| one == id));
        if writes && same {
            y += p.wrapped("The task says the same now", &p.f.small, x, y, w, ui.muted);
        } else if writes && !self.board.past.busy {
            let words = "Put back as it was";
            let r = [x, y, p.ink().capsule_width(true, &tr(words)), 32. * s];
            let hit = Hit::Past(Press::Back(key(&change.id)));
            p.pill_button(r, "isle-undo", words, hit, false);
            y += 32. * s;
        }
        y + 24. * s - top
    }

    /// The name of each field that changed, and what it was in words.
    fn past_rows(&self, change: &Change) -> Vec<(&'static str, String)> {
        let was = &change.was;
        let text = |name: &str| was.get(name).and_then(Value::as_str).unwrap_or_default();
        let all = |name: &str| was.get(name).and_then(Value::as_array);
        let listed = |words: Vec<String>, between: &str| {
            if words.is_empty() {
                tr("none")
            } else {
                words.join(between)
            }
        };
        let mut rows = Vec::new();
        if was.contains_key("title") {
            rows.push(("Title", text("title").to_owned()));
        }
        if let Some(done) = was.get("done") {
            let words = if done == true {
                "It was done"
            } else {
                "It was not done"
            };
            rows.push(("State", tr(words)));
        }
        if was.contains_key("due_date") {
            let day = Day::parse(text("due_date"));
            let time = planner::minute_of(text("due_time"));
            rows.push((
                "Due",
                match day {
                    Some(day) => {
                        let day = planner::plain_date(day, lang());
                        let time = time.map(|one| planner::time_words(one, self.twelve.get()));
                        time.map_or(day.clone(), |time| format!("{day}, {time}"))
                    }
                    None => tr("none"),
                },
            ));
        }
        if let Some(people) = all("assignee_ids") {
            let named = people.iter().filter_map(Value::as_str).map(|id| {
                let member = self.board.members.iter().find(|one| one.person == id);
                member.map_or_else(|| tr("not here any more"), |one| one.name.clone())
            });
            rows.push(("Assigned to", listed(named.collect(), ", ")));
        }
        if let Some(tags) = all("tags") {
            let tags = tags.iter().filter_map(Value::as_str).map(str::to_owned);
            rows.push(("Tags", listed(tags.collect(), ", ")));
        }
        if let Some(steps) = all("subtasks") {
            let steps = steps.iter().map(|step| {
                let mark = if step["done"] == true {
                    '\u{2713}'
                } else {
                    '\u{2013}'
                };
                format!("{mark} {}", step["title"].as_str().unwrap_or_default())
            });
            rows.push(("Subtasks", listed(steps.collect(), "\n")));
        }
        if was.contains_key("note") {
            let note = text("note").trim();
            rows.push((
                "Note",
                if note.is_empty() {
                    tr("none")
                } else if note.chars().count() > MOST {
                    note.chars().take(MOST).chain(['\u{2026}']).collect()
                } else {
                    note.to_owned()
                },
            ));
        }
        rows
    }
}

#[cfg(test)]
impl TasksWindow {
    /// On the test hub: what a task said before is shown and put back, and a deleted one comes back from the bin.
    pub fn what_was_comes_back() {
        use super::super::shelf::tests::{picture, run_for};
        use super::super::tasks_hub::ask_hub;
        use super::super::{App, with_app};
        use serde_json::json;
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
            with_app(App::tasks_tell);
            with_app(App::draw_tasks);
        };
        let wait = |what: &str, came: &dyn Fn(&TasksWindow) -> bool| {
            let came = (0..100).any(|_| {
                run_for(100);
                let mut there = false;
                window(&mut |w| there = came(w));
                there
            });
            assert!(came, "{what}");
        };
        let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd));
        let hwnd = hwnd.unwrap().unwrap();
        window(&mut |w| {
            if w.over.is_some() {
                w.close_over(false);
            }
            let list = w.board.first_list().unwrap();
            let id = w.board.add("Заказать муку", list, 0, None, false).unwrap();
            w.open_task(id, None);
        });
        let open = |w: &TasksWindow| match w.side {
            Side::Task(id) => w.board.task(id).cloned(),
            _ => None,
        };
        wait("not on the hub", &|w| {
            open(w).is_some_and(|task| !task.hub.is_empty())
        });
        run_for(1500);
        let hub = with_app(|app| open(app.tasks_window.as_ref().unwrap()).unwrap().hub).unwrap();
        // Another device spoils it.
        let path = format!("/api/v1/tasks/{hub}");
        let now = ask_hub("GET", &path, None, &json!({}));
        let spoiled = json!({"version": now["version"], "title": "Х", "note": "не то",
                             "due_date": "2027-03-01", "tags": ["мука"]});
        ask_hub("PATCH", &path, None, &spoiled);
        wait("not spoiled", &|w| open(w).is_some_and(|t| t.title == "Х"));
        window(&mut |w| w.activate(Hit::Past(Press::Task), false));
        wait("no history", &|w| w.board.past.changes.len() == 1);
        run_for(500);
        picture("15-history", hwnd);
        window(&mut |w| {
            let at = key(&w.board.past.changes[0].id);
            w.activate(Hit::Past(Press::Back(at)), false);
        });
        wait("not put back", &|w| {
            !w.board.past.busy
                && open(w).is_some_and(|task| {
                    task.title == "Заказать муку" && task.note.is_empty() && task.due.is_none()
                })
        });
        run_for(500);
        picture("15-history-back", hwnd);
        // Deleted here: in the bin at once, though it could still be undone.
        window(&mut |w| {
            w.close_over(false);
            w.activate(Hit::Delete, false);
        });
        window(&mut |w| w.activate(Hit::Past(Press::Bin), false));
        wait("not in the bin", &|w| {
            w.board.past.bin.iter().any(|gone| gone.id == hub)
        });
        run_for(500);
        picture("15-bin", hwnd);
        window(&mut |w| {
            assert!(w.board.task_by_hub(&hub).is_none());
            w.activate(Hit::Past(Press::Back(key(&hub))), false);
        });
        wait("not brought back", &|w| {
            w.board.task_by_hub(&hub).is_some()
                && !w.board.past.bin.iter().any(|gone| gone.id == hub)
        });
        window(&mut |w| w.close_over(false));
        let there = ask_hub("GET", &path, None, &json!({}));
        assert_eq!(there["title"], "Заказать муку");
    }
}
