// SPDX-License-Identifier: GPL-3.0-or-later

//! The window of automations: those of a task or a board and those around it, turned on and off; what reaches others is
//! asked about first. They are written and changed on the site.

use std::cell::Cell;

use super::{Hit, ListAction, Over, Painter, Side, TasksWindow, lang, nav, planner, tr};
use crate::automations::{Automations, Names, Place, Ready, Request, Rule, Stands, why};
use crate::calendar::Day;
use crate::people_files::key;
use crate::planner::Ask;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Press {
    /// Of the open task.
    Task,
    /// Of everything, from the menu.
    All,
    Close,
    /// What could not be read.
    Again,
    Site,
    Ready(Ready),
    /// By `people_files::key` of its id, as the ones below.
    Turn(u64),
    /// Off, or on again, in this place alone.
    Here(u64),
    Yes(u64),
    No(u64),
}

#[derive(Default)]
pub(super) struct State {
    pub scroll: f64,
    pub limit: Cell<f64>,
    /// A board's menu it was opened from.
    list: Option<u32>,
}

impl TasksWindow {
    pub(super) fn auto_known(&self) -> bool {
        self.board.online && self.board.team.is_some_and(|team| team.automations)
    }

    /// The window over what it is of: everything, a board, or the open task.
    fn auto_around(&self, list: Option<u32>, task: Option<&str>) -> Vec<Place> {
        let mut around: Vec<Place> = task.map(|id| Place::new("task", id)).into_iter().collect();
        if let Some(list) = list
            .and_then(|id| self.board.list(id))
            .filter(|list| !list.hub.is_empty())
        {
            around.push(Place::new("list", &list.hub));
            if !list.space.is_empty() && !list.space.starts_with("board:") {
                around.push(Place::new("space", &list.space));
            }
        }
        around.push(Place::new("all", ""));
        around
    }

    fn open_auto(&mut self, around: Vec<Place>, list: Option<u32>) {
        if self.over.is_some() {
            self.close_over(false);
        }
        self.finish_edit(true);
        self.auto = State {
            list,
            ..State::default()
        };
        self.over = Some(Over::Auto);
        self.focus = Some(Hit::Auto(Press::Close));
        let request = self.board.automations.open(around);
        self.board.asks.push(Ask::Rules(request));
    }

    pub(super) fn auto_of_list(&mut self, list: u32) {
        self.open_auto(self.auto_around(Some(list), None), Some(list));
    }

    /// What the window was opened from gets the focus back.
    pub(super) fn auto_closed(&mut self) -> Hit {
        let task = self.auto_task().is_some();
        self.board.automations.close();
        match self.auto.list.take() {
            Some(list) => Hit::ListMenu(list),
            None if task => Hit::Auto(Press::Task),
            None => Hit::Auto(Press::All),
        }
    }

    /// The task the window is of, by its hub id.
    fn auto_task(&self) -> Option<&str> {
        let first = self.board.automations.around.first()?;
        (first.kind == "task").then_some(first.id.as_str())
    }

    fn auto_id(&self, at: u64) -> Option<String> {
        let rules = &self.board.automations.rules;
        let rule = rules.iter().find(|rule| key(&rule.id) == at)?;
        Some(rule.id.clone())
    }

    pub(super) fn auto_press(&mut self, press: Press, keyboard: bool) {
        let asked = match press {
            Press::Task => {
                if let Side::Task(id) = self.side
                    && let Some(task) = self.board.task(id)
                    && !task.hub.is_empty()
                {
                    let around = self.auto_around(Some(task.list), Some(&task.hub));
                    self.open_auto(around, None);
                }
                None
            }
            Press::All => {
                self.open_auto(self.auto_around(None, None), None);
                None
            }
            Press::Close => {
                self.close_over(keyboard);
                None
            }
            Press::Again => {
                // The button goes as they are read.
                self.focus = Some(Hit::Auto(Press::Close));
                self.board.automations.retry()
            }
            Press::Site => {
                if let Some(link) = self.auto_link() {
                    self.board.asks.push(Ask::Web(link));
                }
                None
            }
            Press::Ready(ready) => {
                let id = super::super::tasks_hub::new_id();
                let words = match ready {
                    Ready::Morning => tr("Tasks for today: {count}"),
                    Ready::Evening => tr("Left for today or late: {count}"),
                    _ => String::new(),
                };
                let name = tr(ready.words());
                self.board.automations.make(ready, &id, &name, &words)
            }
            Press::Turn(at) => {
                let id = self.auto_id(at);
                let asked = id.and_then(|id| self.board.automations.turn(&id));
                if self.board.automations.asking.is_some() {
                    self.focus = Some(Hit::Auto(Press::No(at)));
                    self.auto.scroll = 0.0;
                }
                asked
            }
            Press::Here(at) => {
                let id = self.auto_id(at);
                id.and_then(|id| self.board.automations.turn_here(&id))
            }
            Press::Yes(at) => {
                self.focus = Some(Hit::Auto(Press::Turn(at)));
                self.board.automations.allow()
            }
            Press::No(at) => {
                self.focus = Some(Hit::Auto(Press::Turn(at)));
                self.board.automations.asking = None;
                None
            }
        };
        if let Some(request) = asked {
            self.auto_ask(request);
        }
    }

