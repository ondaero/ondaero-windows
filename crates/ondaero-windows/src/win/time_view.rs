// SPDX-License-Identifier: GPL-3.0-or-later

//! The person's own time on a task, in the Tasks window: started in the open task, seen over the page while it goes
//! on, and what the last days were made of in a window of its own.

use std::cell::Cell;

use super::{Dialog, Edit, Hit, Over, Painter, Side, TasksWindow, blocks, lang, planner, tr};
use crate::my_time::{self, Do, Request};
use crate::people_files::key;
use crate::planner::Ask;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Press {
    Start,
    Now(Do),
    /// Today's time and what it is made of.
    Open,
    Close,
    /// By `people_files::key` of the piece, never by its place in the list.
    Task(u64),
    Remove(u64),
    Sure(u64),
    Keep,
}

#[derive(Default)]
pub(super) struct State {
    pub scroll: f64,
    pub limit: Cell<f64>,
    /// The piece asked about before it is deleted.
    removing: Option<u64>,
}

/// "1 h 5 min", "7 min".
pub(in crate::win) fn span(ms: i64) -> String {
    let (hours, minutes) = my_time::parts(ms);
    let words = if hours > 0 {
        "{hours} h {minutes} min"
    } else {
        "{minutes} min"
    };
    tr(words)
        .replace("{hours}", &hours.to_string())
        .replace("{minutes}", &minutes.to_string())
}

fn with_time(words: &str, ms: i64) -> String {
    tr(words).replace("{time}", &span(ms))
}

fn named(title: Option<&str>) -> String {
    title.map_or_else(|| tr("a task you no longer see"), super::super::ru::own)
}

fn now_ms() -> i64 {
    super::super::tasks_hub::now_ms()
}

impl TasksWindow {
    fn time_ask(&mut self, request: Request) {
        self.board.asks.push(Ask::Time(request));
    }

    /// Pause, go on, stop, or the task itself: here or on the island.
    pub fn time_do(&mut self, what: Do) {
        let Some(current) = self.board.time.current.clone() else {
            return;
        };
        let action = match what {
            Do::Show => {
                match self.board.task_by_hub(&current.task) {
                    Some(id) => {
                        if self.over.is_some() {
                            self.close_over(false);
                        }
                        self.open_task(id, None);
                    }
                    None => self.toast = Some(tr("This task is no longer open to you")),
                }
                return;
            }
            _ if self.board.time.busy => return,
            Do::Toggle if current.running => "pause",
            Do::Toggle => "resume",
            Do::Stop => "stop",
        };
        if action != "resume"
            && let Some(minutes) = self.board.time.forgotten(now_ms())
        {
            if self.over.is_some() {
                self.close_over(false);
            }
            self.finish_edit(true);
            self.dialog = Some(Dialog::WorkedTime(action == "stop"));
            self.show_dialog();
            self.start_edit(
                Edit::Dialog,
                format!("{}:{:02}", minutes / 60, minutes % 60),
            );
            self.focus = Some(Hit::DialogField);
            return;
        }
        let request = self.board.time.act(action, None, None);
        self.time_ask(request);
    }

    /// How long a forgotten timer's work really was: the dialog's answer.
    pub(super) fn worked_yes(&mut self, stop: bool) {
        // Stopped on another device meanwhile.
        let Some(most) = self.board.time.forgotten(now_ms()) else {
            self.close_over(false);
            return;
        };
        let Some(minutes) = my_time::minutes_of(&self.text, most) else {
            self.error = Some((
                Edit::Dialog,
                "Write hours:minutes, such as 1:30, and no more than the timer ran",
            ));
            return;
        };
        self.close_over(false);
        let action = if stop { "stop" } else { "pause" };
        // As it stands: nothing is cut off.
        let less = (minutes < most).then_some(minutes);
        let request = self.board.time.act(action, None, less);
        self.time_ask(request);
    }

    pub(super) fn worked_words(&self) -> String {
        let minutes = self.board.time.forgotten(now_ms()).unwrap_or(0);
        with_time(
            "The timer has run for {time} without a pause",
            minutes * 60_000,
        )
    }

