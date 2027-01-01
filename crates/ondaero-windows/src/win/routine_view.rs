// SPDX-License-Identifier: GPL-3.0-or-later

//! The person's own routine in the Tasks window: the next step over My day, and a window with all there is to know of
//! it here, or how to have the phone share it.

use std::cell::Cell;

use super::{Hit, Over, Painter, TasksWindow, lang, planner, tr};
use crate::my_routine::{Act, Routine, Signal};
use crate::planner::Ask;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Press {
    Open,
    Close,
    Now(Act),
}

#[derive(Default)]
pub(super) struct State {
    pub scroll: f64,
    pub limit: Cell<f64>,
}

const ACTS: [(Act, &str); 3] = [
    (Act::Done, "Done"),
    (Act::Later, "In 10 minutes"),
    (Act::Skip, "Skip"),
];

/// Where the phone has it: the steps, in order.
const HOW: [&str; 3] = [
    "On your phone open Ondaero, then Settings, then \u{201C}My routine\u{201D}.",
    "Turn it on and add what you do every day: breakfast, lunch, a walk.",
    "Lower on that page, under \u{201C}Personal devices\u{201D}, choose this computer.",
];

fn phase_words(phase: &str) -> &'static str {
    match phase {
        "active" => "Your day is on",
        "nap" => "A short sleep",
        "possible" => "The phone asks whether you are up",
        "winding" => "The phone asks whether your day is over",
        _ => "You are resting",
    }
}

impl TasksWindow {
    pub(super) fn routine_press(&mut self, press: Press, keyboard: bool) {
        match press {
            Press::Open => {
                if self.over.is_some() {
                    self.close_over(false);
                }
                self.finish_edit(true);
                self.routine = State::default();
                self.over = Some(Over::Routine);
                self.focus = Some(Hit::Routine(Press::Close));
            }
            Press::Close => self.close_over(keyboard),
            Press::Now(act) => {
                let id = super::super::tasks_hub::new_id();
                if self.board.online
                    && let Some(message) = self.board.routine.act(act, &id)
                {
                    self.board.asks.push(Ask::Routine(message));
                    // The buttons are gone until the phone answers.
                    self.focus = Some(Hit::Routine(if self.over == Some(Over::Routine) {
                        Press::Close
                    } else {
                        Press::Open
                    }));
                }
            }
        }
    }

    pub(super) fn routine_named(&self, press: Press) -> Option<String> {
        Some(tr(match press {
            Press::Open => "My routine",
            Press::Close => "Close",
            Press::Now(act) => ACTS.iter().find(|one| one.0 == act)?.1,
        }))
    }

    /// The step a button is of.
    pub(super) fn routine_whose(&self, press: Press) -> Option<String> {
        let day = self.board.routine.next()?;
        (press != Press::Close).then(|| day.title.clone())
    }

    pub(super) fn routine_wheel(&mut self, step: f64) -> bool {
        let before = self.routine.scroll;
        self.routine.scroll = (before - step).clamp(0.0, self.routine.limit.get());
        before != self.routine.scroll
    }

    /// "14:30", with the day when it is not today.
    fn routine_time(&self, at_ms: i64) -> Option<String> {
        let at = super::super::tasks_hub::at_of(at_ms).filter(|_| at_ms > 0)?;
        let time = planner::time_words(at.minute, self.twelve.get());
        let today = super::super::tasks_hub::today();
        Some(if at.day == today {
            time
        } else {
            format!("{}, {time}", planner::day_words(at.day, today, lang()))
        })
    }

    /// The buttons of the next step that there are now.
    fn routine_acts(&self) -> impl Iterator<Item = (Act, &'static str)> {
        let routine: &Routine = &self.board.routine;
        let waits = routine.waits() || !self.board.online;
        let late = routine.may_wait(super::super::tasks_hub::now_ms());
        ACTS.into_iter()
            .filter(move |(act, _)| !waits && (late || *act != Act::Later))
    }

