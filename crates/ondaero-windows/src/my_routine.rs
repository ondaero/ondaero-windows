// SPDX-License-Identifier: GPL-3.0-or-later

//! The person's own routine, as their phone shares it with this computer (the hub's docs/protocol.md, "Opt-in personal
//! routines"). The phone alone keeps and changes it; here is its next step, and what was pressed waits until the phone
//! took it in. This computer also says when it was turned on, woken or turned off, if the person allowed that there.

use serde_json::{Value, json};

/// A word of the computer older than this is no news: the phone would not take it either.
const SIGNAL_MS: i64 = 10 * 60_000;
/// Nobody was here for this long: the computer went off by itself (an update at night), which says nothing of them.
pub const AWAY_MS: u32 = 10 * 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Done,
    Later,
    Skip,
}

impl Act {
    fn op(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Later => "later",
            Self::Skip => "skip",
        }
    }
}

/// What the computer itself has to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Start,
    Resume,
    Shutdown,
}

impl Signal {
    fn op(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Resume => "resume",
            Self::Shutdown => "shutdown",
        }
    }
}

/// What the phone last said.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Day {
    /// The next step's name and key; none is ahead when empty.
    pub title: String,
    pub key: String,
    pub at_ms: i64,
    pub phase: String,
    pub done: u64,
    pub total: u64,
    /// The phone takes the computer's own signals.
    auto: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Routine {
    /// The hub passes routines on.
    pub known: bool,
    /// None until the phone shares with this computer.
    pub day: Option<Day>,
    /// The step something was pressed on, until the phone has answered.
    pressed: Option<String>,
    signal: Option<(Signal, i64)>,
}

impl Routine {
    /// From the hub's welcome.
    pub fn welcome(&mut self, message: &Value) {
        self.known = message.get("routine").is_some();
        self.hear(&message["routine"]);
    }

    pub fn hear(&mut self, state: &Value) {
        let text = |key: &str| state[key].as_str().unwrap_or_default().to_owned();
        self.pressed = None;
        self.day = state.is_object().then(|| Day {
            title: text("title"),
            key: text("key"),
            at_ms: state["at"].as_i64().unwrap_or(0),
            phase: text("phase"),
            done: state["done"].as_u64().unwrap_or(0),
            total: state["total"].as_u64().unwrap_or(0),
            auto: state["auto"] == true,
        });
    }

    /// The next step, if there is one.
    pub fn next(&self) -> Option<&Day> {
        self.day.as_ref().filter(|day| !day.key.is_empty())
    }

    /// Something was pressed on it, and the phone has not answered yet.
    pub fn waits(&self) -> bool {
        self.next()
            .is_some_and(|day| self.pressed.as_ref() == Some(&day.key))
    }

    /// Put off only once its time has come, as on the phone.
    pub fn may_wait(&self, now_ms: i64) -> bool {
        self.next().is_some_and(|day| day.at_ms <= now_ms)
    }

    /// What was pressed, as the hub's message.
    pub fn act(&mut self, act: Act, id: &str) -> Option<Value> {
        if self.waits() {
            return None;
        }
        let key = self.next()?.key.clone();
        self.pressed = Some(key.clone());
        Some(json!({"t": "routine", "op": act.op(), "id": id, "key": key}))
    }

    /// What the computer has to say, kept until the hub and the phone's leave for it are there.
    pub fn signal(&mut self, signal: Signal, now_ms: i64) {
        self.signal = Some((signal, now_ms));
    }

    pub fn signal_out(&mut self, now_ms: i64, id: &str) -> Option<Value> {
        let day = self.day.as_ref()?;
        let (signal, at) = self.signal.take()?;
        let news = day.auto && (0..SIGNAL_MS).contains(&(now_ms - at));
        news.then(|| json!({"t": "routine", "op": signal.op(), "id": id}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared(auto: bool) -> Value {
        json!({"title": "Обед", "key": "c.1", "phase": "active", "at": 5_000, "done": 2, "total": 7, "auto": auto})
    }

    #[test]
    fn a_step_is_pressed_once_and_waits_for_the_phone() {
        let mut one = Routine::default();
        one.welcome(&json!({}));
        assert!(!one.known && one.act(Act::Done, "a").is_none());
        one.welcome(&json!({"routine": null}));
        assert!(one.known && one.day.is_none());
        one.hear(&shared(false));
        assert!(!one.may_wait(4_999) && one.may_wait(5_000));
        let sent = one.act(Act::Later, "a");
        assert_eq!(
            sent,
            Some(json!({"t": "routine", "op": "later", "id": "a", "key": "c.1"}))
        );
        assert!(one.waits() && one.act(Act::Done, "b").is_none());
        // The phone's answer, whatever it is, lets it be pressed again.
        one.hear(&shared(false));
        assert!(!one.waits() && one.act(Act::Done, "c").is_some());
        one.hear(&json!({"title": "", "key": "", "phase": "asleep"}));
        assert!(one.day.is_some() && one.next().is_none() && one.act(Act::Skip, "d").is_none());
    }

    #[test]
    fn the_computer_speaks_only_by_leave_and_while_it_is_news() {
        let mut one = Routine::default();
        one.signal(Signal::Start, 1_000);
        assert!(one.signal_out(1_000, "a").is_none());
        // Kept until the phone's word is there.
        one.hear(&shared(true));
        let sent = one.signal_out(2_000, "a");
        assert_eq!(
            sent,
            Some(json!({"t": "routine", "op": "start", "id": "a"}))
        );
        assert!(one.signal_out(2_000, "b").is_none());
        one.signal(Signal::Resume, 1_000);
        assert!(one.signal_out(1_000 + SIGNAL_MS, "c").is_none());
        one.hear(&shared(false));
        one.signal(Signal::Shutdown, 1_000);
        assert!(one.signal_out(1_000, "d").is_none());
    }
}
