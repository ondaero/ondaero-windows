// SPDX-License-Identifier: GPL-3.0-or-later

//! A person's automations as the hub keeps them (its docs/rules.md): "when this happens, and that is so, do this". Here
//! they are read, turned on and off, and made from a few ready ones; the rest is written on the site.

use serde_json::{Value, json};

use crate::past::Step;

/// A task, a board, a space, or everything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub kind: String,
    pub id: String,
}

impl Place {
    pub fn new(kind: &str, id: &str) -> Self {
        let (kind, id) = (kind.to_owned(), id.to_owned());
        Self { kind, id }
    }

    fn of(wire: &Value) -> Self {
        let text = |key: &str| wire[key].as_str().unwrap_or_default();
        Self::new(text("kind"), text("id"))
    }

    fn wire(&self) -> Value {
        let id = (self.kind != "all").then_some(&self.id);
        json!({"kind": self.kind, "id": id})
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub number: u64,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub id: String,
    pub version: i64,
    pub name: String,
    pub on: bool,
    /// Why the hub turned it off.
    pub paused: Option<String>,
    pub scope: Place,
    pub when: Value,
    pub only: Vec<Value>,
    pub todo: Vec<Value>,
    pub except: Vec<Place>,
    /// The actions that reach others, by number: they wait for a yes.
    pub asks: Vec<usize>,
    pub allowed: bool,
    pub gone: bool,
    /// How it last went: its state, why, and when.
    pub last: Option<(String, Option<String>, i64)>,
}

impl Rule {
    /// At an hour and before an event of a calendar there is no task.
    fn no_task(&self) -> bool {
        matches!(self.when["kind"].as_str(), Some("time" | "calendar.event"))
    }

    fn of(wire: &Value) -> Option<Self> {
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let all = |value: &Value| value.as_array().cloned().unwrap_or_default();
        let last = &wire["last"];
        Some(Self {
            id: text(&wire["id"])?,
            version: wire["version"].as_i64()?,
            name: text(&wire["name"])?,
            on: wire["on"] == true,
            paused: text(&wire["paused"]),
            scope: Place::of(&wire["scope"]),
            when: wire["when"].clone(),
            only: all(&wire["if"]),
            todo: all(&wire["do"]),
            except: all(&wire["except"]).iter().map(Place::of).collect(),
            asks: all(&wire["asks"])
                .iter()
                .filter_map(|at| usize::try_from(at.as_u64()?).ok())
                .collect(),
            allowed: wire["allowed"] == true,
            gone: wire["gone"] == true,
            last: text(&last["state"]).map(|state| {
                let at = last["at"].as_str().map_or(0, crate::usage::rfc3339_ms);
                (state, text(&last["reason"]), at)
            }),
        })
    }

    pub fn needs_yes(&self) -> bool {
        !self.allowed && !self.asks.is_empty()
    }
}

/// How a rule stands to the place the window is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stands {
    Own,
    /// Set for a wider place, and holds here too.
    Wider,
}

/// The ready ones, for a person who has none there yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ready {
    Late,
    Done,
    Morning,
    Evening,
    Event,
}

