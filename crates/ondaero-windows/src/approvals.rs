// SPDX-License-Identifier: GPL-3.0-or-later

//! What the person's assistants ask to do before it is done (`/api/v1/approvals` of the hub). Nothing of it happens
//! without a yes given here or in another of the person's own apps; a request nobody answers runs out.

use std::collections::HashSet;

use serde_json::Value;

use crate::calendar::Day;

#[derive(Debug, Clone, PartialEq)]
pub struct Approval {
    pub id: String,
    /// The assistant's name, as the person connected it.
    pub who: String,
    pub tool: String,
    pub changes: Vec<Value>,
    /// "waiting" until it is decided; of one that is over, it ran out.
    pub state: String,
    pub until_ms: i64,
    /// Why it was not done.
    pub error: Option<String>,
}

impl Approval {
    fn of(value: &Value) -> Option<Self> {
        let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
        let error = &value["error"];
        Some(Self {
            id: value["id"].as_str().filter(|id| !id.is_empty())?.to_owned(),
            who: value["integration"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            tool: text("tool"),
            changes: value["changes"].as_array().cloned().unwrap_or_default(),
            state: text("state"),
            until_ms: ms_of(&text("expires_at")).unwrap_or_default(),
            error: error["message"]
                .as_str()
                .or(error.as_str())
                .map(str::to_owned),
        })
    }

    /// What it asks, as a title: the action, and what it is done to where that is one thing.
    pub fn title(&self) -> &'static str {
        tool_words(&self.tool)
    }

    pub fn about(&self) -> Option<&str> {
        match self.changes.as_slice() {
            [one] => one["title"].as_str(),
            _ => None,
        }
    }
}

/// How the answer went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    Done,
    Rejected,
    /// Decided elsewhere, withdrawn or run out before the answer came.
    Gone,
    /// The hub took the yes and could not do it: why, if it says.
    NotDone(Option<String>),
    Failed,
}

#[derive(Debug, Clone, Default)]
pub struct Approvals {
    /// Oldest first.
    pub waiting: Vec<Approval>,
    /// Newest first.
    pub decided: Vec<Approval>,
    /// Whether the hub answered the last question; `None` until it does.
    pub heard: Option<bool>,
    /// The questions asked, counted for as long as the program runs: only the last one's answer counts.
    asked: u64,
    /// The one answered and not confirmed yet.
    answer: Option<String>,
    told: HashSet<String>,
}

impl Approvals {
    /// Off the hub nothing can be decided.
    pub fn gone(&mut self) {
        *self = Self {
            told: std::mem::take(&mut self.told),
            asked: self.asked + 1,
            ..Self::default()
        };
    }

    /// The number of a new question.
    pub fn ask(&mut self) -> u64 {
        self.asked += 1;
        self.asked
    }

    pub fn heard(&mut self, number: u64, all: &Value) {
        if number != self.asked {
            return;
        }
        self.heard = Some(all.is_object());
        // Not reached: what is known stays.
        if !all.is_object() {
            return;
        }
        let of = |key: &str| -> Vec<Approval> {
            let all = all[key].as_array().into_iter().flatten();
            all.filter_map(Approval::of).collect()
        };
        self.waiting = of("waiting");
        self.decided = of("decided");
    }

    pub fn busy(&self) -> bool {
        self.answer.is_some()
    }

    /// Whether `id` is answered and the hub has not said so yet.
    pub fn answering(&self, id: &str) -> bool {
        self.answer.as_deref() == Some(id)
    }

    /// Whether `id` may be answered now: one answer at a time.
    pub fn answer(&mut self, id: &str) -> bool {
        let may = !self.busy() && self.waiting.iter().any(|one| one.id == id);
        if may {
            self.answer = Some(id.to_owned());
        }
        may
    }

    /// The hub's answer to a yes or a no: `status` if it said no (0: not reached).
    pub fn answered(&mut self, id: &str, yes: bool, result: Result<&Value, u16>) -> Option<Said> {
        self.answer.take_if(|asked| asked == id)?;
        let said = match result {
            Ok(done) => match done["state"].as_str() {
                // Decided on another device meanwhile, otherwise than here.
                Some("applied") if yes => Said::Done,
                Some("rejected") if !yes => Said::Rejected,
                Some("failed") => {
                    let error = &done["error"];
                    let why = error["message"].as_str().or(error.as_str());
                    Said::NotDone(why.map(str::to_owned))
                }
                _ => Said::Gone,
            },
            Err(404) => Said::Gone,
            Err(_) => Said::Failed,
        };
        if said != Said::Failed {
            self.waiting.retain(|one| one.id != id);
        }
        Some(said)
    }

    /// Those this person was not told of yet.
    pub fn news(&mut self) -> Vec<Approval> {
        let told = &mut self.told;
        self.waiting
            .iter()
            .filter(|one| told.insert(one.id.clone()))
            .cloned()
            .collect()
    }
}