    pub(super) fn time_press(&mut self, press: Press, keyboard: bool) {
        match press {
            Press::Start => {
                if let Side::Task(id) = self.side
                    && let Some(hub) = self.board.task(id).map(|task| task.hub.clone())
                    && !self.board.time.busy
                {
                    let request = self.board.time.act("start", Some(&hub), None);
                    self.time_ask(request);
                    self.focus = Some(Hit::Time(Press::Now(Do::Toggle)));
                }
            }
            Press::Now(what) => self.time_do(what),
            Press::Open => {
                if self.over.is_some() {
                    self.close_over(false);
                }
                self.finish_edit(true);
                self.timed = State::default();
                self.over = Some(Over::Time);
                self.focus = Some(Hit::Time(Press::Close));
                self.board.query_time();
            }
            Press::Close => self.close_over(keyboard),
            Press::Task(at) => {
                let task = self.piece(at).map(|piece| piece.task.clone());
                if let Some(id) = task.and_then(|task| self.board.task_by_hub(&task)) {
                    self.close_over(false);
                    self.open_task(id, None);
                }
            }
            Press::Remove(at) => {
                self.timed.removing = Some(at);
                self.focus = Some(Hit::Time(Press::Keep));
            }
            Press::Keep => {
                let at = self.timed.removing.take();
                self.focus = Some(Hit::Time(at.map_or(Press::Close, Press::Remove)));
            }
            Press::Sure(at) => {
                self.timed.removing = None;
                self.focus = Some(Hit::Time(Press::Close));
                let id = self.piece(at).map(|piece| piece.id.clone());
                if let Some(id) = id
                    && !self.board.time.busy
                {
                    let request = self.board.time.remove(&id);
                    self.time_ask(request);
                }
            }
        }
    }

    fn piece(&self, at: u64) -> Option<&my_time::Piece> {
        let mut pieces = self.board.time.pieces.iter();
        pieces.find(|piece| key(&piece.id) == at)
    }

    pub(super) fn time_wheel(&mut self, step: f64) -> bool {
        let before = self.timed.scroll;
        self.timed.scroll = (before - step).clamp(0.0, self.timed.limit.get());
        before != self.timed.scroll
    }

    /// What a button without words does.
    pub(super) fn time_named(&self, press: Press) -> Option<String> {
        Some(tr(match press {
            Press::Start => "Start working",
            Press::Now(Do::Toggle) if self.board.time.running() => "Pause",
            Press::Now(Do::Toggle) => "Resume",
            Press::Now(Do::Stop) => "Stop working",
            Press::Now(Do::Show) | Press::Task(_) => return None,
            Press::Open => "My time",
            Press::Close => "Close",
            Press::Remove(_) => "Delete this time",
            Press::Sure(_) => "Delete",
            Press::Keep => "Cancel",
        }))
    }

    /// The task a button belongs to, where several have the same one.
    pub(super) fn time_whose(&self, press: Press) -> Option<String> {
        match press {
            Press::Task(at) | Press::Remove(at) | Press::Sure(at) => {
                self.piece(at).map(|piece| named(piece.title.as_deref()))
            }
            _ => None,
        }
    }

    /// Pause (or go on) and stop, ending at `right`; their left end. Only signs where there is no room for words.
    fn time_buttons(&self, p: &Painter, right: f64, y: f64, worded: bool) -> f64 {
        let s = p.s;
        let running = self.board.time.running();
        let mut right = right;
        for (icon, words, what) in [
            ("isle-stop-symbolic", "Stop working", Do::Stop),
            if running {
                ("isle-pause-symbolic", "Pause", Do::Toggle)
            } else {
                ("isle-play-symbolic", "Resume", Do::Toggle)
            },
        ] {
            let words = if worded { words } else { "" };
            let wide = if worded {
                p.ink().capsule_width(true, &tr(words))
            } else {
                32.0 * s
            };
            right -= wide;
            let r = [right, y, wide, 32.0 * s];
            p.pill_button(r, icon, words, Hit::Time(Press::Now(what)), false);
            right -= 6.0 * s;
        }
        right
    }