impl Ready {
    pub fn words(self) -> &'static str {
        match self {
            Self::Late => "Tell me when a task is late",
            Self::Done => "Tell me when somebody finishes a task",
            Self::Morning => "Tell me every workday at 9:00 how many tasks are for today",
            Self::Evening => "Tell me every workday at 18:00 how many tasks are left for today",
            Self::Event => "Tell me 10 minutes before an event in my calendar",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Automations {
    asked: u64,
    /// The place the window is of, then all it is in; empty: closed.
    pub around: Vec<Place>,
    pub busy: bool,
    pub read: bool,
    pub failed: bool,
    pub rules: Vec<Rule>,
    /// How many there may be.
    pub most: usize,
    /// The one whose yes is being asked for.
    pub asking: Option<String>,
}

impl Automations {
    pub fn open(&mut self, around: Vec<Place>) -> Request {
        *self = Self {
            asked: self.asked,
            around,
            ..Self::default()
        };
        self.request(Vec::new())
    }

    pub fn close(&mut self) {
        *self = Self {
            asked: self.asked + 1,
            ..Self::default()
        };
    }

    fn request(&mut self, steps: Vec<Step>) -> Request {
        self.asked += 1;
        self.busy = !steps.is_empty();
        let number = self.asked;
        Request { number, steps }
    }

    /// Changed on some device, or stopped by the hub.
    pub fn stir(&mut self) -> Option<Request> {
        (!self.around.is_empty() && !self.busy).then(|| self.request(Vec::new()))
    }

    /// Asked for again by the person, after they could not be read.
    pub fn retry(&mut self) -> Option<Request> {
        let request = self.failed.then(|| self.stir()).flatten()?;
        self.failed = false;
        Some(request)
    }

    fn put(&mut self, id: &str, body: Value) -> Option<Request> {
        let step = Step {
            method: "PUT",
            path: format!("/api/v1/rules/{id}"),
            body: Some(body),
        };
        (!self.busy).then(|| self.request(vec![step]))
    }

    pub fn rule(&self, id: &str) -> Option<&Rule> {
        self.rules.iter().find(|rule| rule.id == id)
    }

    /// Turned on or off. One that reaches others is asked about first: nothing is sent then.
    pub fn turn(&mut self, id: &str) -> Option<Request> {
        let rule = self.rule(id)?;
        let (on, version) = (!rule.on, rule.version);
        if on && rule.needs_yes() {
            self.asking = Some(id.to_owned());
            return None;
        }
        self.put(id, json!({"on": on, "version": version}))
    }

    /// The person's yes to what the rule in question does for others.
    pub fn allow(&mut self) -> Option<Request> {
        let id = self.asking.clone()?;
        let version = self.rule(&id)?.version;
        let request = self.put(&id, json!({"on": true, "allow": true, "version": version}))?;
        self.asking = None;
        Some(request)
    }

    /// Turned off, or on again, in this place alone.
    pub fn turn_here(&mut self, id: &str) -> Option<Request> {
        let here = self.around.first()?.clone();
        let rule = self.rule(id)?;
        let mut except = rule.except.clone();
        if except.contains(&here) {
            except.retain(|one| *one != here);
        } else {
            except.push(here);
        }
        let except: Vec<Value> = except.iter().map(Place::wire).collect();
        let version = rule.version;
        self.put(id, json!({"except": except, "version": version}))
    }

    /// The ready ones there are for this place.
    pub fn ready(&self) -> Vec<Ready> {
        // Neither an hour nor an event is a task's.
        let task = self.around.first().is_some_and(|one| one.kind == "task");
        let mut all = vec![Ready::Late, Ready::Done];
        if !task {
            all.extend([Ready::Morning, Ready::Evening, Ready::Event]);
        }
        all
    }

    /// A ready one made here. `id` is its own; `name` and `words` are in the person's language; with no
    /// words the hub writes its own.
    pub fn make(&mut self, ready: Ready, id: &str, name: &str, words: &str) -> Option<Request> {
        let here = self.around.first()?.wire();
        if self.rules.len() >= self.most {
            return None;
        }
        let when = match ready {
            Ready::Late => json!({"kind": "task.overdue"}),
            Ready::Done => json!({"kind": "task.done", "others": true}),
            Ready::Morning => json!({"kind": "time", "at": "09:00", "days": [1, 2, 3, 4, 5]}),
            Ready::Evening => json!({"kind": "time", "at": "18:00", "days": [1, 2, 3, 4, 5]}),
            Ready::Event => json!({"kind": "calendar.event", "minutes": 10}),
        };
        let act = json!({"kind": "notify", "to": ["me"], "text": words});
        self.put(
            id,
            json!({"name": name, "on": true, "scope": here, "when": when, "do": [act]}),
        )
    }

    /// What has to do with this place, in the order they were made.
    pub fn here(&self, stands: Stands) -> Vec<&Rule> {
        let task = self.around.first().is_some_and(|one| one.kind == "task");
        let all = self.rules.iter().filter(|rule| {
            match self.around.iter().position(|one| *one == rule.scope) {
                Some(0) => stands == Stands::Own,
                Some(_) => stands == Stands::Wider && !(task && rule.no_task()),
                None => false,
            }
        });
        all.collect()
    }

    /// Where it is turned off, of this place and those around it; 0 is here.
    pub fn off_at(&self, rule: &Rule) -> Option<usize> {
        self.around.iter().position(|one| rule.except.contains(one))
    }

    /// The hub's answer to request `number`: only the last one's counts. Whether it did.
    pub fn heard(&mut self, number: u64, said: Option<&Value>) -> bool {
        if number != self.asked || self.around.is_empty() {
            return false;
        }
        self.busy = false;
        self.failed = said.is_none();
        let Some(said) = said else {
            return true;
        };
        self.read = true;
        let rules = said["rules"].as_array();
        self.rules = rules.into_iter().flatten().filter_map(Rule::of).collect();
        self.most = said["limits"]["rules"]
            .as_u64()
            .and_then(|most| usize::try_from(most).ok())
            .unwrap_or(50);
        // Answered on another device, or deleted there.
        let asked = self.asking.as_ref();
        if asked.is_some_and(|id| self.rule(id).is_none_or(|rule| !rule.needs_yes())) {
            self.asking = None;
        }
        true
    }
}

/// How things are called where the words are read.
pub struct Names<'a> {
    pub tr: &'a dyn Fn(&str) -> String,
    pub person: &'a dyn Fn(&str) -> Option<String>,
    /// A column of a board, by its id.
    pub column: &'a dyn Fn(&str) -> Option<String>,
    /// A day of the week, 1 is Monday.
    pub day: &'a dyn Fn(u32) -> String,
}

fn strings(value: &Value) -> Vec<&str> {
    let all = value.as_array().into_iter().flatten();
    all.filter_map(Value::as_str).collect()
}

impl Names<'_> {
    fn say(&self, words: &str) -> String {
        (self.tr)(words)
    }