/// "2027-01-05T09:30:00.000Z" or "2027-01-05T11:30:00+02:00" in epoch milliseconds.
pub fn ms_of(at: &str) -> Option<i64> {
    let (day, time) = at.split_once('T')?;
    let (time, east) = match (time.strip_suffix('Z'), time.rfind(['+', '-'])) {
        (Some(time), _) => (time, 0),
        (None, Some(at)) => {
            let (hours, minutes) = time[at + 1..].split_once(':')?;
            let minutes = hours.parse::<i64>().ok()? * 60 + minutes.parse::<i64>().ok()?;
            let ahead = time[at..].starts_with('+');
            (&time[..at], if ahead { minutes } else { -minutes })
        }
        (None, None) => return None,
    };
    let days = Day::parse(day)?.number() - Day::parse("1970-01-01")?.number();
    let mut parts = time.split(':');
    let mut next = || parts.next().and_then(|part| part.parse::<f64>().ok());
    let (hours, minutes, seconds) = (next()?, next()?, next()?);
    let ms = ((hours * 60.0 + minutes) * 60.0 + seconds) * 1000.0;
    Some(days * 86_400_000 + ms as i64 - east * 60_000)
}

/// What a tool of the hub does, in the program's words.
pub fn tool_words(tool: &str) -> &'static str {
    match tool {
        "create_task" => "New task",
        "create_tasks" => "New tasks",
        "update_task_preview" => "Change tasks",
        "complete_task" => "Complete a task",
        "reopen_task" => "Reopen a task",
        "delete_task" => "Delete a task",
        "set_reminder" => "Set a reminder",
        "set_task_status" => "Change a status",
        "set_task_details" => "Change work details",
        "claim_task" => "Take a task",
        "release_task" => "Release a task",
        "add_comment" => "Add a comment",
        "create_list" => "New board",
        "create_lists" => "New boards",
        "update_list" => "Change a board",
        "create_space" => "New space",
        "set_personal_plan" => "Change my plan",
        "set_my_day" => "Change My day",
        "create_calendar_events" => "New events",
        "update_calendar_events_preview" => "Change events",
        "delete_calendar_events_preview" => "Delete events",
        _ => "Change something else",
    }
}

/// A field's name in the program's words; one it does not know is shown as the hub calls it.
pub fn field_words(field: &str) -> String {
    let known = match field {
        "title" | "name" => "Title",
        "note" => "Note",
        "due" => "Due",
        "due_date" => "Due date",
        "due_time" => "Time",
        "reminder" => "Reminder",
        "tags" => "Tags",
        "assignee" | "assignee_id" => "Assignee",
        "assignee_ids" => "Assignees",
        "columns" => "Columns",
        "subtasks" => "Subtasks",
        "repeat" => "Repeat",
        "pinned" => "Pinned",
        "my_day" => "My day",
        "lease_minutes" => "Holds it, minutes",
        "reason" => "Reason",
        "outcome" => "Outcome",
        "summary" => "Summary",
        "url" => "Link",
        "kind" => "Kind",
        "acceptance" => "Acceptance criteria",
        "column" | "column_id" => "Column",
        "list" | "list_id" => "List",
        "space_id" => "Space",
        "rank" => "Place in the list",
        "attachments" => "Files",
        "agent_id" => "Assistant",
        "status" => "Status",
        "text" => "Text",
        "members" | "attendees" => "People",
        "role" => "Role",
        "description" => "Description",
        "location" => "Place",
        "start" => "Start time",
        "end" => "End time",
        "all_day" => "All day",
        "time_zone" => "Time zone",
        "at" => "When",
        "day" => "Day",
        "priority" => "Priority level",
        _ => return field.replace('_', " "),
    };
    known.to_owned()
}

/// How one that is over ended.
pub fn state_words(state: &str) -> &'static str {
    match state {
        "applied" => "done",
        "rejected" => "rejected",
        "cancelled" => "withdrawn",
        "failed" => "not done",
        "applying" => "in progress",
        _ => "ran out",
    }
}

/// Nothing to show: not set, empty, or off.
fn nothing(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => true,
        Value::String(text) => text.is_empty(),
        Value::Array(all) => all.is_empty(),
        Value::Object(all) => all.is_empty(),
        _ => false,
    }
}

/// A word the hub has for a field's value, in the program's words.
pub fn value_words(field: &str, value: &str) -> Option<&'static str> {
    Some(match (field, value) {
        ("status", "open") => "not done yet",
        ("status", "backlog") => "Backlog",
        ("status", "todo") => "To do",
        ("status", "in_progress") => "In progress",
        ("status", "review") => "In review",
        ("status", "testing") => "Testing",
        ("status", "blocked") => "Blocked",
        ("status", "done") => "Done",
        ("outcome", "passed") => "passed",
        ("outcome", "failed") => "failed",
        ("outcome", "partial") => "passed in part",
        _ => return None,
    })
}

