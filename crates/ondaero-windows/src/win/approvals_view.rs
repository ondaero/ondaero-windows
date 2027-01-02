// SPDX-License-Identifier: GPL-3.0-or-later

//! The Tasks window's Requests: what the person's assistants ask to do, with what each thing was and will be, before
//! it is done. Nothing of it happens without a yes here or in another of the person's own apps.

use std::cell::Cell;

use super::{Hit, Over, Painter, TasksWindow, blocks, lang, planner, tr};
use crate::approvals::{self, Approval, Said};
use crate::people_files::key;
use crate::planner::Ask;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Press {
    Open,
    Close,
    /// Asked of the hub again.
    Again,
    /// By `people_files::key` of the request, never by its place in the list.
    Yes(u64),
    No(u64),
}

#[derive(Default)]
pub(super) struct State {
    pub scroll: f64,
    pub limit: Cell<f64>,
    /// Why the last answer did nothing.
    pub trouble: Option<String>,
}

/// Why something was not done, as the hub says it; what it says to an assistant is put for a person.
fn why_words(why: &str) -> String {
    if why.contains("the result changed") {
        tr("What it is about was changed after the assistant asked. Let it ask again.")
    } else {
        why.to_owned()
    }
}

/// Said at the top of an answer's outcome.
fn said_words(said: &Said) -> String {
    match said {
        Said::Done => tr("Approved: it is done"),
        Said::Rejected => tr("Rejected: nothing was changed"),
        Said::Gone => tr("This request was answered already, withdrawn or ran out."),
        Said::NotDone(why) => {
            let words = tr("It was not done.");
            match why {
                Some(why) => format!("{words} {}", why_words(why)),
                None => words,
            }
        }
        Said::Failed => tr("The hub did not take the answer. Try again."),
    }
}

/// A moment in epoch milliseconds: "January 5, 09:30".
fn moment(ms: i64, twelve: bool) -> Option<String> {
    let at = super::super::tasks_hub::at_of(ms)?;
    Some(format!(
        "{}, {}",
        planner::plain_date(at.day, lang()),
        planner::time_words(at.minute, twelve)
    ))
}

/// A date or a moment of the hub as a person reads it; words that are neither stay.
fn when(text: &str, twelve: bool) -> Option<String> {
    if text.len() == 10 {
        return crate::calendar::Day::parse(text).map(|day| planner::plain_date(day, lang()));
    }
    moment(approvals::ms_of(text)?, twelve)
}

impl TasksWindow {
    /// What a field of a request has, for a person: the name behind an id, a date, a moment.
    fn read(&self, field: &str, text: &str) -> Option<String> {
        if let Some(words) = approvals::value_words(field, text) {
            return Some(tr(words));
        }
        let board = &self.board;
        match field {
            "list_id" => {
                let list = board.lists.iter().find(|list| list.hub == text);
                return list.map(|list| super::super::ru::list_name(&list.name));
            }
            "space_id" => return Some(board.space_name(text)).filter(|name| !name.is_empty()),
            "column_id" => {
                let mut columns = board.lists.iter().flat_map(|list| &list.columns);
                let column = columns.find(|column| column.hub == text)?;
                return Some(super::super::ru::own(&column.name));
            }
            "assignee_ids" | "assignee_id" => {
                let one = board.members.iter().find(|one| one.person == text);
                return one.map(|one| one.name.clone());
            }
            // Its key among the others says nothing to a person.
            "rank" => return Some(tr("another place")),
            // Words people wrote are never taken for a date.
            "title" | "name" | "note" | "text" | "description" | "summary" | "reason" => {
                return None;
            }
            _ => {}
        }
        when(text, self.twelve.get())
    }

    /// The requests, over whatever the Tasks window shows.
    pub fn open_approvals(&mut self) {
        if self.over.is_some() {
            self.close_over(false);
        }
        self.finish_edit(true);
        self.asked = State::default();
        self.over = Some(Over::Approvals);
        self.focus = Some(Hit::Approval(Press::Close));
        self.board.query_approvals();
    }