    fn status(&self, value: &str) -> String {
        self.say(match value {
            "backlog" => "Backlog",
            "todo" => "To do",
            "in_progress" => "In progress",
            "review" => "In review",
            "testing" => "Testing",
            "blocked" => "Blocked",
            "done" => "Done",
            id => {
                return (self.column)(id).unwrap_or_else(|| self.say("a column that is gone"));
            }
        })
    }

    /// What the hub will put in, by its name and not by its mark: "Notes: [event name]".
    fn worded(&self, text: &str) -> String {
        let marks = [
            ("{title}", "task name"),
            ("{list}", "board"),
            ("{status}", "status"),
            ("{due}", "due date"),
            ("{count}", "tasks for today"),
            ("{event}", "event name"),
            ("{time}", "start time"),
            ("{place}", "place"),
        ];
        marks
            .into_iter()
            .fold(text.to_owned(), |text, (mark, name)| {
                text.replace(mark, &format!("[{}]", self.say(name)))
            })
    }

    fn priority(&self, value: &str) -> String {
        self.say(match value {
            "P0" => "Urgent",
            "P1" => "High",
            "P2" => "Normal",
            "P3" => "Low",
            _ => "No priority",
        })
    }

    fn whose(&self, id: &str) -> String {
        (self.person)(id).unwrap_or_else(|| self.say("somebody who left"))
    }

