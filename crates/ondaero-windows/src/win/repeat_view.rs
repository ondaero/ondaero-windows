// SPDX-License-Identifier: GPL-3.0-or-later

//! How a task comes again, in the Tasks window: the line in the open task, and a small window with the usual choices
//! and the rest of the rule under them. Each press is kept at once.

use std::cell::Cell;

use super::{Hit, Over, Painter, Picker, Side, TasksWindow, lang, now, planner, tr};
use crate::again::{self, EVERY_MOST, LEFT_MOST, Rule, UNITS, Unit};
use crate::calendar::Day;
use crate::planner::{Due, Lang};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Press {
    Open,
    Close,
    Off,
    /// One of `USUAL`.
    Usual(usize),
    Every(i64),
    Unit(Unit),
    /// 1 Monday to 7 Sunday.
    Day(u32),
    FromDone(bool),
    Never,
    /// The last day, chosen in the calendar.
    Until,
    Times,
    Left(i64),
}

#[derive(Default)]
pub(super) struct State {
    pub scroll: f64,
    pub limit: Cell<f64>,
}

const USUAL: [&str; 5] = [
    "Every day",
    "Weekdays",
    "Every week",
    "Every month",
    "Every year",
];

fn usual(i: usize) -> Rule {
    match i {
        0 => Rule::each(Unit::Day),
        1 => Rule::workdays(),
        2 => Rule::each(Unit::Week),
        3 => Rule::each(Unit::Month),
        _ => Rule::each(Unit::Year),
    }
}

fn is_usual(rule: &Rule, i: usize) -> bool {
    let one = usual(i);
    (rule.unit, rule.every, &rule.days) == (one.unit, one.every, &one.days)
}

fn unit_word(unit: Unit, count: i64) -> &'static str {
    let russian = lang() == Lang::Ru;
    let words: [&str; 3] = match (unit, russian) {
        (Unit::Day, true) => ["день", "дня", "дней"],
        (Unit::Week, true) => ["неделю", "недели", "недель"],
        (Unit::Month, true) => ["месяц", "месяца", "месяцев"],
        (Unit::Year, true) => ["год", "года", "лет"],
        (Unit::Day, false) => ["day", "days", "days"],
        (Unit::Week, false) => ["week", "weeks", "weeks"],
        (Unit::Month, false) => ["month", "months", "months"],
        (Unit::Year, false) => ["year", "years", "years"],
    };
    words[again::form(count, russian)]
}

/// 1 Monday to 7 Sunday; January 4, 2027 is a Monday.
fn day_name(day: u32) -> &'static str {
    let monday = Day::first(2027, 1).add(3);
    planner::weekday_short(monday.add(i64::from(day) - 1), lang())
}

/// "Every 2 weeks: Mon, Fri \u{b7} until Fri, Mar 5".
pub(super) fn rule_words(rule: &Rule, today: Day) -> String {
    let mut words = if rule.is_workdays() {
        tr("Weekdays")
    } else if rule.every == 1 {
        tr(match rule.unit {
            Unit::Day => "Every day",
            Unit::Week => "Every week",
            Unit::Month => "Every month",
            Unit::Year => "Every year",
        })
    } else {
        tr("Every {count} {unit}")
            .replace("{count}", &rule.every.to_string())
            .replace("{unit}", unit_word(rule.unit, rule.every))
    };
    if rule.unit == Unit::Week && !rule.days.is_empty() && !rule.is_workdays() {
        let days: Vec<&str> = rule.days.iter().map(|day| day_name(*day)).collect();
        words = format!("{words}: {}", days.join(", "));
    }
    let end = match (rule.until, rule.left) {
        (Some(until), _) => until_words(until, today),
        (_, Some(left)) => tr("{count} left").replace("{count}", &left.to_string()),
        _ => return words,
    };
    format!("{words} \u{b7} {end}")
}

fn until_words(until: Day, today: Day) -> String {
    let day = if until.year == today.year {
        planner::plain_date(until, lang())
    } else {
        format!("{} {}", planner::plain_date(until, lang()), until.year)
    };
    tr("until {day}").replace("{day}", &day)
}

/// A day inside a sentence: "завтра", not "Завтра"; English days keep their capital.
pub(super) fn said_day(day: Day, today: Day) -> String {
    let words = planner::day_words(day, today, lang());
    if lang() == Lang::Ru {
        words.to_lowercase()
    } else {
        words
    }
}