    pub(super) fn approval_press(&mut self, press: Press, keyboard: bool) {
        match press {
            Press::Open => self.open_approvals(),
            Press::Close => self.close_over(keyboard),
            Press::Again => self.board.query_approvals(),
            Press::Yes(at) | Press::No(at) => {
                let all = &mut self.board.approvals;
                let id = all.waiting.iter().find(|one| key(&one.id) == at);
                let Some(id) = id.map(|one| one.id.clone()) else {
                    return;
                };
                if all.answer(&id) {
                    self.asked.trouble = None;
                    let yes = matches!(press, Press::Yes(_));
                    self.board.asks.push(Ask::Decide { id, yes });
                }
            }
        }
    }

    /// How the person's answer to a request went.
    pub fn approval_said(&mut self, said: &Said) {
        let words = said_words(said);
        if self.over == Some(Over::Approvals) {
            // The one answered is gone, and the focus was on it.
            if *said != Said::Failed {
                self.focus = Some(Hit::Approval(Press::Close));
            }
            if matches!(said, Said::NotDone(_) | Said::Gone | Said::Failed) {
                self.asked.trouble = Some(words);
                self.asked.scroll = 0.0;
                return;
            }
        }
        self.toast = Some(words);
    }

    pub(super) fn approvals_wheel(&mut self, step: f64) -> bool {
        let before = self.asked.scroll;
        self.asked.scroll = (before - step).clamp(0.0, self.asked.limit.get());
        before != self.asked.scroll
    }

    /// The request a button belongs to, in words.
    pub(super) fn approval_named(&self, press: Press) -> Option<String> {
        let (Press::Yes(at) | Press::No(at)) = press else {
            return None;
        };
        let all = &self.board.approvals.waiting;
        let one = all.iter().find(|one| key(&one.id) == at)?;
        let title = tr(one.title());
        Some(match one.about() {
            Some(about) => format!("{title}: {about}"),
            None => title,
        })
    }

    pub(super) fn draw_approvals(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let all = &self.board.approvals;
        let r = self.modal(p, 560. * s, 620. * s, false);
        let x = r[0] + 20. * s;
        let w = r[2] - 40. * s;
        let mut y = r[1] + 16. * s;
        p.button_icon(
            [x + w - 32. * s, y, 32. * s, 32. * s],
            "isle-close-symbolic",
            Hit::Approval(Press::Close),
        );
        p.text_mid(
            "Requests from assistants",
            &p.f.title,
            x,
            [x, y, w, 32. * s],
            ui.text,
            w - 40. * s,
        );
        y += 42. * s;
        y += p.wrapped(
            "What your assistants ask to do. Nothing happens until you approve it here.",
            &p.f.small,
            x,
            y,
            w,
            ui.muted,
        ) + 12. * s;
        if let Some(trouble) = &self.asked.trouble {
            y += p.heeded(trouble, &p.f.small, x, y, w, ui.danger) + 12. * s;
        }
        let body = [x - 4. * s, y, w + 8. * s, r[1] + r[3] - 14. * s - y];
        p.clip(body);
        let top = y - self.asked.scroll;
        let mut y = top;
        if all.heard == Some(false) || !self.board.on_hub() {
            y += p.heeded(
                "The hub could not be reached. Requests are shown again once it can be.",
                &p.f.body,
                x,
                y,
                w,
                ui.text,
            ) + 12. * s;
            let again = p.ink().capsule_width(false, &tr("Try again"));
            let button = [x, y, again, 32. * s];
            p.pill_button(button, "", "Try again", Hit::Approval(Press::Again), false);
            y += 48. * s;
        } else if all.waiting.is_empty() {
            let words = if all.heard.is_none() {
                "Waiting for the hub\u{2026}"
            } else {
                "Nothing is waiting for you."
            };
            super::super::spoken::heed(&tr(words));
            p.text(words, &p.f.body, x, y + 6. * s, ui.muted, w);
            y += 44. * s;
        }
        for one in &all.waiting {
            y += self.draw_approval(p, one, x, y, w) + 12. * s;
        }
        if !all.decided.is_empty() {
            p.text("Decided", &p.f.head, x, y + 8. * s, ui.text, w);
            y += 42. * s;
            for one in &all.decided {
                let title = tr(one.title());
                let name = match one.about() {
                    Some(about) => format!("{title}: {about}"),
                    None => title,
                };
                p.text(&name, &p.f.body, x, y, ui.text, w);
                let state = tr(approvals::state_words(&one.state));
                let mut words = format!("{} \u{b7} {state}", one.who);
                if let Some(error) = &one.error {
                    words = format!("{words}: {}", why_words(error));
                }
                y += 22. * s;
                y += p.wrapped(&words, &p.f.small, x, y, w, ui.muted) + 12. * s;
            }
        }
        p.unclip();
        self.asked.limit.set((y - top - body[3]).max(0.0));
    }