    /// When it works, and only if.
    pub fn when(&self, rule: &Rule) -> String {
        let when = &rule.when;
        let words = self.say(match when["kind"].as_str().unwrap_or_default() {
            "task.overdue" => "when a task is late",
            "task.due_soon" => "before a task is due",
            "task.done" => "when a task is completed",
            "task.status" => "when a task moves",
            "task.assigned" => "when a task is given to somebody",
            "task.created" => "when a new task appears",
            "task.comment" => "when somebody comments",
            "task.priority" => "when the priority changes",
            "task.hot" => "when the hot mark changes",
            "agent.finished" => "when an AI assistant finishes",
            "calendar.event" => "before an event in the calendar",
            "time" => "at {at}, {days}",
            _ => "when something newer than this program happens",
        });
        let days = when["days"].as_array().cloned().unwrap_or_default();
        let days: Vec<u32> = days
            .iter()
            .filter_map(|day| u32::try_from(day.as_u64()?).ok())
            .collect();
        let days = match days.as_slice() {
            [1, 2, 3, 4, 5] => self.say("on weekdays"),
            days if days.len() == 7 => self.say("every day"),
            days => {
                let days: Vec<_> = days.iter().map(|day| (self.day)(*day)).collect();
                days.join(", ")
            }
        };
        let at = when["at"].as_str().unwrap_or_default();
        let mut words = words.replace("{at}", at).replace("{days}", &days);
        if let Some(minutes) = when["minutes"].as_i64() {
            let (n, unit) = match minutes {
                0 if when["kind"] == "calendar.event" => (0, "when it starts"),
                0 => (0, "when it is due"),
                n if n % 1440 == 0 => (n / 1440, "{n} days before"),
                n if n % 60 == 0 => (n / 60, "{n} h before"),
                n => (n, "{n} min before"),
            };
            // A label elsewhere, and so with a capital in Russian; here it is inside a sentence.
            let before = self.say(unit).replace("{n}", &n.to_string());
            let mut letters = before.chars();
            let first = letters.next().map(|one| one.to_lowercase().to_string());
            let before = first.unwrap_or_default() + letters.as_str();
            words = format!("{words} ({before})");
        }
        let only: Vec<String> = rule.only.iter().map(|one| self.condition(one)).collect();
        if only.is_empty() {
            return words;
        }
        let only = self.say("only if {all}").replace("{all}", &only.join("; "));
        format!("{words}, {only}")
    }

    fn condition(&self, one: &Value) -> String {
        let is = strings(&one["is"]);
        let or = self.say(" or ");
        let listed = |word: &dyn Fn(&str) -> String| {
            let all: Vec<String> = is.iter().map(|one| word(one)).collect();
            all.join(&or)
        };
        let (name, values) = match one["field"].as_str().unwrap_or_default() {
            "hot" => {
                let hot = one["is"][0] == true;
                return self.say(if hot { "it is hot" } else { "it is not hot" });
            }
            "priority" => ("priority", listed(&|one| self.priority(one))),
            "assignee" => (
                "assigned to",
                listed(&|one| match one {
                    "me" => self.say("me"),
                    "none" => self.say("nobody"),
                    id => self.whose(id),
                }),
            ),
            _ => ("status", listed(&|one| self.status(one))),
        };
        format!("{}: {values}", self.say(name))
    }

    /// One of the things it does.
    pub fn act(&self, one: &Value) -> String {
        let value = one["value"].as_str().unwrap_or_default();
        let put = |words: &str, key: &str, with: &str| self.say(words).replace(key, with);
        match one["kind"].as_str().unwrap_or_default() {
            "notify" => {
                let people = strings(&one["to"]).into_iter().map(|who| match who {
                    "me" => self.say("yourself"),
                    "assignees" => self.say("whoever it is on"),
                    "author" => self.say("whoever made it"),
                    id => self.whose(id),
                });
                let people: Vec<_> = people.collect();
                put("notify {people}", "{people}", &people.join(", "))
            }
            "priority" => put(
                "set priority \u{201C}{value}\u{201D}",
                "{value}",
                &self.priority(value),
            ),
            "hot" if one["value"] == true => self.say("mark as hot"),
            "hot" => self.say("take off the hot mark"),
            "status" => put(
                "move to \u{201C}{value}\u{201D}",
                "{value}",
                &self.status(value),
            ),
            "task" => put(
                "make the task \u{201C}{title}\u{201D}",
                "{title}",
                &self.worded(one["title"].as_str().unwrap_or_default()),
            ),
            _ => self.say("do something newer than this program"),
        }
    }