    fn auto_ask(&mut self, request: Request) {
        self.board.asks.push(Ask::Rules(request));
    }

    /// Where on the site they are written: an account's hub only.
    fn auto_link(&self) -> Option<String> {
        let account = self.board.team.is_some_and(|team| team.account);
        let task = self.auto_task().and_then(|hub| self.board.task_by_hub(hub));
        let task = task.and_then(|id| self.board.task(id));
        let link = task.and_then(|task| self.board.link_of(task));
        account.then(|| {
            link.unwrap_or_else(|| "https://ondaero.com/app/settings#settings-automations".into())
        })
    }

    pub(super) fn auto_wheel(&mut self, step: f64) -> bool {
        let before = self.auto.scroll;
        self.auto.scroll = (before - step).clamp(0.0, self.auto.limit.get());
        before != self.auto.scroll
    }

    pub(super) fn auto_named(&self, press: Press) -> Option<String> {
        Some(tr(match press {
            Press::Task | Press::All => "Automations",
            Press::Close => "Close",
            Press::Again => "Try again",
            Press::Site => "Write or change on the site",
            Press::Ready(ready) => ready.words(),
            Press::Turn(at) => {
                let id = self.auto_id(at)?;
                if self.board.automations.rule(&id)?.on {
                    "Turn off"
                } else {
                    "Turn on"
                }
            }
            Press::Here(at) => {
                let id = self.auto_id(at)?;
                here_words(&self.board.automations, self.board.automations.rule(&id)?)
            }
            Press::Yes(_) => "Allow and turn on",
            Press::No(_) => "Leave it off",
        }))
    }

    /// The automation a button belongs to.
    pub(super) fn auto_whose(&self, press: Press) -> Option<String> {
        let (Press::Turn(at) | Press::Here(at) | Press::Yes(at) | Press::No(at)) = press else {
            return None;
        };
        let id = self.auto_id(at)?;
        Some(self.board.automations.rule(&id)?.name.clone())
    }

    /// In the open task: the way to them, beside its history.
    pub(super) fn draw_auto_line(
        &self,
        p: &Painter,
        task: &planner::Task,
        [x, y, _]: [f64; 3],
    ) -> f64 {
        if !self.auto_known() || task.hub.is_empty() {
            return y;
        }
        let s = p.s;
        let wide = p.ink().capsule_width(true, &tr("Automations"));
        let hit = Hit::Auto(Press::Task);
        p.pill_button(
            [x, y, wide, 32.0 * s],
            "isle-bolt",
            "Automations",
            hit,
            false,
        );
        y + 40.0 * s
    }

    fn names<T>(&self, with: impl FnOnce(&Names) -> T) -> T {
        let board = &self.board;
        with(&Names {
            tr: &tr,
            person: &|id| {
                let one = board.members.iter().find(|one| one.person == id);
                one.map(|one| one.name.clone())
            },
            column: &|id| {
                let mut columns = board.lists.iter().flat_map(|list| &list.columns);
                let column = columns.find(|column| column.hub == id)?;
                Some(super::super::ru::own(&column.name))
            },
            // The 4th of January 2027 was a Monday.
            day: &|day| {
                let monday = Day::parse("2027-01-04").unwrap_or_else(|| Day::from_number(0));
                let day = Day::from_number(monday.number() + i64::from(day) - 1);
                planner::weekday_short(day, lang()).to_owned()
            },
        })
    }

    /// What the window is of, in words.
    fn auto_place(&self, place: &Place) -> String {
        match place.kind.as_str() {
            "task" => {
                let task = self.board.task_by_hub(&place.id);
                let task = task.and_then(|id| self.board.task(id));
                task.map(|task| task.title.lines().next().unwrap_or_default().to_owned())
            }
            "list" => {
                let list = self.board.list_by_hub(&place.id);
                let list = list.and_then(|id| self.board.list(id));
                list.map(|list| super::super::ru::list_name(&list.name))
            }
            "space" => Some(self.board.space_name(&place.id)),
            _ => Some(tr("All my tasks")),
        }
        .unwrap_or_else(|| tr("its place is gone"))
    }