    /// One request on a sheet of its own; its height.
    fn draw_approval(&self, p: &Painter, one: &Approval, x: f64, y: f64, w: f64) -> f64 {
        let tall = self.approval_lines(p, one, x, y, w, false);
        p.fill([x, y, w, tall], blocks::FIELD_RADIUS * p.s, p.ui.control);
        self.approval_lines(p, one, x, y, w, true)
    }

    fn approval_lines(
        &self,
        p: &Painter,
        one: &Approval,
        x: f64,
        y: f64,
        w: f64,
        draw: bool,
    ) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let (left, wide) = (x + 14. * s, w - 28. * s);
        let mut at = y + 12. * s;
        // Measured first, for the sheet behind it, then drawn.
        let put = |words: &str, font, x: f64, at: f64, wide: f64, ink| {
            if draw {
                p.wrapped(words, font, x, at, wide, ink)
            } else {
                p.wrapped_height(words, font, wide)
            }
        };
        at += put(one.title(), &p.f.head, left, at, wide, ui.text) + 2. * s;
        let twelve = self.twelve.get();
        let until = moment(one.until_ms, twelve).map(|when| {
            let words = tr("waits until {when}").replace("{when}", &when);
            format!("{} \u{b7} {words}", one.who)
        });
        let until = until.unwrap_or_else(|| one.who.clone());
        at += put(&until, &p.f.small, left, at, wide, ui.muted) + 10. * s;
        for change in &one.changes {
            let title = change["title"].as_str().unwrap_or_default();
            let place = ["list", "space", "calendar"]
                .into_iter()
                .find_map(|key| change[key].as_str());
            if !title.is_empty() {
                at += put(title, &p.f.nav.strong, left, at, wide, ui.text) + 2. * s;
            }
            if let Some(place) = place {
                let place = super::super::ru::list_name(place);
                at += put(&place, &p.f.small, left, at, wide, ui.muted) + 4. * s;
            }
            let label = 124. * s;
            let none = tr("none");
            for line in approvals::lines(
                change,
                &|field, text| self.read(field, text),
                [&tr("yes"), &none],
            ) {
                let name = tr(&approvals::field_words(&line.field));
                let value = match (line.before, line.after) {
                    // Set for the first time: there is nothing to compare it with.
                    (Some(was), Some(will)) if was == none => will,
                    (Some(was), Some(will)) => format!("{was} \u{2192} {will}"),
                    (Some(was), None) => was,
                    (None, will) => will.unwrap_or_default(),
                };
                let high = put(&name, &p.f.small, left, at, label - 10. * s, ui.muted);
                let value = put(&value, &p.f.small, left + label, at, wide - label, ui.text);
                at += high.max(value) + 4. * s;
            }
            for (key, words, ink) in [
                ("invitations_to", "Will be notified: {names}", ui.danger),
                ("overlaps", "At the same time: {names}", ui.muted),
            ] {
                if let Some(names) = approvals::names(&change[key]) {
                    let words = tr(words).replace("{names}", &names);
                    at += put(&words, &p.f.small, left, at, wide, ink) + 4. * s;
                }
            }
            at += 8. * s;
        }
        if self.board.approvals.answering(&one.id) {
            at += put(
                "Waiting for the hub\u{2026}",
                &p.f.small,
                left,
                at + 8. * s,
                wide,
                ui.muted,
            ) + 16. * s;
        } else {
            if draw {
                let yes = p.ink().capsule_width(false, &tr("Approve"));
                let no = p.ink().capsule_width(false, &tr("Reject"));
                let id = key(&one.id);
                let button = [left, at, yes, 32. * s];
                p.pill_button(button, "", "Approve", Hit::Approval(Press::Yes(id)), true);
                let button = [left + yes + 8. * s, at, no, 32. * s];
                p.pill_button(button, "", "Reject", Hit::Approval(Press::No(id)), false);
            }
            at += 32. * s;
        }
        at + 12. * s - y
    }
}