enum Item {
    Words(String),
    Pill(String, Press, bool),
    Sign(&'static str, Press),
}

enum Row {
    Label(&'static str),
    Flow(Vec<Item>),
    Said(String),
}

impl TasksWindow {
    fn repeating(&self) -> Option<&planner::Task> {
        match self.side {
            Side::Task(id) => self.board.task(id),
            _ => None,
        }
    }

    pub(super) fn repeat_press(&mut self, press: Press, keyboard: bool) {
        let today = now().day;
        match press {
            Press::Open => {
                if self.repeating().is_some() {
                    self.finish_edit(true);
                    self.repeats = State::default();
                    self.over = Some(Over::Repeat);
                    self.focus = Some(Hit::Repeat(Press::Close));
                }
                return;
            }
            Press::Close => return self.close_over(keyboard),
            Press::Until => {
                let Some((rule, due)) = self
                    .repeating()
                    .and_then(|task| Some((task.repeat.clone()?, task.due?)))
                else {
                    return;
                };
                let day = rule.until.unwrap_or_else(|| due.day.add(90));
                self.picker = Some(Picker {
                    until: true,
                    ..Picker::new(false, day, None)
                });
                self.over = Some(Over::Picker);
                self.focus = Some(Hit::PickSave);
                return;
            }
            _ => {}
        }
        let Side::Task(id) = self.side else {
            return;
        };
        let Some(task) = self.board.task_mut(id) else {
            return;
        };
        let due = task.due.map_or(today, |due| due.day);
        let mut rule = task.repeat.clone();
        match press {
            Press::Off => rule = None,
            Press::Usual(i) => {
                if !rule.as_ref().is_some_and(|rule| is_usual(rule, i)) {
                    rule = Some(usual(i));
                }
            }
            _ => {
                let Some(rule) = &mut rule else {
                    return;
                };
                match press {
                    Press::Every(step) => rule.every = (rule.every + step).clamp(1, EVERY_MOST),
                    Press::Unit(unit) if unit != rule.unit => {
                        rule.unit = unit;
                        rule.days.clear();
                        rule.day = None;
                    }
                    Press::Day(day) => {
                        let mut days = rule.days.clone();
                        if days.is_empty() {
                            days.push(again::weekday(due));
                        }
                        if let Some(at) = days.iter().position(|one| *one == day) {
                            days.remove(at);
                        } else {
                            days.push(day);
                        }
                        days.sort_unstable();
                        // One of them stays: a week without a day is none.
                        if !days.is_empty() {
                            rule.days = days;
                        }
                    }
                    Press::FromDone(done) if done != rule.from_done => {
                        rule.from_done = done;
                        rule.day = None;
                    }
                    Press::Never => (rule.until, rule.left) = (None, None),
                    Press::Times if rule.left.is_none() => {
                        (rule.until, rule.left) = (None, Some(5));
                    }
                    Press::Left(step) => {
                        rule.left = rule.left.map(|left| (left + step).clamp(1, LEFT_MOST));
                    }
                    _ => {}
                }
            }
        }
        // It counts from the due date: without one it gets today, or the first of its days.
        if let Some(rule) = &rule
            && task.due.is_none()
        {
            let day = (0..7)
                .map(|ahead| today.add(ahead))
                .find(|day| rule.days.is_empty() || rule.days.contains(&again::weekday(*day)))
                .unwrap_or(today);
            task.set_due(Some(Due { day, minute: None }));
        }
        task.set_repeat(rule);
        if press == Press::Off && self.over.is_none() {
            self.focus = Some(Hit::Repeat(Press::Open));
        }
    }

    /// The last day, as the calendar gave it.
    pub(super) fn repeat_until(&mut self, day: Day) {
        if let Side::Task(id) = self.side
            && let Some(task) = self.board.task_mut(id)
            && let Some(mut rule) = task.repeat.clone()
        {
            (rule.until, rule.left) = (Some(day), None);
            task.set_repeat(Some(rule));
        }
    }

    pub(super) fn repeat_wheel(&mut self, step: f64) -> bool {
        let before = self.repeats.scroll;
        self.repeats.scroll = (before - step).clamp(0.0, self.repeats.limit.get());
        before != self.repeats.scroll
    }

