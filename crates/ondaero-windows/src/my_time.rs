// SPDX-License-Identifier: GPL-3.0-or-later

//! The person's own time on their tasks, as the hub keeps it (its docs/work-time.md): started and stopped by hand, one
//! task at a time, the same on all their devices. Nobody else sees it, and nothing is watched to count it.

use std::collections::HashMap;

use serde_json::{Value, json};

/// Longer than this without a pause, it was probably forgotten: asked when it is stopped.
const FORGOTTEN_MS: i64 = 4 * 3_600_000;
const MINUTE: i64 = 60_000;

/// What a press asks of it, in Tasks and on the island.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    /// Pause, or go on.
    Toggle,
    Stop,
    /// The task worked on, opened.
    Show,
}

/// A request to the hub: its method, its path and what goes with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub number: u64,
    pub method: &'static str,
    pub path: String,
    pub body: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Current {
    /// The task's id on the hub.
    pub task: String,
    /// None for one this person no longer sees.
    pub title: Option<String>,
    pub running: bool,
    since_ms: i64,
    task_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub id: String,
    pub task: String,
    pub title: Option<String>,
    pub from_ms: i64,
    /// None while it goes on.
    pub to_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MyTime {
    asked: u64,
    /// The hub keeps such times and has said them: an older one does not.
    pub known: bool,
    /// A press waits for its answer.
    pub busy: bool,
    /// The hub's clock and this computer's as it was read: what runs is counted on from there.
    hub_ms: i64,
    read_at: i64,
    pub current: Option<Current>,
    today_ms: i64,
    week_ms: i64,
    tasks: HashMap<String, i64>,
    pub pieces: Vec<Piece>,
}

impl MyTime {
    fn request(&mut self, method: &'static str, path: String, body: Option<Value>) -> Request {
        self.asked += 1;
        self.busy = method != "GET";
        Request {
            number: self.asked,
            method,
            path,
            body,
        }
    }

    /// Read again; none while a press waits for its answer, which says the same.
    pub fn read(&mut self) -> Option<Request> {
        (!self.busy).then(|| self.request("GET", "/api/v1/me/work".into(), None))
    }

    /// `action`: start (with a task), pause, resume or stop. `minutes`: how long the piece really was.
    pub fn act(&mut self, action: &str, task: Option<&str>, minutes: Option<i64>) -> Request {
        let mut body = json!({"action": action});
        if let Some(task) = task {
            body["task_id"] = json!(task);
        }
        if let Some(minutes) = minutes {
            body["minutes"] = json!(minutes);
        }
        self.request("POST", "/api/v1/me/work".into(), Some(body))
    }

    pub fn remove(&mut self, id: &str) -> Request {
        self.request("DELETE", format!("/api/v1/me/work/{id}"), None)
    }

    /// The hub's answer to request `number`, by this computer's clock: only the last one's counts. Whether it did.
    pub fn heard(&mut self, number: u64, answer: Result<&Value, u16>, now: i64) -> bool {
        if number != self.asked {
            return false;
        }
        let asked = self.asked;
        self.busy = false;
        match answer {
            Ok(said) if said["now_ms"].is_i64() => *self = Self::of(said, now),
            Ok(_) => return false,
            // Quiet while the hub is away: what was read stays.
            Err(404) if !self.known => *self = Self::default(),
            Err(_) => return false,
        }
        self.asked = asked;
        true
    }

    fn of(said: &Value, now: i64) -> Self {
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let number = |value: &Value| value.as_i64().unwrap_or(0);
        let all = |key: &str| said[key].as_array().map_or(&[][..], Vec::as_slice);
        let current = &said["current"];
        Self {
            asked: 0,
            known: true,
            busy: false,
            hub_ms: number(&said["now_ms"]),
            read_at: now,
            current: text(&current["task_id"]).map(|task| Current {
                task,
                title: text(&current["title"]),
                running: current["state"] == "running",
                since_ms: number(&current["since_ms"]),
                task_ms: number(&current["task_ms"]),
            }),
            today_ms: number(&said["today_ms"]),
            week_ms: all("days").iter().map(|day| number(&day["ms"])).sum(),
            tasks: all("tasks")
                .iter()
                .filter_map(|one| Some((text(&one["task_id"])?, number(&one["ms"]))))
                .collect(),
            pieces: all("pieces")
                .iter()
                .filter_map(|one| {
                    Some(Piece {
                        id: text(&one["id"])?,
                        task: text(&one["task_id"])?,
                        title: text(&one["title"]),
                        from_ms: number(&one["from_ms"]),
                        to_ms: one["to_ms"].as_i64(),
                    })
                })
                .collect(),
        }
    }

    pub fn running(&self) -> bool {
        self.current.as_ref().is_some_and(|current| current.running)
    }

    /// What was added since it was read.
    fn on(&self, now: i64) -> i64 {
        if self.running() {
            (now - self.read_at).max(0)
        } else {
            0
        }
    }

    /// The time on the task worked on.
    pub fn current_ms(&self, now: i64) -> i64 {
        self.current.as_ref().map_or(0, |one| one.task_ms) + self.on(now)
    }

    pub fn today(&self, now: i64) -> i64 {
        self.today_ms + self.on(now)
    }

    pub fn week(&self, now: i64) -> i64 {
        self.week_ms + self.on(now)
    }

    /// The last seven days' time on `task`.
    pub fn of_task(&self, task: &str) -> i64 {
        self.tasks.get(task).copied().unwrap_or(0)
    }

    /// Whether `task` is the one worked on.
    pub fn on_task(&self, task: &str) -> Option<&Current> {
        self.current
            .as_ref()
            .filter(|current| !task.is_empty() && current.task == task)
    }

    /// The task worked on is done: its time goes no further here, before the hub says so.
    pub fn ended(&mut self, now: i64) {
        let on = self.on(now);
        self.today_ms += on;
        self.week_ms += on;
        if let Some(current) = self.current.take()
            && let Some(ms) = self.tasks.get_mut(&current.task)
        {
            *ms += on;
        }
    }

    /// How many minutes the running piece is, where that is so long that it was probably forgotten.
    pub fn forgotten(&self, now: i64) -> Option<i64> {
        let current = self.current.as_ref().filter(|current| current.running)?;
        let piece = self.hub_ms - current.since_ms + self.on(now);
        (piece > FORGOTTEN_MS).then_some(piece / MINUTE)
    }

    /// Until the next minute of the running time.
    pub fn next_minute(&self, now: i64) -> Option<i64> {
        self.running()
            .then(|| MINUTE - self.current_ms(now).rem_euclid(MINUTE))
    }
}

/// Hours and minutes of `ms`, no seconds.
pub fn parts(ms: i64) -> (i64, i64) {
    let minutes = ms.max(0) / MINUTE;
    (minutes / 60, minutes % 60)
}

/// "90" or "1:30" in minutes; none when it is neither, or longer than `most`.
pub fn minutes_of(text: &str, most: i64) -> Option<i64> {
    let number = |digits: &str, longest: usize| {
        let fits = (1..=longest).contains(&digits.len());
        (fits && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| digits.parse::<i64>().ok())
            .flatten()
    };
    let text = text.trim();
    let minutes = match text.split_once(':') {
        Some((hours, minutes)) => {
            number(hours, 3)? * 60 + number(minutes, 2).filter(|minutes| *minutes < 60)?
        }
        None => number(text, 5)?,
    };
    (minutes <= most).then_some(minutes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(state: &str, since: i64, now: i64) -> Value {
        json!({"now_ms": now, "today_ms": 600_000, "days": [{"ms": 600_000}, {"ms": 60_000}],
               "current": {"task_id": "a", "title": "Bread", "state": state, "since_ms": since, "task_ms": 120_000},
               "tasks": [{"task_id": "a", "title": "Bread", "ms": 120_000}],
               "pieces": [{"id": "p", "task_id": "a", "title": null, "from_ms": since, "to_ms": null}]})
    }

    #[test]
    fn what_runs_is_counted_on_by_this_computers_clock() {
        let mut time = MyTime::default();
        let number = time.read().unwrap().number;
        // The two clocks are an hour apart: only what went by here is added.
        assert!(time.heard(number, Ok(&said("running", 0, 120_000)), 3_600_000));
        assert_eq!(time.current_ms(3_600_000), 120_000);
        assert_eq!(time.current_ms(3_630_000), 150_000);
        assert_eq!(time.today(3_660_000), 660_000);
        assert_eq!(time.week(3_660_000), 720_000);
        assert_eq!(time.next_minute(3_630_000), Some(30_000));
        // This computer's clock set back.
        assert_eq!(time.current_ms(0), 120_000);
        time.ended(3_660_000);
        assert_eq!(
            (time.current_ms(9_999_999), time.today(9_999_999)),
            (0, 660_000)
        );
        assert_eq!(time.of_task("a"), 180_000);

        let number = time.read().unwrap().number;
        time.heard(number, Ok(&said("paused", 0, 120_000)), 0);
        assert_eq!(time.current_ms(600_000), 120_000, "a pause is not counted");
        assert_eq!(time.next_minute(0), None);
    }

    #[test]
    fn only_the_last_answer_counts_and_a_failure_keeps_what_was_read() {
        let mut time = MyTime::default();
        let old = time.read().unwrap();
        let start = time.act("start", Some("a"), None);
        assert_eq!(start.body, Some(json!({"action": "start", "task_id": "a"})));
        assert!(time.busy && time.read().is_none());
        assert!(!time.heard(old.number, Ok(&said("paused", 0, 0)), 0));
        assert!(time.busy && time.current.is_none());
        assert!(time.heard(start.number, Ok(&said("running", 0, 0)), 0));
        let stop = time.act("stop", None, Some(90));
        assert_eq!(stop.body, Some(json!({"action": "stop", "minutes": 90})));
        assert!(!time.heard(stop.number, Err(0), 0));
        assert!(!time.busy && time.running());
        // A hub that keeps no such times.
        let mut older = MyTime::default();
        let number = older.read().unwrap().number;
        older.heard(number, Err(404), 0);
        assert!(!older.known);
    }

    #[test]
    fn a_forgotten_timer_is_asked_about() {
        let mut time = MyTime::default();
        let number = time.read().unwrap().number;
        time.heard(number, Ok(&said("running", 0, FORGOTTEN_MS - MINUTE)), 0);
        assert_eq!(time.forgotten(0), None);
        assert_eq!(time.forgotten(2 * MINUTE), Some(4 * 60 + 1));
        for (text, minutes) in [
            ("90", Some(90)),
            (" 1:30 ", Some(90)),
            ("0:05", Some(5)),
            ("1:60", None),
            ("-5", None),
            ("+5", None),
            ("", None),
            (":30", None),
            ("4:02", None),
            ("999999999999", None),
        ] {
            assert_eq!(minutes_of(text, 241), minutes, "{text}");
        }
        assert_eq!(parts(65 * MINUTE + 59_999), (1, 5));
    }
}