#[cfg(test)]
impl TasksWindow {
    /// On the test hub: an assistant takes a task, is stuck and says so; the person takes the task back. Then it asks
    /// for three things and is told yes, no and yes: what it asks for is done only after the yes.
    pub fn an_assistant_asks() {
        use super::super::shelf::tests::{picture, run_for};
        use super::super::tasks_hub::ask_hub;
        use super::super::{App, with_app};
        use serde_json::{Value, json};
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
            with_app(App::tasks_tell);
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
        let scopes = ["tasks:read", "tasks:write"];
        let made = json!({"name": "Claude Code", "scopes": scopes, "all_spaces": true});
        let made = ask_hub("POST", "/api/v1/tokens", None, &made);
        let token = made["token"].as_str().unwrap().to_owned();
        let tool = |name: &str, args: Value| {
            let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                              "params": {"name": name, "arguments": args}});
            let answer = ask_hub("POST", "/mcp", Some(&token), &call);
            let result = &answer["result"];
            assert!(
                result.is_object() && result["isError"] != true,
                "{name} {answer}"
            );
            result["structuredContent"].clone()
        };
        let task = tool("create_task", json!({"title": "Ответить поставщику муки"}));
        let task = task["id"]
            .as_str()
            .or(task["task_id"].as_str())
            .unwrap()
            .to_owned();
        let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd))
            .unwrap()
            .unwrap();
        wait("no task", &|w| w.board.task_by_hub(&task).is_some());
        window(&mut |w| {
            if w.over.is_some() {
                w.close_over(false);
            }
            let id = w.board.task_by_hub(&task).unwrap();
            w.open_task(id, None);
        });
        tool("claim_task", json!({"task_id": task}));
        let report = "Письмо написано, но не отправлено.";
        let report = json!({"task_id": task, "outcome": "partial", "summary": report});
        tool("add_test_report", report);
        let stuck = "нет доступа к почте";
        let status = json!({"task_id": task, "status": "blocked", "reason": stuck});
        tool("set_task_status", status);
        wait("not stuck", &|w| {
            let work = w.board.work.of(&task).unwrap();
            work.blocked.as_deref() == Some(stuck) && work.reports == 1
        });
        run_for(400);
        window(&mut |w| w.panel_scroll = w.most_panel.get());
        with_app(App::draw_tasks);
        run_for(600);
        picture("10-work", hwnd);
        let held = |w: &TasksWindow| {
            let id = w.board.task_by_hub(&task).unwrap();
            w.holder_words(w.board.task(id).unwrap())
        };
        window(&mut |w| {
            assert!(held(w).is_some());
            w.activate(Hit::WorkFree, false);
        });
        wait("not freed", &|w| held(w).is_none());

        // The hub keeps it off the task taken back: it asks about another one.
        let task = tool("create_task", json!({"title": "Заказать коробки"}));
        let task = task["id"]
            .as_str()
            .or(task["task_id"].as_str())
            .unwrap()
            .to_owned();
        wait("no other", &|w| w.board.task_by_hub(&task).is_some());
        let path = format!("/api/v1/integrations/{}", made["id"].as_str().unwrap());
        ask_hub("PATCH", &path, None, &json!({"approval": true}));
        tool("complete_task", json!({"task_id": task}));
        tool("delete_task", json!({"task_id": task}));
        let now = tool("get_task", json!({"task_id": task}));
        let new = "Позвонить поставщику";
        let change = json!({"task_id": task, "expected_version": now["version"], "title": new});
        tool("update_task_preview", json!({"tasks": [change]}));
        wait("nothing asked", &|w| w.board.approvals.waiting.len() == 3);
        let alert = with_app(|app| {
            app.island
                .alerts
                .shown
                .as_ref()
                .map(|one| one.title.clone())
        });
        let alert = alert.flatten().unwrap_or_default();
        let why = with_app(|app| {
            let by = crate::win::island::CLOSED_BY.with(|by| by.get());
            format!(
                "{:?}, hidden {}, {by:?}",
                app.island.state, app.island.hidden
            )
        });
        assert!(alert.contains("Claude Code"), "the island: {alert} {why:?}");
        with_app(App::open_approvals);
        run_for(300);
        wait("not heard", &|w| w.board.approvals.heard == Some(true));
        run_for(600);
        let drawn = with_app(|app| {
            let window = app.tasks_window.as_ref().unwrap();
            let drawn = window.draw(&app.graphics, false);
            let seen = window.rect_of(Hit::Approval(Press::Close))[2] > 0.0;
            (drawn.is_ok(), seen, window.over)
        });
        assert_eq!(drawn, Some((true, true, Some(Over::Approvals))));
        picture("11-asked", hwnd);
        let press = |tool: &str, yes: bool| {
            window(&mut |w| {
                let all = &w.board.approvals.waiting;
                let at = key(&all.iter().find(|one| one.tool == tool).unwrap().id);
                let press = if yes { Press::Yes(at) } else { Press::No(at) };
                w.activate(Hit::Approval(press), false);
            });
        };
        let of = |w: &TasksWindow| {
            let id = w.board.task_by_hub(&task)?;
            w.board.task(id).map(|one| (one.title.clone(), one.done))
        };
        window(&mut |w| assert_ne!(of(w).unwrap().0, new));
        press("update_task_preview", true);
        wait("not renamed", &|w| {
            of(w).unwrap().0 == new && w.board.approvals.waiting.len() == 2
        });
        press("delete_task", false);
        wait("still asked", &|w| w.board.approvals.waiting.len() == 1);
        window(&mut |w| assert!(!of(w).unwrap().1));
        // Asked before the task was renamed: what was shown then is not what would be done now.
        press("complete_task", true);
        wait("no word of why", &|w| w.asked.trouble.is_some());
        window(&mut |w| {
            let changed = why_words("the result changed");
            assert!(w.asked.trouble.as_ref().unwrap().contains(&changed));
            assert!(!of(w).unwrap().1);
        });
        run_for(600);
        picture("11-changed", hwnd);
        tool("complete_task", json!({"task_id": task}));
        wait("not asked again", &|w| w.board.approvals.waiting.len() == 1);
        press("complete_task", true);
        wait("not done", &|w| {
            of(w).is_none_or(|one| one.1) && w.board.approvals.waiting.is_empty()
        });
        wait("not kept", &|w| w.board.approvals.decided.len() == 4);
        run_for(600);
        picture("12-decided", hwnd);
        // All answered: the island does not go on asking, nor keep anything else waiting behind it.
        let left = with_app(|app| app.island.alerts.keys()).unwrap();
        assert!(!left.contains(&"approval"), "{left:?}");
        window(&mut |w| w.close_over(false));
    }
}