    /// In the open task: start working on it, or how long it goes on.
    pub(super) fn draw_time(
        &self,
        p: &Painter,
        task: &planner::Task,
        [x, y, inner]: [f64; 3],
    ) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let time = &self.board.time;
        if !time.known || !self.board.online || task.done || task.hub.is_empty() {
            return y;
        }
        let mut y = self.task_section(p, "My time", "", [x, y, inner]);
        let line = [x, y, inner, 32.0 * s];
        if let Some(current) = time.on_task(&task.hub) {
            let words = with_time(
                if current.running {
                    "You are working on it now: {time}"
                } else {
                    "Paused: {time}"
                },
                time.current_ms(now_ms()),
            );
            let whole = [
                "Stop working",
                if current.running { "Pause" } else { "Resume" },
            ]
            .iter()
            .map(|words| p.ink().capsule_width(true, &tr(words)) + 6.0 * s)
            .sum::<f64>();
            let beside = p.measure(&words, &p.f.body) + whole + 6.0 * s <= inner;
            p.text_mid(&words, &p.f.body, x, line, ui.text, inner);
            if beside {
                self.time_buttons(p, x + inner, y, true);
            } else {
                y += 36.0 * s;
                self.time_buttons(p, x + whole - 6.0 * s, y, true);
            }
            y += 40.0 * s;
        } else {
            let wide = p.ink().capsule_width(true, &tr("Start working"));
            let button = [x, y, wide, 32.0 * s];
            let hit = Hit::Time(Press::Start);
            p.pill_button(button, "isle-play-symbolic", "Start working", hit, false);
            let week = time.of_task(&task.hub);
            if week >= 60_000 {
                let words = with_time("{time} in the last 7 days", week);
                let at = x + wide + 12.0 * s;
                if at + p.measure(&words, &p.f.small) <= x + inner {
                    p.text_mid(&words, &p.f.small, at, line, ui.muted, x + inner - at);
                } else {
                    y += 40.0 * s;
                    y += p.wrapped(&words, &p.f.small, x, y, inner, ui.muted) - 36.0 * s;
                }
            }
            y += 40.0 * s;
            if let Some(other) = &time.current {
                let words = tr("The time of \u{201C}{title}\u{201D} stops then.")
                    .replace("{title}", &named(other.title.as_deref()));
                y += p.wrapped(&words, &p.f.small, x, y, inner, ui.muted) + 4.0 * s;
            }
        }
        y + p.wrapped("Only you see this time.", &p.f.small, x, y, inner, ui.muted) + 8.0 * s
    }

    /// Over every page while a task is worked on or paused: which, how long, and its buttons. Its height.
    pub(super) fn draw_time_bar(&self, p: &Painter, x: f64, y: f64, width: f64) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let time = &self.board.time;
        let Some(current) = &time.current else {
            return 0.0;
        };
        let r = [x, y, width, 44.0 * s];
        p.ink().block(r);
        let end = if self.board.online {
            self.time_buttons(p, x + width - 6.0 * s, y + 6.0 * s, width >= 520.0 * s)
        } else {
            x + width - 12.0 * s
        };
        p.icon(
            "isle-timer-symbolic",
            x + 14.0 * s,
            y + 14.0 * s,
            16.0 * s,
            ui.text,
        );
        let left = x + 38.0 * s;
        let spent = format!(" \u{b7} {}", span(time.current_ms(now_ms())));
        let after = p.measure(&spent, &p.f.task);
        let lead = tr(if current.running {
            "Working on:"
        } else {
            "Paused:"
        });
        let lead_wide = p.measure(&lead, &p.f.body) + 6.0 * s;
        let room = end - left - after - 8.0 * s;
        // A narrow page keeps the task's name rather than the words before it.
        let lead_wide = if room - lead_wide >= 120.0 * s {
            p.text_mid(&lead, &p.f.body, left, r, ui.muted, lead_wide);
            lead_wide
        } else {
            0.0
        };
        let hit = Hit::Time(Press::Now(Do::Show));
        let name = named(current.title.as_deref());
        let most = (room - lead_wide).max(1.0);
        let wide = p.measure(&name, &p.f.task).min(most);
        let at = left + lead_wide;
        let place = [at - 8.0 * s, y + 6.0 * s, wide + 16.0 * s, 32.0 * s];
        p.ink().tint(place, 16.0 * s, p.state(hit));
        p.text_mid(&name, &p.f.task, at, r, ui.text, most);
        p.hit(place, hit);
        p.ring_if(hit, place, 16.0 * s);
        p.text_mid(&spent, &p.f.task, at + wide, r, ui.text, after + 1.0);
        r[3] + 12.0 * s
    }

    /// "Worked today: 1 h 5 min", on My day; none before the first time.
    pub(super) fn time_today(&self) -> Option<String> {
        let time = &self.board.time;
        (!time.pieces.is_empty()).then(|| with_time("Worked today: {time}", time.today(now_ms())))
    }

    pub(super) fn draw_my_time(&self, p: &Painter) {
        let (s, ui) = (p.s, p.ui);
        let time = &self.board.time;
        let now = now_ms();
        let r = self.modal(p, 520. * s, 560. * s, false);
        let (x, w) = (r[0] + 20. * s, r[2] - 40. * s);
        let mut y = r[1] + 16. * s;
        let close = [x + w - 32. * s, y, 32. * s, 32. * s];
        p.button_icon(close, "isle-close-symbolic", Hit::Time(Press::Close));
        let line = [x, y, w, 32. * s];
        p.text_mid("My time", &p.f.title, x, line, ui.text, w - 40. * s);
        y += 42. * s;
        let words = format!(
            "{} \u{b7} {}",
            with_time("Worked today: {time}", time.today(now)),
            with_time("{time} in the last 7 days", time.week(now))
        );
        y += p.wrapped(&words, &p.f.body, x, y, w, ui.text) + 4. * s;
        let words = "Only you see this time.";
        y += p.wrapped(words, &p.f.small, x, y, w, ui.muted) + 12. * s;
        let body = [x - 12. * s, y, w + 24. * s, r[1] + r[3] - 14. * s - y];
        p.clip(body);
        let top = y - self.timed.scroll;
        let mut y = top;
        if time.pieces.is_empty() {
            let words = "Nothing yet. Open a task and press \u{201C}Start working\u{201D}.";
            y += p.wrapped(words, &p.f.body, x, y + 6. * s, w, ui.muted) + 20. * s;
        }
        for piece in &time.pieces {
            y += self.draw_piece(p, piece, [x, y, w]);
        }
        p.unclip();
        self.timed.limit.set((y - top - body[3]).max(0.0));
    }

    fn draw_piece(&self, p: &Painter, piece: &my_time::Piece, [x, y, w]: [f64; 3]) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let at = key(&piece.id);
        let tall = 52. * s;
        let line = [x, y, w, tall];
        if self.timed.removing == Some(at) {
            let yes = p.ink().capsule_width(false, &tr("Delete"));
            let no = p.ink().capsule_width(false, &tr("Cancel"));
            let right = x + w - yes;
            let button = [right, y + 10. * s, yes, 32. * s];
            p.grave_button(button, "Delete", Hit::Time(Press::Sure(at)));
            let button = [right - 8. * s - no, y + 10. * s, no, 32. * s];
            p.pill_button(button, "", "Cancel", Hit::Time(Press::Keep), false);
            let words = with_time(
                "Delete {time}?",
                piece.to_ms.unwrap_or(piece.from_ms) - piece.from_ms,
            );
            p.text_mid(&words, &p.f.body, x, line, ui.text, button[0] - x - 8. * s);
            return tall;
        }
        let mut right = x + w;
        if piece.to_ms.is_some() {
            right -= 32. * s;
            if self.board.online {
                let button = [right, y + 10. * s, 32. * s, 32. * s];
                p.button_small(button, "isle-close-symbolic", Hit::Time(Press::Remove(at)));
            }
            right -= 6. * s;
        }
        let spent = match piece.to_ms {
            Some(to) => span(to - piece.from_ms),
            None => tr("going on"),
        };
        right -= p.measure(&spent, &p.f.body);
        p.text_mid(&spent, &p.f.body, right, line, ui.text, x + w - right);
        let most = right - x - 12. * s;
        let name = named(piece.title.as_deref());
        let upper = [x, y + 6. * s, most, 22. * s];
        let hit = Hit::Time(Press::Task(at));
        if self.board.task_by_hub(&piece.task).is_some() {
            let place = [x - 8. * s, y + 2. * s, most + 12. * s, tall - 4. * s];
            p.ink().tint(place, blocks::ROW_RADIUS * s, p.state(hit));
            p.hit(place, hit);
            p.ring_if(hit, place, blocks::ROW_RADIUS * s);
        }
        let ink = if piece.title.is_some() {
            ui.text
        } else {
            ui.muted
        };
        p.text_mid(&name, &p.f.task, x, upper, ink, most);
        if let Some(from) = super::super::tasks_hub::at_of(piece.from_ms) {
            let words = format!(
                "{}, {}",
                planner::plain_date(from.day, lang()),
                planner::time_words(from.minute, self.twelve.get())
            );
            let lower = [x, y + 27. * s, most, 18. * s];
            p.text_mid(&words, &p.f.small, x, lower, ui.muted, most);
        }
        tall
    }
}