    /// What a button without words does.
    pub(super) fn repeat_named(&self, press: Press) -> Option<String> {
        Some(tr(match press {
            Press::Close => "Close",
            Press::Off => "Does not repeat",
            Press::Every(step) if step < 0 => "More often",
            Press::Every(_) => "Less often",
            Press::Left(step) if step < 0 => "One time less",
            Press::Left(_) => "One time more",
            _ => return None,
        }))
    }

    fn repeat_rows(&self, task: &planner::Task, today: Day) -> Vec<Row> {
        let pill = |words: &str, press, on| Item::Pill(tr(words), press, on);
        let rule = task.repeat.as_ref();
        let mut first = vec![pill("Does not repeat", Press::Off, rule.is_none())];
        for (i, words) in USUAL.iter().enumerate() {
            let on = rule.is_some_and(|rule| is_usual(rule, i));
            first.push(pill(words, Press::Usual(i), on));
        }
        let mut rows = vec![Row::Flow(first)];
        let Some(rule) = rule else {
            let words =
                "Complete the task, and the next one appears by itself with a new due date.";
            rows.push(Row::Said(tr(words)));
            return rows;
        };
        let due = task.due.map_or(today, |due| due.day);
        let mut every = vec![
            Item::Words(tr("Every")),
            Item::Sign("isle-minus-symbolic", Press::Every(-1)),
            Item::Words(rule.every.to_string()),
            Item::Sign("isle-plus-symbolic", Press::Every(1)),
        ];
        every.extend(UNITS.map(|unit| {
            let words = unit_word(unit, rule.every).to_owned();
            Item::Pill(words, Press::Unit(unit), unit == rule.unit)
        }));
        rows.push(Row::Flow(every));
        if rule.unit == Unit::Week {
            let own = again::weekday(due);
            let on = |day| rule.days.contains(&day) || (rule.days.is_empty() && day == own);
            let days =
                (1..=7).map(|day| Item::Pill(day_name(day).into(), Press::Day(day), on(day)));
            rows.push(Row::Flow(days.collect()));
        }
        rows.push(Row::Label("Count from"));
        rows.push(Row::Flow(vec![
            pill("The due date", Press::FromDone(false), !rule.from_done),
            pill("The day it was done", Press::FromDone(true), rule.from_done),
        ]));
        rows.push(Row::Label("When to stop"));
        let until = rule.until.map_or_else(
            || tr("Choose the last day"),
            |until| until_words(until, today),
        );
        let mut ends = vec![
            pill(
                "Never",
                Press::Never,
                rule.until.is_none() && rule.left.is_none(),
            ),
            Item::Pill(until, Press::Until, rule.until.is_some()),
            pill("After a number of times", Press::Times, rule.left.is_some()),
        ];
        if let Some(left) = rule.left {
            ends.push(Item::Sign("isle-minus-symbolic", Press::Left(-1)));
            ends.push(Item::Words(left.to_string()));
            ends.push(Item::Sign("isle-plus-symbolic", Press::Left(1)));
        }
        rows.push(Row::Flow(ends));
        rows.push(Row::Said(match rule.next(due, today) {
            Some(day) => tr("When you complete this task, the next one appears. Due: {day}.")
                .replace("{day}", &said_day(day, today)),
            None => tr("This is the last one: no other follows."),
        }));
        rows
    }

    /// One row, drawn or only measured: how tall it is.
    fn repeat_row(&self, p: &Painter, row: &Row, [x, y, w]: [f64; 3], draw: bool) -> f64 {
        let (s, ui) = (p.s, p.ui);
        match row {
            Row::Label(words) => {
                if draw {
                    p.text(words, &p.f.small, x, y + 4.0 * s, ui.muted, w);
                }
                24.0 * s
            }
            Row::Said(words) => {
                if draw {
                    p.wrapped(words, &p.f.body, x, y + 4.0 * s, w, ui.muted);
                }
                p.wrapped_height(words, &p.f.body, w) + 12.0 * s
            }
            Row::Flow(items) => {
                let (tall, gap) = (32.0 * s, 6.0 * s);
                let (mut at, mut top) = (x, y);
                for item in items {
                    let wide = match item {
                        Item::Words(words) => (p.measure(words, &p.f.body) + 2.0 * s).max(22.0 * s),
                        Item::Pill(words, ..) => p.ink().capsule_width(false, words),
                        Item::Sign(..) => 30.0 * s,
                    };
                    if at > x && at + wide > x + w {
                        (at, top) = (x, top + tall + gap);
                    }
                    let r = [at, top, wide, tall];
                    at += wide + gap;
                    if !draw {
                        continue;
                    }
                    match item {
                        Item::Words(words) => p.text_center(words, &p.f.body, r, ui.text),
                        Item::Pill(words, press, on) => {
                            p.pill_button(r, "", words, Hit::Repeat(*press), *on);
                        }
                        Item::Sign(icon, press) => p.button_icon(r, icon, Hit::Repeat(*press)),
                    }
                }
                top - y + tall + 10.0 * s
            }
        }
    }