    /// Over My day: the routine's next step, when, and "Done". Its height.
    pub(super) fn draw_routine_bar(&self, p: &Painter, x: f64, y: f64, width: f64) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let routine = &self.board.routine;
        let Some(day) = routine.next() else {
            return 0.0;
        };
        let r = [x, y, width, 44.0 * s];
        p.ink().block(r);
        let hit = Hit::Routine(Press::Open);
        let mut end = x + width - 6.0 * s;
        if routine.waits() {
            let words = tr("Sent to the phone");
            let wide = p.measure(&words, &p.f.small);
            end -= wide + 8.0 * s;
            p.text_mid(&words, &p.f.small, end, r, ui.muted, wide + 1.0);
        } else if self.board.online {
            let words = tr("Done");
            let wide = p.ink().capsule_width(true, &words);
            end -= wide;
            let button = [end, y + 6.0 * s, wide, 32.0 * s];
            let press = Hit::Routine(Press::Now(Act::Done));
            p.pill_button(button, "isle-check-symbolic", "Done", press, false);
        }
        p.icon("isle-repeat", x + 14.0 * s, y + 14.0 * s, 16.0 * s, ui.text);
        let left = x + 38.0 * s;
        let when = self
            .routine_time(day.at_ms)
            .map_or_else(String::new, |at| format!(" \u{b7} {at}"));
        let after = p.measure(&when, &p.f.task);
        let lead = tr("My routine:");
        let lead_wide = p.measure(&lead, &p.f.body) + 6.0 * s;
        let room = end - left - after - 16.0 * s;
        // A narrow page keeps the step's name rather than the words before it.
        let lead_wide = if room - lead_wide >= 120.0 * s {
            p.text_mid(&lead, &p.f.body, left, r, ui.muted, lead_wide);
            lead_wide
        } else {
            0.0
        };
        let most = (room - lead_wide).max(1.0);
        let wide = p.measure(&day.title, &p.f.task).min(most);
        let at = left + lead_wide;
        let place = [at - 8.0 * s, y + 6.0 * s, wide + 16.0 * s, 32.0 * s];
        p.ink().tint(place, 16.0 * s, p.state(hit));
        p.text_mid(&day.title, &p.f.task, at, r, ui.text, most);
        p.hit(place, hit);
        p.ring_if(hit, place, 16.0 * s);
        p.text_mid(&when, &p.f.task, at + wide, r, ui.text, after + 1.0);
        r[3] + 12.0 * s
    }

    pub(super) fn draw_routine(&self, p: &Painter) {
        let (s, ui) = (p.s, p.ui);
        let tall = if self.board.routine.day.is_some() {
            300.
        } else {
            350.
        };
        let r = self.modal(p, 480. * s, tall * s, false);
        let (x, w) = (r[0] + 20. * s, r[2] - 40. * s);
        let mut y = r[1] + 16. * s;
        let close = [x + w - 32. * s, y, 32. * s, 32. * s];
        p.button_icon(close, "isle-close-symbolic", Hit::Routine(Press::Close));
        let line = [x, y, w, 32. * s];
        p.text_mid("My routine", &p.f.title, x, line, ui.text, w - 40. * s);
        y += 42. * s;
        let body = [x - 12. * s, y, w + 24. * s, r[1] + r[3] - 14. * s - y];
        p.clip(body);
        let top = y - self.routine.scroll;
        let used = match &self.board.routine.day {
            Some(_) => self.draw_routine_day(p, [x, top, w]),
            None => self.draw_routine_how(p, [x, top, w]),
        };
        p.unclip();
        self.routine.limit.set((used - body[3]).max(0.0));
    }

    fn draw_routine_day(&self, p: &Painter, [x, top, w]: [f64; 3]) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let routine = &self.board.routine;
        let Some(day) = &routine.day else {
            return 0.0;
        };
        let mut y = top;
        let mut words = tr(phase_words(&day.phase));
        if day.total > 0 {
            let count = tr("{done} of {total} done")
                .replace("{done}", &day.done.to_string())
                .replace("{total}", &day.total.to_string());
            words = format!("{words} \u{b7} {count}");
        }
        y += p.wrapped(&words, &p.f.body, x, y, w, ui.text) + 18. * s;
        if routine.next().is_some() {
            y += p.wrapped("Next", &p.f.small, x, y, w, ui.muted) + 2. * s;
            y += p.wrapped(&day.title, &p.f.title, x, y, w, ui.text) + 2. * s;
            if let Some(at) = self.routine_time(day.at_ms) {
                y += p.wrapped(&at, &p.f.body, x, y, w, ui.text);
            }
            y += 14. * s;
            if routine.waits() {
                let words = "Sent to the phone. It changes here once the phone has taken it in.";
                y += p.wrapped(words, &p.f.body, x, y, w, ui.muted);
            } else if !self.board.online {
                let words = "No connection to the hub: mark it on the phone for now.";
                y += p.wrapped(words, &p.f.body, x, y, w, ui.muted);
            }
            let mut at = x;
            let mut row = 0.0;
            for (act, words) in self.routine_acts() {
                let wide = p.ink().capsule_width(false, &tr(words));
                if at > x && at + wide > x + w {
                    at = x;
                    y += 40. * s;
                }
                let button = [at, y, wide, 32. * s];
                let hit = Hit::Routine(Press::Now(act));
                if act == Act::Done {
                    p.main_button(button, "", words, hit);
                } else {
                    p.pill_button(button, "", words, hit, false);
                }
                at += wide + 8. * s;
                row = 32. * s;
            }
            y += row + 20. * s;
        } else {
            let words = "Nothing is ahead. What you do every day is added on the phone.";
            y += p.wrapped(words, &p.f.body, x, y, w, ui.muted) + 20. * s;
        }
        let words = "Only you see it. Your phone keeps the routine: change it there, in Settings, \u{201C}My routine\u{201D}.";
        y += p.wrapped(words, &p.f.small, x, y, w, ui.muted);
        y - top
    }

    fn draw_routine_how(&self, p: &Painter, [x, top, w]: [f64; 3]) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let mut y = top;
        let words = "What you do every day, one step after another. Your phone keeps it and reminds you; here you see the next step and mark it done.";
        y += p.wrapped(words, &p.f.body, x, y, w, ui.text) + 16. * s;
        y += p.wrapped("To see it on this computer", &p.f.head, x, y, w, ui.text) + 8. * s;
        for (i, words) in HOW.iter().enumerate() {
            let number = format!("{}.", i + 1);
            p.text(&number, &p.f.body, x, y, ui.muted, 20. * s);
            y += p.wrapped(words, &p.f.body, x + 22. * s, y, w - 22. * s, ui.text) + 8. * s;
        }
        y += 8. * s;
        let words = "Only you see it: not your team, and not assistants.";
        y += p.wrapped(words, &p.f.small, x, y, w, ui.muted);
        y - top
    }
}