    fn auto_time(&self, at_ms: i64) -> String {
        super::super::tasks_hub::at_of(at_ms).map_or_else(String::new, |at| {
            format!(
                "{}, {}",
                planner::plain_date(at.day, lang()),
                planner::time_words(at.minute, self.twelve.get())
            )
        })
    }

    pub(super) fn draw_auto(&self, p: &Painter) {
        let (s, ui) = (p.s, p.ui);
        let all = &self.board.automations;
        let tall = if all.rules.is_empty() {
            // Every ready one in sight.
            (210. + 40. * all.ready().len() as f64).max(400.)
        } else {
            620.
        };
        let r = self.modal(p, 560. * s, tall * s, false);
        let (x, w) = (r[0] + 20. * s, r[2] - 40. * s);
        let mut y = r[1] + 16. * s;
        let close = [x + w - 32. * s, y, 32. * s, 32. * s];
        p.button_icon(close, "isle-close-symbolic", Hit::Auto(Press::Close));
        p.text_mid(
            "Automations",
            &p.f.title,
            x,
            [x, y, w, 32. * s],
            ui.text,
            w - 40. * s,
        );
        y += 38. * s;
        if let Some(place) = all.around.first() {
            let line = [x, y, w, 22. * s];
            p.text_mid(&self.auto_place(place), &p.f.task, x, line, ui.text, w);
            y += 26. * s;
        }
        let words = if all.failed && !self.board.online {
            "No connection to the hub. They show here once it is back."
        } else if all.failed {
            "The hub could not be reached."
        } else if !all.read {
            "Loading\u{2026}"
        } else {
            "Ondaero does this for you when something happens. They are only yours: others do not see them."
        };
        let unread = all.failed && !all.read && self.board.online;
        let ink = if unread { ui.danger } else { ui.muted };
        y += p.heeded(words, &p.f.body, x, y, w, ink) + 14. * s;
        if unread {
            y += p.again([x, y, w], Hit::Auto(Press::Again));
        }
        // Where they are written, always in sight.
        let mut bottom = r[1] + r[3] - 14. * s;
        if all.read && self.auto_link().is_some() {
            let label = "Write or change on the site";
            let wide = p.ink().capsule_width(true, &tr(label)).min(w);
            let button = [x, bottom - 34. * s, wide, 32. * s];
            p.pill_button(button, "isle-open", label, Hit::Auto(Press::Site), false);
            bottom -= 46. * s;
        }
        let body = [x - 12. * s, y, w + 24. * s, (bottom - y).max(0.0)];
        p.clip(body);
        let top = y - self.auto.scroll;
        let mut y = top;
        let asking = all.asking.as_ref().and_then(|id| all.rule(id));
        if let Some(rule) = asking {
            // The question alone: its buttons are in sight in the smallest window too.
            y += self.draw_rule(p, rule, true, [x, y, w]);
        } else if all.read {
            let (own, wider) = (all.here(Stands::Own), all.here(Stands::Wider));
            let everything = all.around.len() == 1;
            let rest: Vec<&Rule> = all
                .rules
                .iter()
                .filter(|rule| everything && !own.contains(rule))
                .collect();
            if own.is_empty() {
                y += self.draw_ready(p, [x, y, w], wider.is_empty() && rest.is_empty());
            }
            for rule in own {
                y += self.draw_rule(p, rule, false, [x, y, w]);
            }
            let heads = [
                ("These work here too", wider, true),
                ("On boards and tasks", rest, false),
            ];
            for (head, rules, wider) in heads {
                if rules.is_empty() {
                    continue;
                }
                y += p.wrapped(head, &p.f.task, x, y + 4. * s, w, ui.muted) + 14. * s;
                for rule in rules {
                    y += self.draw_rule(p, rule, wider, [x, y, w]);
                }
            }
        }
        p.unclip();
        self.auto.limit.set((y - top - body[3]).max(0.0));
    }