    pub(super) fn draw_repeat(&self, p: &Painter) {
        let s = p.s;
        let Some(task) = self.repeating() else {
            return;
        };
        let rows = self.repeat_rows(task, p.now.day);
        let width = (500.0 * s).min(f64::from(self.size.0) - 24.0 * s);
        let inner = width - 40.0 * s;
        let whole: f64 = rows
            .iter()
            .map(|row| self.repeat_row(p, row, [0.0, 0.0, inner], false))
            .sum();
        let r = self.modal(p, width, whole + 76.0 * s, false);
        let (x, w) = (r[0] + 20.0 * s, r[2] - 40.0 * s);
        let y = r[1] + 16.0 * s;
        let close = [x + w - 32.0 * s, y, 32.0 * s, 32.0 * s];
        p.button_icon(close, "isle-close-symbolic", Hit::Repeat(Press::Close));
        let line = [x, y, w, 32.0 * s];
        p.text_mid("Repeat", &p.f.title, x, line, p.ui.text, w - 40.0 * s);
        let top = y + 44.0 * s;
        let body = [x - 12.0 * s, top, w + 24.0 * s, r[1] + r[3] - 8.0 * s - top];
        p.clip(body);
        let mut y = top - self.repeats.scroll;
        for row in &rows {
            y += self.repeat_row(p, row, [x, y, w], true);
        }
        p.unclip();
        self.repeats.limit.set((whole - body[3]).max(0.0));
    }
}

#[cfg(test)]
impl TasksWindow {
    /// On a hub of its own (`onboarding.rs`): a task set to come again has its next one from the hub as it is done,
    /// and the hub takes it back when the task is opened again.
    pub fn a_task_comes_again() {
        use super::super::shelf::tests::{picture, run_for};
        use super::super::{App, with_app};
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
        let title = "Полить цветы";
        let all = |w: &TasksWindow| -> Vec<planner::Task> {
            let tasks = w.board.tasks.iter();
            tasks.filter(|t| t.title == title).cloned().collect()
        };
        window(&mut |w| {
            if w.over.is_some() {
                w.close_over(false);
            }
            assert!(w.board.team.unwrap().task_repeats);
            let list = w.board.first_list().unwrap();
            let id = w.board.add(title, list, 0, None, false);
            w.open_task(id.unwrap(), None);
        });
        wait("not on the hub", &|w| {
            all(w).first().is_some_and(|t| !t.hub.is_empty())
        });
        window(&mut |w| {
            w.activate(Hit::Repeat(Press::Open), false);
            w.activate(Hit::Repeat(Press::Usual(0)), false);
            w.activate(Hit::Repeat(Press::Every(2)), false);
        });
        run_for(1500);
        picture("14-repeat", hwnd);
        window(&mut |w| w.close_over(false));
        window(&mut |w| w.activate(Hit::Done, false));
        let today = now().day;
        wait("no next one", &|w| {
            all(w)
                .iter()
                .any(|t| !t.done && t.due.is_some_and(|due| due.day == today.add(3)))
        });
        window(&mut |w| {
            let has = all(w);
            assert_eq!(has.len(), 2);
            let next = has.iter().find(|t| !t.done).unwrap();
            assert_eq!(next.repeat.as_ref().map(|rule| rule.every), Some(3));
        });
        run_for(600);
        picture("14-next", hwnd);
        window(&mut |w| w.activate(Hit::Done, false));
        wait("not taken back", &|w| all(w).len() == 1);
        window(&mut |w| w.close_side(false));
    }
}