impl super::super::App {
    /// This computer's own word for the phone: sent now, or once the line is up.
    pub(in crate::win) fn routine_signal(&mut self, signal: Signal) {
        let now = super::super::tasks_hub::now_ms();
        self.planner_mut().routine.signal(signal, now);
        self.routine_tell();
    }

    /// Whether something went.
    pub(in crate::win) fn routine_tell(&mut self) -> bool {
        let now = super::super::tasks_hub::now_ms();
        let board = self.planner_mut();
        if !board.online {
            return false;
        }
        let id = super::super::tasks_hub::new_id();
        let message = board.routine.signal_out(now, &id);
        message.is_some_and(|message| {
            super::super::sync::send(&message);
            true
        })
    }

    /// Windows is going down (`flags`: WM_ENDSESSION's second word). Signing out and an update of this program are no
    /// shutdown, and a computer that goes off with nobody at it says nothing of its person.
    pub(in crate::win) fn routine_ends(&mut self, flags: u32) {
        const CLOSE_APP: u32 = 0x1;
        const LOG_OFF: u32 = 0x8000_0000;
        if flags & (CLOSE_APP | LOG_OFF) != 0
            || super::super::apps::idle_ms() >= crate::my_routine::AWAY_MS
        {
            return;
        }
        self.settings.turned_off = true;
        let _ = self.settings.save(&self.settings_path);
        self.planner_mut()
            .routine
            .signal(Signal::Shutdown, super::super::tasks_hub::now_ms());
        if self.routine_tell() {
            // The line looks at what waits every 200 ms; Windows gives a program five seconds.
            std::thread::sleep(std::time::Duration::from_millis(600));
        }
    }

    /// At the start: the computer was turned off the last time, and is on again.
    pub(in crate::win) fn routine_starts(&mut self) {
        if std::mem::take(&mut self.settings.turned_off) {
            let _ = self.settings.save(&self.settings_path);
            self.routine_signal(Signal::Start);
        }
    }
}