    /// The ready ones, where there are none yet.
    fn draw_ready(&self, p: &Painter, [x, y, w]: [f64; 3], none: bool) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let all = &self.board.automations;
        let top = y;
        let words = if none {
            "There are none here yet. Start with a ready one:"
        } else {
            "None for this place alone. A ready one:"
        };
        let mut y = y + p.wrapped(words, &p.f.body, x, y, w, ui.text) + 8. * s;
        if all.rules.len() >= all.most {
            return y - top + 8. * s;
        }
        for ready in all.ready() {
            let wide = p.ink().capsule_width(true, &tr(ready.words())).min(w);
            let hit = Hit::Auto(Press::Ready(ready));
            let r = [x, y, wide, 32. * s];
            p.pill_button(r, "isle-plus-symbolic", ready.words(), hit, false);
            y += 40. * s;
        }
        y - top + 10. * s
    }

    fn draw_rule(&self, p: &Painter, rule: &Rule, wider: bool, [x, y, w]: [f64; 3]) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let all = &self.board.automations;
        let top = y;
        let at = key(&rule.id);
        let most = w - 60. * s;
        let off = all.off_at(rule);
        let works = rule.on && off.is_none();
        let ink = if works { ui.text } else { ui.muted };
        let turn = Hit::Auto(Press::Turn(at));
        let place = [x + w - 48. * s, y - 4. * s, 48. * s, 32. * s];
        let middle = place[1] + place[3] / 2.0;
        nav::switch(p.c, (x + w, middle), rule.on, p.state(turn), &p.ui, s);
        p.hit(place, turn);
        p.ring_if(turn, place, 16. * s);
        let says = self.names(|names| names.whole(rule));
        // Named by what it does (the site shortens that): said once.
        let short = rule.name.trim_end_matches('\u{2026}');
        let mut y = y;
        if !short.is_empty() && !says.starts_with(short) {
            y += p.wrapped(&rule.name, &p.f.task, x, y, most, ink) + 2. * s;
        }
        y += p.wrapped(&says, &p.f.body, x, y, most, ink) + 2. * s;
        for line in self.rule_lines(rule, wider, off) {
            y += p.wrapped(&line, &p.f.small, x, y, most, ui.muted) + 1. * s;
        }
        if all.asking.as_ref() == Some(&rule.id) {
            y += self.draw_consent(p, rule, [x, y + 6. * s, w]) + 6. * s;
        } else if wider && rule.on && off.is_none_or(|place| place == 0) {
            let label = here_words(all, rule);
            let wide = p.ink().capsule_width(false, &tr(label));
            let r = [x, y + 6. * s, wide, 32. * s];
            p.pill_button(r, "", label, Hit::Auto(Press::Here(at)), false);
            y += 38. * s;
        }
        y + 20. * s - top
    }

    /// Under what it does: where it is set, why it does not work, how it last went.
    fn rule_lines(&self, rule: &Rule, wider: bool, off: Option<usize>) -> Vec<String> {
        let all = &self.board.automations;
        let mut lines = Vec::new();
        let named =
            |words: &str, place: &Place| tr(words).replace("{name}", &self.auto_place(place));
        if rule.gone {
            lines.push(tr("Its place is gone: it does nothing"));
        } else if wider || all.around.first() != Some(&rule.scope) {
            lines.push(named("Set for: {name}", &rule.scope));
        }
        if let Some(reason) = &rule.paused {
            lines.push(tr("Stopped: {why}").replace("{why}", &tr(why(reason))));
        } else if rule.needs_yes() {
            lines.push(tr("Off: your yes is needed"));
        } else if rule.on
            && let Some(place) = off.and_then(|at| all.around.get(at))
        {
            lines.push(named("Turned off in: {name}", place));
        }
        if let Some((state, reason, at)) = &rule.last {
            let words = match state.as_str() {
                "done" => "Last worked {when}",
                "failed" => "Did not work out {when}: {why}",
                "skipped" => "Last had nothing to do, {when}: {why}",
                _ => "Waiting its turn",
            };
            let reason = tr(why(reason.as_deref().unwrap_or("failed")));
            lines.push(
                tr(words)
                    .replace("{when}", &self.auto_time(*at))
                    .replace("{why}", &reason),
            );
        } else if rule.on {
            lines.push(tr("Has not worked yet"));
        }
        lines
    }

    /// What others will see it do, and the person's yes to that.
    fn draw_consent(&self, p: &Painter, rule: &Rule, [x, y, w]: [f64; 3]) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let acts = self.names(|names| {
            let acts = rule.asks.iter().filter_map(|at| rule.todo.get(*at));
            acts.map(|one| format!("\u{2013} {}", names.act(one)))
                .collect::<Vec<_>>()
                .join("\n")
        });
        let words =
            tr("Others will see this. In \u{201C}{name}\u{201D} it will, each time and without asking you:")
                .replace("{name}", &self.auto_place(&rule.scope));
        let end = tr("It acts in your name and with your rights. You can turn it off at any time.");
        let top = y;
        let mut y = y;
        y += p.wrapped(&words, &p.f.body, x, y, w, ui.text) + 4. * s;
        y += p.wrapped(&acts, &p.f.body, x, y, w, ui.text) + 4. * s;
        y += p.wrapped(&end, &p.f.small, x, y, w, ui.muted) + 8. * s;
        let at = key(&rule.id);
        let yes = "Allow and turn on";
        let wide = p.ink().capsule_width(false, &tr(yes));
        p.main_button([x, y, wide, 32. * s], "", yes, Hit::Auto(Press::Yes(at)));
        let no = "Leave it off";
        let r = [
            x + wide + 8. * s,
            y,
            p.ink().capsule_width(false, &tr(no)),
            32. * s,
        ];
        p.pill_button(r, "", no, Hit::Auto(Press::No(at)), false);
        y + 36. * s - top
    }

    pub(super) fn auto_action(&self, list: u32) -> Option<ListAction> {
        let list = self.board.list(list)?;
        (self.auto_known() && !list.hub.is_empty()).then_some(ListAction::Automations)
    }
}