/// Writes the text a field has for a person: a date, a moment, the name behind an id; `None`: it stays.
pub type Read<'a> = &'a dyn Fn(&str, &str) -> Option<String>;

/// A field's value as a person reads it; `on`: what stands for a yes, and for nothing.
fn words(field: &str, value: &Value, read: Read, on: [&str; 2]) -> String {
    if nothing(value) {
        return on[1].into();
    }
    match value {
        Value::Bool(_) => on[0].into(),
        Value::String(text) => read(field, text).unwrap_or_else(|| text.clone()),
        Value::Array(all) => {
            let all: Vec<String> = all.iter().map(|one| words(field, one, read, on)).collect();
            all.join(", ")
        }
        Value::Object(all) => {
            let named = |key: &str| all.get(key).and_then(Value::as_str);
            let parts = |keys: &[&str]| {
                let parts = keys.iter().filter_map(|key| all.get(*key));
                let parts = parts.filter(|part| !nothing(part));
                let parts: Vec<String> = parts.map(|part| words(field, part, read, on)).collect();
                parts.join(" ")
            };
            if named("date").is_some() {
                return parts(&["date", "time"]);
            }
            // A reminder comes with the hub's own remarks: only its time and repeat say anything here.
            if named("at").is_some() {
                return parts(&["at", "repeat"]);
            }
            let name = named("name").or(named("title"));
            match (name, named("role")) {
                (Some(name), Some(role)) => format!("{name} ({role})"),
                // A subtask that is done says so: it may be all that changes.
                (Some(name), None) if all.get("done") == Some(&Value::Bool(true)) => {
                    format!("{name} \u{2713}")
                }
                (Some(name), None) => name.to_owned(),
                _ => {
                    let keys: Vec<&str> = all.keys().map(String::as_str).collect();
                    parts(&keys)
                }
            }
        }
        other => other.to_string(),
    }
}