#[cfg(test)]
impl TasksWindow {
    /// On the test hub, with a phone that joins and shares its routine (`ONDAERO_TEST_PHONE`: the file its token goes
    /// to; what it was told is in the same name with ".log"): the step is seen and marked, and the computer's own word
    /// reaches the phone.
    /// On the test hub: a view kept by another device comes here, one kept here goes there, and a deleted one is gone.
    pub fn views_are_shared() {
        use super::super::shelf::tests::{picture, run_for};
        use super::super::tasks_hub::ask_hub;
        use super::super::{App, with_app};
        use serde_json::json;
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
            // As after any message to the window.
            with_app(|app| app.keep_panels(super::super::Mode::Tasks));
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
        let names = || -> Vec<String> {
            let all = ask_hub("GET", "/api/v1/lists", None, &json!({}))["views"].clone();
            let all = all.as_array().unwrap().iter();
            all.map(|one| one["name"].as_str().unwrap().to_owned())
                .collect()
        };
        let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd));
        let hwnd = hwnd.unwrap().unwrap();
        window(&mut |w| {
            if w.over.is_some() {
                w.close_over(false);
            }
            w.close_side(false);
            assert!(w.board.keeps_views());
        });
        let site = |id: &str, view: serde_json::Value| {
            ask_hub("PUT", &format!("/api/v1/views/{id}"), None, &view);
        };
        let late =
            json!({"name": "Срочное моё", "status": "open", "priority": "P1", "person": "me"});
        site("from-site", late.clone());
        let named =
            |w: &TasksWindow, name: &str| w.own_views().find(|v| v.name == name).map(|v| v.id);
        wait("the site's view is not here", &|w| {
            named(w, "Срочное моё").is_some()
        });
        window(&mut |w| {
            let id = named(w, "Срочное моё").unwrap();
            w.go(planner::View::Custom(id));
            assert!(w.more.priority == Some(Some(1)) && w.assignee.as_ref() == Some(&w.board.me.0));
        });
        run_for(600);
        picture("15-view-of-site", hwnd);
        // Kept here: the hub has it, then its other name.
        window(&mut |w| {
            w.go(planner::View::All);
            w.filter = planner::Filter::Overdue;
            w.more.priority = Some(None);
            w.activate(Hit::CreateView, false);
        });
        run_for(600);
        picture("15-view-save", hwnd);
        window(&mut |w| {
            w.text = "С компьютера".into();
            w.dialog_yes();
        });
        let has = |name: &str| {
            (0..50).any(|_| {
                run_for(100);
                names().iter().any(|one| one == name)
            })
        };
        assert!(has("С компьютера"));
        wait("never told as taken", &|w| {
            w.own_views().all(|view| !view.unsent)
        });
        window(&mut |w| {
            let id = named(w, "С компьютера").unwrap();
            w.ask_view(Some(id));
            w.text = "Просрочка".into();
            w.dialog_yes();
        });
        assert!(has("Просрочка") && names().len() == 2);
        // Another name given elsewhere to the one in sight.
        let mut other = late;
        other["name"] = json!("Важное моё");
        site("from-site", other);
        wait("the other name did not come", &|w| {
            named(w, "Важное моё").is_some()
        });
        // Deleted here, and there.
        window(&mut |w| {
            let id = named(w, "Просрочка").unwrap();
            w.go(planner::View::Custom(id));
            let actions = w.page_actions();
            let at = actions.iter().position(|one| one.0 == "Delete view");
            w.activate(Hit::Gear, true);
            w.activate(Hit::Pop(at.unwrap()), true);
            assert!(named(w, "Просрочка").is_none());
        });
        assert!((0..50).any(|_| {
            run_for(100);
            names() == ["Важное моё"]
        }));
        window(&mut |w| {
            let id = named(w, "Важное моё").unwrap();
            w.go(planner::View::Custom(id));
        });
        ask_hub("DELETE", "/api/v1/views/from-site", None, &json!({}));
        wait("still here", &|w| {
            w.saved.is_empty() && w.view == planner::View::All
        });
        run_for(600);
        picture("15-view-gone", hwnd);
    }

    pub fn a_routine_is_shared(file: &std::path::Path) {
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
        let told = |words: &str| {
            let log = file.with_extension("log");
            (0..50).any(|_| {
                run_for(100);
                std::fs::read_to_string(&log).is_ok_and(|log| log.contains(words))
            })
        };
        let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd));
        let hwnd = hwnd.unwrap().unwrap();
        window(&mut |w| {
            if w.over.is_some() {
                w.close_over(false);
            }
            w.close_side(false);
            w.go(planner::View::MyDay);
            assert!(w.board.routine.known && w.board.routine.day.is_none());
        });
        let code = ask_hub("POST", "/v1/invites", None, &json!({"role": "owner"}));
        let proof = crate::line::proof(
            code["code"].as_str().unwrap(),
            code["url"].as_str().unwrap(),
        );
        let phone =
            json!({"proof": proof, "name": "Телефон", "kind": "phone", "platform": "Android"});
        let join = ask_hub("POST", "/v1/join", None, &phone);
        let path = format!("/v1/joins/{}", join["join"].as_str().unwrap());
        ask_hub("POST", &path, None, &json!({"allow": true}));
        let said = ask_hub("GET", &path, None, &json!({}));
        std::fs::write(file, said["token"].as_str().unwrap()).unwrap();
        wait("not shared", &|w| {
            w.board
                .routine
                .next()
                .is_some_and(|day| day.title == "Обед")
        });
        // The phone that asked to come in had opened the settings.
        with_app(App::open_tasks);
        run_for(600);
        picture("14-routine-bar", hwnd);
        window(&mut |w| w.activate(Hit::Routine(Press::Open), false));
        run_for(600);
        picture("14-routine", hwnd);
        window(&mut |w| {
            w.activate(Hit::Routine(Press::Now(Act::Done)), false);
            assert!(w.board.routine.waits());
        });
        wait("not taken in", &|w| {
            let next = w.board.routine.next();
            next.is_some_and(|day| day.title == "Прогулка") && !w.board.routine.waits()
        });
        assert!(told("done c.1"));
        with_app(|app| app.routine_signal(Signal::Resume));
        assert!(told("resume"));
        run_for(900);
        picture("14-routine-next", hwnd);
        window(&mut |w| w.close_over(false));
    }
}