fn here_words(all: &Automations, rule: &Rule) -> &'static str {
    if all.off_at(rule) == Some(0) {
        "Turn on here"
    } else {
        "Turn off here"
    }
}

#[cfg(test)]
impl TasksWindow {
    /// On the test hub: an automation made here works, its words come to this computer, it is seen to have worked, and
    /// what was changed elsewhere is seen at once.
    pub fn automations_work() {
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
            let id = w.board.add("Проверить печь", list, 0, None, false);
            w.open_task(id.unwrap(), None);
        });
        let open = |w: &TasksWindow| match w.side {
            Side::Task(id) => w.board.task(id).cloned(),
            _ => None,
        };
        wait("not on the hub", &|w| {
            open(w).is_some_and(|task| !task.hub.is_empty())
        });
        let hub = with_app(|app| open(app.tasks_window.as_ref().unwrap()).unwrap().hub).unwrap();
        window(&mut |w| w.activate(Hit::Auto(Press::Task), false));
        wait("not read", &|w| w.board.automations.read);
        window(&mut |w| w.activate(Hit::Auto(Press::Ready(Ready::Late)), false));
        wait("not made", &|w| {
            !w.board.automations.busy && w.board.automations.here(Stands::Own).len() == 1
        });
        run_for(300);
        picture("16-auto-made", hwnd);
        let late = with_app(|app| {
            let w = app.tasks_window.as_ref().unwrap();
            w.board.automations.rules[0].id.clone()
        });
        let late = late.unwrap();
        window(&mut |w| w.activate(Hit::Auto(Press::Turn(key(&late))), false));
        wait("not turned off", &|w| {
            w.board.automations.rule(&late).is_some_and(|rule| !rule.on)
        });
        // Made on another device while this window is open.
        let moved = super::super::tasks_hub::new_id();
        let rule = json!({"name": "Срочная печь", "on": true, "scope": {"kind": "task", "id": hub},
            "when": {"kind": "task.priority", "others": false},
            "do": [{"kind": "notify", "to": ["me"], "text": "Печь теперь срочная"}]});
        ask_hub("PUT", &format!("/api/v1/rules/{moved}"), None, &rule);
        wait("not told of", &|w| {
            w.board.automations.rule(&moved).is_some()
        });
        let work = format!("/api/v1/tasks/{hub}/work");
        ask_hub("PATCH", &work, None, &json!({"priority": "P0"}));
        let said = (0..100).any(|_| {
            run_for(100);
            with_app(|app| {
                let quiet = app.quiet();
                let alert = app.island.alerts.shown.as_ref();
                quiet || alert.is_some_and(|one| one.key == "task-rule")
            })
            .unwrap()
        });
        let runs = ask_hub(
            "GET",
            &format!("/api/v1/rules/{moved}/runs"),
            None,
            &json!({}),
        );
        let island = with_app(|app| {
            let island = &app.island;
            (
                format!("{:?}", island.state),
                island.hidden,
                island.alerts.keys(),
            )
        });
        assert!(said, "nothing was said: {island:?}, the hub: {runs}");
        // Opened anew it says when it last worked.
        window(&mut |w| w.close_over(false));
        window(&mut |w| w.activate(Hit::Auto(Press::Task), false));
        wait("has not worked", &|w| {
            let rule = w.board.automations.rule(&moved);
            rule.and_then(|rule| rule.last.as_ref())
                .is_some_and(|last| last.0 == "done")
        });
        run_for(300);
        picture("16-auto-worked", hwnd);
        window(&mut |w| w.close_over(false));
        for id in [late, moved] {
            ask_hub("DELETE", &format!("/api/v1/rules/{id}"), None, &json!({}));
        }
    }
}