    /// The whole of it in one line.
    pub fn whole(&self, rule: &Rule) -> String {
        let todo: Vec<String> = rule.todo.iter().map(|one| self.act(one)).collect();
        let words = format!("{} \u{2192} {}", self.when(rule), todo.join("; "));
        let mut rest = words.chars();
        let first = rest
            .next()
            .map(|one| one.to_uppercase().collect::<String>());
        first.unwrap_or_default() + rest.as_str()
    }
}

/// Why the hub stopped one, or did nothing.
pub fn why(reason: &str) -> &'static str {
    match reason {
        "conditions" => "the conditions did not fit",
        "moved" => "the task, its date or the event changed meanwhile",
        "gone" => "the task or its place is gone",
        "off" => "it was turned off",
        "chain" => "automations set each other off in a circle",
        "no_access" => "you may not change this any more",
        "no_column" => "there is no such column there",
        "refused" => "the task did not take this change",
        "unavailable" => "the server could not do it then",
        "asks_again" => "others see this place now, so your yes is needed again",
        "too_often" => "it worked too often in one hour",
        "day_full" => "too many automations worked that day",
        _ => "it failed several times in a row",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(id: &str, more: Value) -> Value {
        let mut rule = json!({"id": id, "version": 3, "name": id, "on": true, "paused": null,
            "scope": {"kind": "list", "id": "l"}, "when": {"kind": "task.status", "others": true},
            "if": [{"field": "status", "is": ["c1", "done"]}, {"field": "hot", "is": [true]}],
            "do": [{"kind": "notify", "to": ["me", "p1", "left"], "text": ""}, {"kind": "priority", "value": "P0"}],
            "except": [], "asks": [], "allowed": true, "gone": false, "last": null});
        for (key, value) in more.as_object().unwrap() {
            rule[key] = value.clone();
        }
        rule
    }

    fn opened(rules: Vec<Value>) -> Automations {
        let mut all = Automations::default();
        let around = [("task", "t"), ("list", "l"), ("space", "s"), ("all", "")];
        let around = around.map(|(kind, id)| Place::new(kind, id)).to_vec();
        let request = all.open(around);
        assert!(request.steps.is_empty());
        let said = json!({"rules": rules, "limits": {"rules": 4}});
        assert!(all.heard(request.number, Some(&said)));
        all
    }

    #[test]
    fn a_rule_says_what_it_does() {
        let all = opened(vec![
            wire("a", json!({})),
            wire(
                "b",
                json!({"when": {"kind": "task.due_soon", "minutes": 120}, "if": [],
                       "do": [{"kind": "status", "value": "gone"}, {"kind": "task", "title": "Next", "list_id": ""}]}),
            ),
            wire(
                "c",
                json!({"when": {"kind": "time", "at": "09:00", "days": [1, 3]}, "if": [], "do": [{"kind": "hot", "value": false}]}),
            ),
            wire(
                "d",
                json!({"when": {"kind": "calendar.event", "minutes": 0}, "if": [], "do": [{"kind": "task", "title": "Notes: {event}", "list_id": ""}]}),
            ),
        ]);
        let names = Names {
            tr: &|words| words.to_owned(),
            person: &|id| (id == "p1").then(|| "Anna".to_owned()),
            column: &|id| (id == "c1").then(|| "Oven".to_owned()),
            day: &|day| format!("d{day}"),
        };
        let words: Vec<_> = all.rules.iter().map(|rule| names.whole(rule)).collect();
        assert_eq!(
            words,
            [
                "When a task moves, only if status: Oven or Done; it is hot \u{2192} notify yourself, Anna, somebody who left; set priority \u{201C}Urgent\u{201D}",
                "Before a task is due (2 h before) \u{2192} move to \u{201C}a column that is gone\u{201D}; make the task \u{201C}Next\u{201D}",
                "At 09:00, d1, d3 \u{2192} take off the hot mark",
                "Before an event in the calendar (when it starts) \u{2192} make the task \u{201C}Notes: [event name]\u{201D}",
            ]
        );
    }

    #[test]
    fn what_reaches_others_waits_for_a_yes() {
        let asks = json!({"on": false, "asks": [1], "allowed": false});
        let mut all = opened(vec![wire("a", asks.clone())]);
        assert!(all.turn("a").is_none() && all.asking.as_deref() == Some("a"));
        // Read again while the question stands: it stays.
        let request = all.stir().unwrap();
        let said = json!({"rules": [wire("a", asks)], "limits": {"rules": 4}});
        assert!(all.heard(request.number, Some(&said)));
        let request = all.allow().unwrap();
        assert_eq!(
            request.steps[0].body,
            Some(json!({"on": true, "allow": true, "version": 3}))
        );
        assert!(all.asking.is_none() && all.busy);
        // One thing at a time, and an older answer counts for nothing.
        assert!(all.turn("a").is_none() && all.stir().is_none());
        assert!(!all.heard(request.number - 1, None));
        assert!(all.heard(request.number, None) && all.failed && !all.busy);
        assert_eq!(all.rules.len(), 1);
    }

    #[test]
    fn a_wider_one_is_turned_off_just_here() {
        let hour = json!({"when": {"kind": "time", "at": "09:00", "days": [1]}});
        let mut all = opened(vec![
            wire("own", json!({"scope": {"kind": "task", "id": "t"}})),
            wire("board", json!({"except": [{"kind": "task", "id": "x"}]})),
            wire("hour", hour),
            wire("other", json!({"scope": {"kind": "list", "id": "z"}})),
        ]);
        let names = |all: &Automations, stands| -> Vec<String> {
            all.here(stands)
                .iter()
                .map(|rule| rule.id.clone())
                .collect()
        };
        assert_eq!(names(&all, Stands::Own), ["own"]);
        assert_eq!(names(&all, Stands::Wider), ["board"]);
        assert_eq!(all.off_at(&all.rules[1]), None);
        let body = all
            .turn_here("board")
            .unwrap()
            .steps
            .remove(0)
            .body
            .unwrap();
        assert_eq!(
            body["except"],
            json!([{"kind": "task", "id": "x"}, {"kind": "task", "id": "t"}])
        );
        // As many as there may be.
        all.busy = false;
        assert!(all.make(Ready::Late, "n", "Late", "").is_none());
        all.rules.pop();
        assert_eq!(all.ready(), [Ready::Late, Ready::Done]);
        let request = all.make(Ready::Late, "n", "Late", "").unwrap();
        assert_eq!(request.steps[0].path, "/api/v1/rules/n");
        assert_eq!(
            request.steps[0].body.as_ref().unwrap()["scope"],
            json!({"kind": "task", "id": "t"})
        );
    }

    #[test]
    fn what_could_not_be_read_is_asked_for_again() {
        let mut all = Automations::default();
        let asked = all.open(vec![Place::new("list", "l1")]);
        // Nothing went wrong: nothing to ask again.
        assert!(all.retry().is_none());
        assert!(all.heard(asked.number, None) && all.failed);
        let again = all.retry().unwrap();
        assert!(!all.failed && !all.read && again.number != asked.number);
        // The late answer to the first is not taken.
        assert!(!all.heard(asked.number, None) && !all.failed);
    }
}