#[cfg(test)]
impl TasksWindow {
    /// On the test hub: a task's time is started, paused, gone on with and stopped, here and on the island, and a piece
    /// of it is deleted. Done, the task is worked on no more.
    pub fn a_task_is_timed() {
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
        wait("not read", &|w| w.board.time.known);
        window(&mut |w| {
            if w.over.is_some() {
                w.close_over(false);
            }
            let list = w.board.first_list().unwrap();
            let id = w.board.add("Посчитать муку", list, 0, None, false);
            w.open_task(id.unwrap(), None);
        });
        let task = |w: &TasksWindow| match w.side {
            Side::Task(id) => w.board.task(id).cloned(),
            _ => None,
        };
        wait("not on the hub", &|w| {
            task(w).is_some_and(|task| !task.hub.is_empty())
        });
        run_for(1500);
        window(&mut |w| w.activate(Hit::Time(Press::Start), false));
        wait("not started", &|w| w.board.time.running());
        window(&mut |w| {
            let on = task(w).unwrap().hub;
            assert!(w.board.time.on_task(&on).is_some());
        });
        run_for(600);
        picture("13-timed", hwnd);
        // The island has its row, and pauses it.
        let row = with_app(|app| app.island.timer.growth());
        assert!(row.is_some_and(|tall| tall > 0.0));
        with_app(|app| app.time_ask(Do::Toggle));
        wait("not paused", &|w| {
            !w.board.time.busy && !w.board.time.running()
        });
        window(&mut |w| w.activate(Hit::Time(Press::Now(Do::Toggle)), false));
        wait("not gone on", &|w| w.board.time.running());
        // Paused on another device: the next minute here says so.
        ask_hub("POST", "/api/v1/me/work", None, &json!({"action": "pause"}));
        with_app(App::time_minute);
        wait("the other device", &|w| !w.board.time.running());
        window(&mut |w| w.activate(Hit::Time(Press::Now(Do::Stop)), false));
        wait("not stopped", &|w| w.board.time.current.is_none());
        window(&mut |w| {
            w.close_side(false);
            w.time_press(Press::Open, false);
        });
        wait("no pieces", &|w| {
            !w.board.time.busy && w.board.time.pieces.len() >= 2
        });
        run_for(600);
        picture("13-pieces", hwnd);
        let before = with_app(|app| app.tasks_window.as_ref().unwrap().board.time.pieces.len());
        window(&mut |w| {
            let at = key(&w.board.time.pieces[0].id);
            w.activate(Hit::Time(Press::Remove(at)), false);
            w.activate(Hit::Time(Press::Sure(at)), false);
        });
        wait("not deleted", &|w| {
            Some(w.board.time.pieces.len() + 1) == before
        });
        // Done: nobody works on it any more.
        window(&mut |w| {
            w.close_over(false);
            let id = w.board.tasks.iter().find(|t| t.title == "Посчитать муку");
            let id = id.unwrap().id;
            w.open_task(id, None);
            w.activate(Hit::Time(Press::Start), false);
        });
        wait("not started again", &|w| w.board.time.running());
        window(&mut |w| w.activate(Hit::Done, false));
        window(&mut |w| assert!(w.board.time.current.is_none()));
        run_for(1500);
        window(&mut |w| w.board.query_time());
        wait("still on", &|w| {
            !w.board.time.busy && w.board.time.current.is_none()
        });
        let said = ask_hub("POST", "/api/v1/me/work", None, &json!({"action": "stop"}));
        assert!(said["current"].is_null());
        let row = with_app(|app| app.island.timer.growth());
        assert_eq!(row, Some(0.0));
        window(&mut |w| w.close_side(false));
    }
}
