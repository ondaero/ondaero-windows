// SPDX-License-Identifier: GPL-3.0-or-later

//! What a task said before each change, and the tasks deleted lately, as the hub keeps them (its docs/task-past.md):
//! read when their window opens, put back by ordinary requests, so every device hears of it.

use serde_json::{Map, Value, json};

/// What the window is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Of {
    Bin,
    /// A task, by its hub id.
    Task(String),
}

/// One request: its method, its path and what goes with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub method: &'static str,
    pub path: String,
    pub body: Option<Value>,
}

/// What is to be done one after another (none: only looked at), and then read again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub number: u64,
    pub of: Of,
    pub steps: Vec<Step>,
}

/// The fields that changed, as they were.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub id: String,
    pub at_ms: i64,
    /// None once the account is gone.
    pub by: Option<String>,
    /// The program it was done through.
    pub agent: Option<String>,
    pub was: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gone {
    pub id: String,
    pub title: String,
    pub list: String,
    pub at_ms: i64,
    pub by: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Past {
    asked: u64,
    /// Something is being put back.
    pub busy: bool,
    pub of: Option<Of>,
    /// The hub has answered.
    pub read: bool,
    pub failed: bool,
    /// How long it is kept.
    pub days: i64,
    pub changes: Vec<Change>,
    pub bin: Vec<Gone>,
    /// The task as the hub has it now.
    now: Value,
}

impl Past {
    pub fn open(&mut self, of: Of) -> Request {
        *self = Self {
            asked: self.asked,
            of: Some(of.clone()),
            ..Self::default()
        };
        self.request(of, Vec::new())
    }

    pub fn close(&mut self) {
        *self = Self {
            asked: self.asked + 1,
            ..Self::default()
        };
    }

    fn request(&mut self, of: Of, steps: Vec<Step>) -> Request {
        self.asked += 1;
        self.busy = !steps.is_empty();
        Request {
            number: self.asked,
            of,
            steps,
        }
    }

    /// Something happened to the task `hub`: what is on show is read again, if that is about it.
    pub fn stir(&mut self, hub: &str) -> Option<Request> {
        let of = self.of.clone().filter(|_| !self.busy)?;
        (of == Of::Bin || of == Of::Task(hub.into())).then(|| self.request(of, Vec::new()))
    }

    /// The hub is there again: what is on show is read again, whatever it is about.
    pub fn again(&mut self) -> Option<Request> {
        let of = self.of.clone().filter(|_| !self.busy)?;
        Some(self.request(of, Vec::new()))
    }

    /// Asked for again by the person, after it could not be read.
    pub fn retry(&mut self) -> Option<Request> {
        let request = self.failed.then(|| self.again()).flatten()?;
        self.failed = false;
        Some(request)
    }

    /// A deleted task put back where it was.
    pub fn restore(&mut self, id: &str) -> Option<Request> {
        let there = !self.busy && self.bin.iter().any(|gone| gone.id == id);
        let step = Step {
            method: "POST",
            path: format!("/api/v1/bin/{id}/restore"),
            body: None,
        };
        there.then(|| self.request(Of::Bin, vec![step]))
    }

    /// The task said before the change `id` what it is to say again. `here`: whether a person may be given it.
    pub fn go_back(&mut self, id: &str, here: impl Fn(&str) -> bool) -> Option<Request> {
        let change = self.changes.iter().find(|change| change.id == id)?;
        let steps = self.steps(change, here);
        let of = self
            .of
            .clone()
            .filter(|_| !self.busy && !steps.is_empty())?;
        Some(self.request(of, steps))
    }

    /// Whether the task says now what it said before `change`.
    pub fn same(&self, change: &Change, here: impl Fn(&str) -> bool) -> bool {
        self.steps(change, here).is_empty()
    }

    fn steps(&self, change: &Change, here: impl Fn(&str) -> bool) -> Vec<Step> {
        let Of::Task(task) = self.of.as_ref().unwrap_or(&Of::Bin) else {
            return Vec::new();
        };
        let now = |name: &str| match name {
            "due_date" => self.now["due"]["date"].clone(),
            "due_time" => self.now["due"]["time"].clone(),
            "done" => json!(self.now["status"] == "done"),
            _ => self.now[name].clone(),
        };
        let mut patch = Map::new();
        let mut done = None;
        for (name, was) in &change.was {
            let mut was = was.clone();
            if name == "assignee_ids"
                && let Some(all) = was.as_array_mut()
            {
                all.retain(|one| one.as_str().is_some_and(&here));
            }
            let blank = |value: &Value| value.is_null() || value == "";
            if was == now(name) || (blank(&was) && blank(&now(name))) {
                continue;
            }
            match name.as_str() {
                "done" => done = was.as_bool(),
                "title" | "note" | "due_date" | "due_time" | "tags" | "subtasks"
                | "assignee_ids" => {
                    patch.insert(name.clone(), was);
                }
                _ => {}
            }
        }
        // A day and its time go together.
        if patch.contains_key("due_date") || patch.contains_key("due_time") {
            for name in ["due_date", "due_time"] {
                patch.insert(
                    name.into(),
                    change.was.get(name).cloned().unwrap_or(Value::Null),
                );
            }
        }
        let path = format!("/api/v1/tasks/{task}");
        let mut steps = Vec::new();
        if !patch.is_empty() {
            patch.insert("version".into(), self.now["version"].clone());
            steps.push(Step {
                method: "PATCH",
                path: path.clone(),
                body: Some(Value::Object(patch)),
            });
        }
        if let Some(done) = done {
            steps.push(Step {
                method: "POST",
                path: format!("{path}/{}", if done { "complete" } else { "reopen" }),
                body: None,
            });
        }
        steps
    }

    /// The hub's answer to request `number`: only the last one's counts. Whether it did.
    pub fn heard(&mut self, number: u64, said: Option<&Value>) -> bool {
        if number != self.asked || self.of.is_none() {
            return false;
        }
        self.busy = false;
        self.failed = said.is_none();
        let Some(said) = said else {
            return true;
        };
        self.read = true;
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let at = |value: &Value| value.as_str().map_or(0, crate::usage::rfc3339_ms);
        let all = |value: &Value| value.as_array().cloned().unwrap_or_default();
        self.days = said["kept_days"].as_i64().unwrap_or(30);
        self.now = said["task"].clone();
        self.changes = all(&said["changes"])
            .iter()
            .filter_map(|one| {
                Some(Change {
                    id: text(&one["id"])?,
                    at_ms: at(&one["at"]),
                    by: text(&one["by_name"]),
                    agent: text(&one["agent"]),
                    was: one["was"].as_object()?.clone(),
                })
            })
            .collect();
        self.bin = all(&said["tasks"])
            .iter()
            .filter_map(|one| {
                Some(Gone {
                    id: text(&one["id"])?,
                    title: text(&one["title"])?,
                    list: text(&one["list_id"])?,
                    at_ms: at(&one["deleted_at"]),
                    by: text(&one["by_name"]),
                })
            })
            .collect();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of_task(was: Value) -> Past {
        let mut past = Past::default();
        let number = past.open(Of::Task("t".into())).number;
        let said = json!({"kept_days": 30,
            "task": {"version": 7, "title": "Rye", "note": null, "status": "open", "due": null, "tags": [],
                     "subtasks": [], "assignee_ids": ["a"]},
            "changes": [{"id": "c", "at": "2027-01-01T10:00:00Z", "by_name": "Anna", "agent": null, "was": was}]});
        assert!(past.heard(number, Some(&said)));
        past
    }

    #[test]
    fn only_what_is_not_so_now_is_put_back() {
        let here = |id: &str| id != "left";
        let mut past = of_task(json!({"title": "Flour", "note": ""}));
        let asked = past.go_back("c", here).unwrap();
        assert_eq!(asked.steps.len(), 1);
        assert_eq!(
            asked.steps[0].body,
            Some(json!({"title": "Flour", "version": 7}))
        );
        assert!(past.busy && past.go_back("c", here).is_none());
        // A day brings its time, and "done" is a request of its own.
        let due = json!({"due_date": "2027-02-01", "due_time": null, "done": true});
        let asked = of_task(due).go_back("c", here).unwrap();
        assert_eq!(
            asked.steps[0].body,
            Some(json!({"due_date": "2027-02-01", "due_time": null, "version": 7}))
        );
        assert_eq!(asked.steps[1].path, "/api/v1/tasks/t/complete");
        // Somebody who is not here any more is not given it again.
        let past = of_task(json!({"assignee_ids": ["a", "left"], "done": false}));
        assert!(past.same(&past.changes[0], here));
    }

    #[test]
    fn the_bin_is_read_again_and_an_old_answer_is_not_heard() {
        let mut past = Past::default();
        let first = past.open(Of::Bin).number;
        let second = past.stir("any").unwrap().number;
        let bin = json!({"kept_days": 30, "tasks": [
            {"id": "t", "title": "Flour", "list_id": "l", "deleted_at": "2027-01-01T10:00:00Z", "by_name": null}]});
        assert!(!past.heard(first, Some(&bin)));
        assert!(past.heard(second, Some(&bin)));
        assert!(past.restore("other").is_none());
        let asked = past.restore("t").unwrap();
        assert_eq!(asked.steps[0].path, "/api/v1/bin/t/restore");
        assert!(past.heard(asked.number, None));
        assert!(past.failed && past.bin.len() == 1);
        // The hub is there again.
        let again = past.again().unwrap();
        assert!(again.steps.is_empty() && past.heard(again.number, Some(&bin)) && !past.failed);
        past.close();
        assert!(past.stir("t").is_none());
        assert!(!past.heard(asked.number + 1, Some(&bin)));
    }
}