/// A line of what would change: the field, what it was (where that is known) and what it will be.
#[derive(Debug, PartialEq, Eq)]
pub struct Line {
    pub field: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// Said apart from the lines, or only the hub's own.
const APART: [&str; 15] = [
    "action",
    "tool",
    "space",
    "title",
    "list",
    "calendar",
    "before",
    "after",
    "invitations_to",
    "overlaps",
    "event_id",
    "task_id",
    "version",
    "id",
    "recurring",
];

/// Of a task, what the hub keeps for itself, or says in `status` already.
const OWN: [&str; 5] = ["id", "version", "done_at", "created_at", "updated_at"];

/// Every line of one change: nothing the hub says of it is left out but its own ids.
pub fn lines(change: &Value, read: Read, on: [&str; 2]) -> Vec<Line> {
    let (before, after) = (change["before"].as_object(), change["after"].as_object());
    let mut keys: Vec<&String> = Vec::new();
    for key in before.into_iter().chain(after).flat_map(|all| all.keys()) {
        if !keys.contains(&key) && !OWN.contains(&key.as_str()) {
            keys.push(key);
        }
    }
    let null = Value::Null;
    let mut all: Vec<Line> = keys
        .into_iter()
        .filter_map(|key| {
            let was = before.map(|all| all.get(key).unwrap_or(&null));
            let will = after.map(|all| all.get(key).unwrap_or(&null));
            let shown = match (was, will) {
                (Some(was), Some(will)) => was != will,
                (one, other) => !nothing(one.or(other)?),
            };
            let said = |value: &Value| words(key, value, read, on);
            shown.then(|| Line {
                field: key.clone(),
                before: was.map(said),
                after: will.map(said),
            })
        })
        .collect();
    for (key, value) in change.as_object().into_iter().flatten() {
        if !APART.contains(&key.as_str()) && !nothing(value) {
            all.push(Line {
                field: key.clone(),
                before: None,
                after: Some(words(key, value, read, on)),
            });
        }
    }
    all
}

/// The names in a list of them, or of what has a title.
pub fn names(value: &Value) -> Option<String> {
    (!nothing(value)).then(|| words("", value, &|_, _| None, ["", ""]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn asked(id: &str) -> Value {
        json!({"id": id, "integration": {"id": "i", "name": "Claude"}, "tool": "create_task", "state": "waiting",
               "changes": [{"title": "Order flour", "after": {"due": "2027-01-05"}}],
               "expires_at": "2027-01-02T10:30:15.250Z", "error": null})
    }

    #[test]
    fn a_request_is_told_once_and_answered_once() {
        let mut all = Approvals::default();
        let old = all.ask();
        let now = all.ask();
        all.heard(old, &json!({"waiting": [asked("x")], "decided": []}));
        assert!(all.waiting.is_empty(), "an older answer");
        all.heard(
            now,
            &json!({"waiting": [asked("a"), asked("b"), {"no": "id"}], "decided": []}),
        );
        assert_eq!((all.waiting.len(), all.news().len()), (2, 2));
        assert!(all.news().is_empty());
        assert_eq!(all.waiting[0].about(), Some("Order flour"));
        assert_eq!(all.waiting[0].until_ms, 1_798_885_815_250);

        let same = ms_of("2027-01-02T10:30:00Z");
        assert!(same.is_some() && same == ms_of("2027-01-02T12:30:00+02:00"));
        assert_eq!(same, ms_of("2027-01-02T05:00:00-05:30"));
        assert_eq!(ms_of("Tuesday"), None);

        assert!(all.answer("a") && !all.answer("b"), "one at a time");
        assert_eq!(all.answered("b", true, Ok(&json!({}))), None);
        assert_eq!(all.answered("a", true, Err(0)), Some(Said::Failed));
        assert_eq!(all.waiting.len(), 2, "it still waits");
        assert!(all.answer("a"));
        let done = json!({"state": "applied", "result": {}});
        assert_eq!(all.answered("a", true, Ok(&done)), Some(Said::Done));
        // Said no to, and another device had said yes.
        assert!(all.answer("b"));
        assert_eq!(all.answered("b", false, Ok(&done)), Some(Said::Gone));
        assert!(all.waiting.is_empty() && !all.answer("b"));

        all.heard(now, &json!({"waiting": [asked("c")], "decided": []}));
        assert!(all.answer("c"));
        let failed =
            json!({"state": "failed", "error": {"code": "x", "message": "the list is gone"}});
        let said = all.answered("c", true, Ok(&failed));
        assert_eq!(said, Some(Said::NotDone(Some("the list is gone".into()))));
        all.gone();
        all.heard(now, &json!({"waiting": [asked("d")], "decided": []}));
        assert!(all.waiting.is_empty(), "asked before the line dropped");
    }

    #[test]
    fn every_change_is_shown_as_it_was_and_will_be() {
        let day = |_: &str, text: &str| {
            let first = Day::parse("2027-01-01").unwrap();
            Some(format!(
                "day {}",
                Day::parse(text)?.number() - first.number()
            ))
        };
        let line = |field: &str, before: Option<&str>, after: Option<&str>| Line {
            field: field.into(),
            before: before.map(Into::into),
            after: after.map(Into::into),
        };
        let change = json!({
            "action": "update", "title": "Flour", "task_id": "t", "list": "Kitchen",
            "before": {"id": "t", "version": 1, "due": null, "pinned": true, "note": "same", "tags": ["a"]},
            "after": {"id": "t", "version": 2, "due": "2027-01-05", "pinned": false, "note": "same", "tags": ["a", "b"]},
            "reason": "asked", "overlaps": [{"title": "Lunch"}],
        });
        let mut found = lines(&change, &day, ["yes", "none"]);
        found.sort_by(|a, b| a.field.cmp(&b.field));
        assert_eq!(
            found,
            [
                line("due", Some("none"), Some("day 4")),
                line("pinned", Some("yes"), Some("none")),
                line("reason", None, Some("asked")),
                line("tags", Some("a"), Some("a, b")),
            ]
        );
        assert_eq!(names(&change["overlaps"]).as_deref(), Some("Lunch"));
        // Deleted: what goes; new: what comes, without what is empty.
        let gone = json!({"before": {"note": "", "title": "Flour"}});
        assert_eq!(
            lines(&gone, &day, ["yes", "none"]),
            [line("title", Some("Flour"), None)]
        );
        // As a task of the hub has them: what is only the hub's is left out.
        let task = json!({
            "before": {"subtasks": [{"title": "Flour", "done": false}], "reminder": null, "done_at": null},
            "after": {"subtasks": [{"title": "Flour", "done": true}], "done_at": "2027-01-05T10:00:00.000Z",
                      "reminder": {"at": "2027-01-06", "at_ms": 1, "note": "The time is saved."}},
        });
        let mut found = lines(&task, &day, ["yes", "none"]);
        found.sort_by(|a, b| a.field.cmp(&b.field));
        let was = |field, was, will| line(field, Some(was), Some(will));
        let reminder = was("reminder", "none", "day 5");
        assert_eq!(
            found,
            [reminder, was("subtasks", "Flour", "Flour \u{2713}")]
        );
        let people =
            json!({"after": {"members": [{"name": "Anna", "role": "editor"}], "tags": []}});
        let found = lines(&people, &day, ["yes", "none"]);
        assert_eq!(found, [line("members", None, Some("Anna (editor)"))]);
    }
}
