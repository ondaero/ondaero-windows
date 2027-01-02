// SPDX-License-Identifier: GPL-3.0-or-later
//! The assistant and the Tasks window's planner: what of the spaces, lists, boards, people and tasks the AI is told
//! (`describe`), and the actions it takes on them (`act`), with this person's own rights, through the planner, so
//! the hub hears of them as of any change made in the window (`Board::changes`, `outbox`).
use std::borrow::Cow;

use serde_json::Value;

use super::guard::Question;
use crate::calendar::Day;
use crate::planner::{AiAccess, At, Board, Due, Kind, LOCAL_SPACE, Remind, Repeat, Subtask, Task};

/// The actions on tasks the assistant may list. `add_task`, `done_task` and `remove_task` are the island's to-do
/// list's while the planner has no list to write to.
pub const KINDS: [&str; 21] = [
    "team_overview",
    "find_tasks",
    "show_task",
    "open_task",
    "give_task",
    "open_list",
    "add_task",
    "duplicate_task",
    "subtask",
    "clear_done",
    "update_task",
    "move_task",
    "done_task",
    "reopen_task",
    "remove_task",
    "comment_task",
    "add_list",
    "update_list",
    "remove_list",
    "add_space",
    "invite",
];

/// Keep the portable assistant contract for desktop actions. The planner is
/// Windows-specific and its action names come from the same list as dispatch.
pub(super) fn answer_schema() -> String {
    use serde_json::json;
    let mut schema: Value =
        serde_json::from_str(ondaero_assistant::answer::SCHEMA).expect("bundled assistant schema");
    let item = &mut schema["properties"]["actions"]["items"];
    let mut desktop = item.take();
    desktop["properties"]["type"]["enum"]
        .as_array_mut()
        .expect("action names")
        .retain(|name| !KINDS.contains(&name.as_str().unwrap_or_default()));
    let reference = json!({"anyOf":[{"type":"string"},{"type":"integer"}]});
    let mut fields = json!({
        "type":{"type":"string","enum": KINDS},
        "ids":{"type":"array","items":reference},
        "days":{"type":"integer"},
        "done":{"anyOf":[{"type":"boolean"},{"type":"string","enum":["any"]}]}
    });
    for key in ["id", "list", "column", "subtask"] {
        fields[key] = reference.clone();
    }
    for key in [
        "title",
        "text",
        "space",
        "due",
        "time",
        "note",
        "note_append",
        "remind",
        "repeat",
        "query",
        "done_on",
        "priority",
        "person",
        "tag",
        "name",
        "email",
        "role",
    ] {
        fields[key] = json!({"type":"string"});
    }
    for key in [
        "assignees",
        "assign",
        "unassign",
        "tags",
        "add_tags",
        "remove_tags",
        "subtasks",
        "columns",
    ] {
        fields[key] = json!({"type":"array","items":{"type":"string"}});
    }
    for key in ["important", "my_day", "blocked", "hot", "remove"] {
        fields[key] = json!({"type":"boolean"});
    }
    *item = json!({"anyOf":[desktop,{"type":"object","required":["type"],"properties":fields}]});
    schema.to_string()
}

/// The actions that take `ids` (several tasks at once) in place of one `id`.
const MANY: [&str; 5] = [
    "update_task",
    "move_task",
    "done_task",
    "reopen_task",
    "remove_task",
];
/// At most this many tasks `find_tasks` tells.
const MAX_FOUND: usize = 60;

/// At most this many tasks in each part of `team_overview`.
const MAX_TEAM: usize = 20;
/// How many days back `team_overview` looks unless told, and at most.
const TEAM_DAYS: i64 = 7;
const MAX_TEAM_DAYS: i64 = 90;

/// At most this many open tasks are told; the rest are counted.
const MAX_TASKS: usize = 200;
/// At most this many subtasks one action adds.
const MAX_SUBTASKS: usize = 50;
/// The longest note the assistant writes on a task (the hub's).
const MAX_NOTE: usize = 60_000;

/// The time now, and the day a moment falls on where the person is.
#[derive(Clone, Copy)]
pub struct Clock {
    pub now_ms: i64,
    pub day_of: fn(i64) -> Option<Day>,
}

/// Whether the planner has a list this person may write to: then tasks are its, not the island's to-do list's.
pub fn ready(board: &Board) -> bool {
    board.lists.iter().any(|list| board.writable(list.id))
}

/// What AI may do where `list` is.
fn ai_at(board: &Board, list: u32) -> AiAccess {
    board
        .list(list)
        .map_or(AiAccess::Off, |l| board.ai_in(&l.space))
}

/// Whether the assistant may change `list`: this person may, and its space lets AI.
fn may_write(board: &Board, list: u32) -> bool {
    board.writable(list) && ai_at(board, list) == AiAccess::Write
}

/// The planner as AI may see it: without the spaces closed to it, their lists, tasks and people.
fn visible(board: &Board) -> Cow<'_, Board> {
    if board.spaces.iter().all(|s| s.ai != AiAccess::Off) {
        return Cow::Borrowed(board);
    }
    let mut seen = board.clone();
    seen.tasks.retain(|t| ai_at(board, t.list) != AiAccess::Off);
    seen.lists
        .retain(|l| board.ai_in(&l.space) != AiAccess::Off);
    seen.members
        .retain(|m| board.ai_in(&m.space) != AiAccess::Off);
    seen.spaces.retain(|s| s.ai != AiAccess::Off);
    Cow::Owned(seen)
}

/// What the AI is told of the planner: each space with its lists (a board's columns), its people, and the open
/// tasks with where they are, when they are due and who has them.
pub fn describe(board: &Board, clock: Clock) -> String {
    let own = board.own_space();
    let board = &*visible(board);
    let mut text = String::from(
        "Ondaero's tasks (lists are [L<n>], tasks [T<n>]; the Tasks window shows the same):\n",
    );
    let mut spaces: Vec<(String, String, String)> = board
        .spaces
        .iter()
        .map(|space| (space.id.clone(), space.name.clone(), space.role.clone()))
        .collect();
    for list in &board.lists {
        if !spaces.iter().any(|(id, _, _)| *id == list.space) {
            let name = if list.space == LOCAL_SPACE {
                "This computer".to_owned()
            } else {
                board.space_name(&list.space)
            };
            spaces.push((list.space.clone(), name, board.role(&list.space).to_owned()));
        }
    }
    for (id, name, role) in &spaces {
        let lists: Vec<_> = board.lists.iter().filter(|l| l.space == *id).collect();
        let whose = if own.as_deref() == Some(id.as_str()) {
            "your own"
        } else {
            "shared"
        };
        let role = if role.is_empty() { "member" } else { role };
        text.push_str(&format!(
            "Space \"{}\" ({whose}; you are {role}):\n",
            title(name)
        ));
        for list in lists {
            let kind = match list.kind {
                Kind::Board if !list.columns.is_empty() => format!(
                    "board, columns: {}",
                    list.columns
                        .iter()
                        .map(|c| title(&c.name))
                        .collect::<Vec<_>>()
                        .join(" | ")
                ),
                Kind::Board => "board".to_owned(),
                Kind::Personal => "list".to_owned(),
            };
            let read_only = if may_write(board, list.id) {
                ""
            } else {
                ", read only"
            };
            text.push_str(&format!(
                "- [L{}] {} ({kind}{read_only})\n",
                list.id,
                title(&list.name)
            ));
        }
        let people: Vec<String> = board
            .members
            .iter()
            .filter(|m| m.space == *id)
            .map(|m| {
                let me = if m.person == board.me.0 { ", you" } else { "" };
                format!("{} ({}{me})", title(&m.name), m.role)
            })
            .collect();
        if !people.is_empty() {
            text.push_str(&format!("  People: {}\n", people.join(", ")));
        }
    }
    let open: Vec<_> = board.tasks.iter().filter(|t| !t.done).collect();
    if open.is_empty() {
        text.push_str("No open tasks.\n");
    } else {
        text.push_str("Open tasks:\n");
    }
    for task in open.iter().take(MAX_TASKS) {
        text.push_str(&task_line(board, task, clock));
        text.push('\n');
    }
    if open.len() > MAX_TASKS {
        text.push_str(&format!(
            "…and {} more open tasks.\n",
            open.len() - MAX_TASKS
        ));
    }
    let done = board.tasks.len() - open.len();
    if done > 0 {
        text.push_str(&format!("{done} done tasks are not shown.\n"));
    }
    if !board.teams() {
        text.push_str("Shared spaces and invitations need a hub that is connected now.\n");
    }
    text
}

/// A task on one line, as the AI is told it: where it is, when it is due, who has it and the rest.
fn task_line(board: &Board, task: &crate::planner::Task, clock: Clock) -> String {
    let mut line = format!("- [T{}] {}", task.id, title(&task.title));
    if let Some(list) = board.list(task.list) {
        line.push_str(&format!(" — [L{}] {}", list.id, title(&list.name)));
        if let Some(column) = list.columns.get(task.column).or(list.columns.first()) {
            line.push_str(&format!(" / {}", title(&column.name)));
        }
    }
    if let Some(due) = task.due {
        line.push_str(&format!("; due {}", due.day.key()));
        if let Some(minute) = due.minute {
            line.push_str(&format!(" {:02}:{:02}", minute / 60, minute % 60));
        }
    }
    let people: Vec<String> = task
        .assignees
        .iter()
        .map(|id| board.person_name(id))
        .filter(|name| !name.is_empty())
        .map(|name| title(&name))
        .collect();
    if !people.is_empty() {
        line.push_str(&format!("; assigned to {}", people.join(", ")));
    }
    if !task.tags.is_empty() {
        line.push_str(&format!(
            "; tags {}",
            task.tags
                .iter()
                .map(|t| title(t))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if task.pinned {
        line.push_str("; important");
    }
    let (priority, blocked) = board.marks(task);
    if let Some(priority) = priority {
        line.push_str(&format!("; priority P{priority}"));
    }
    if board.is_hot(task) {
        line.push_str("; hot");
    }
    if blocked {
        line.push_str("; blocked");
    }
    if let Some(agent) = board.holder(task, clock.now_ms) {
        line.push_str(&format!("; AI agent on it: {}", title(&agent.name)));
    }
    if task.my_day {
        line.push_str("; in My day");
    }
    let subtasks = task.subtasks.len();
    if subtasks > 0 {
        let done = task.subtasks.iter().filter(|s| s.done).count();
        line.push_str(&format!("; subtasks {done}/{subtasks} done"));
    }
    if !task.note.trim().is_empty() {
        line.push_str("; has a note");
    }
    if let Some(remind) = task.remind {
        line.push_str(&format!("; reminder {}", at_text(remind.at)));
        if let Some(before) = remind.before {
            line.push_str(&format!(" ({before} min before it is due)"));
        }
        if remind.repeat != Repeat::Never {
            line.push_str(&format!(" {}", repeat_text(remind.repeat)));
        }
    }
    if task.done {
        line.push_str("; done");
        if let Some(day) = task.done_at_ms.and_then(clock.day_of) {
            line.push_str(&format!(" {}", day.key()));
        }
    }
    line
}

/// A moment as the AI reads and writes it: "YYYY-MM-DD HH:MM".
fn at_text(at: At) -> String {
    format!(
        "{} {:02}:{:02}",
        at.day.key(),
        at.minute / 60,
        at.minute % 60
    )
}

fn repeat_text(repeat: Repeat) -> &'static str {
    match repeat {
        Repeat::Never => "never",
        Repeat::Daily => "daily",
        Repeat::Weekly => "weekly",
        Repeat::Monthly => "monthly",
        Repeat::Yearly => "yearly",
    }
}

/// A name on one line, as the AI is told it (`ai::context`'s titles).
fn title(text: &str) -> String {
    super::context::title_of(text)
}

/// A number from `[T12]`, `T12`, `12` or 12.
fn number(value: &Value, prefix: char) -> Option<u32> {
    if let Some(n) = value.as_u64() {
        return u32::try_from(n).ok();
    }
    let text = value.as_str()?.trim();
    let text = text.trim_start_matches('[').trim_end_matches(']');
    let text = text
        .strip_prefix(prefix)
        .or_else(|| text.strip_prefix(prefix.to_ascii_lowercase()))
        .unwrap_or(text);
    let text = text.trim_start_matches('#');
    text.parse().ok()
}

fn text_of(action: &Value, key: &str) -> String {
    action[key].as_str().unwrap_or_default().trim().to_owned()
}

/// Names from a list of strings, or one string.
fn names(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::Array(items) => Some(
            items
                .iter()
                .filter_map(|item| item.as_str())
                .map(|item| item.trim().to_owned())
                .filter(|item| !item.is_empty())
                .collect(),
        ),
        Value::String(one) if !one.trim().is_empty() => Some(vec![one.trim().to_owned()]),
        Value::String(_) => Some(Vec::new()),
        _ => None,
    }
}

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// A list by `[L4]`, its number, or its name (one only).
fn list_of(board: &Board, value: &Value) -> Result<u32, String> {
    if let Some(id) = number(value, 'L')
        && ai_at(board, id) != AiAccess::Off
    {
        return Ok(id);
    }
    let name = value.as_str().unwrap_or_default();
    let found: Vec<u32> = board
        .lists
        .iter()
        .filter(|l| same(&l.name, name) && ai_at(board, l.id) != AiAccess::Off)
        .map(|l| l.id)
        .collect();
    match found.as_slice() {
        [one] => Ok(*one),
        [] => Err(format!(
            "there is no list {value}: use an [L<n>] from what Ondaero knows"
        )),
        _ => Err(format!("several lists are named {value}: use its [L<n>]")),
    }
}

/// A space by its id or its name.
fn space_of(board: &Board, value: &Value) -> Result<String, String> {
    let wanted = value.as_str().unwrap_or_default().trim();
    if wanted.is_empty() {
        return board
            .own_space()
            .filter(|own| board.ai_in(own) != AiAccess::Off)
            .ok_or_else(|| "there is no space of your own here".to_owned());
    }
    let found: Vec<&str> = board
        .spaces
        .iter()
        .filter(|s| s.ai != AiAccess::Off && (s.id == wanted || same(&s.name, wanted)))
        .map(|s| s.id.as_str())
        .collect();
    match found.as_slice() {
        [one] => Ok((*one).to_owned()),
        [] => Err(format!("there is no space \"{wanted}\"")),
        _ => Err(format!("several spaces are named \"{wanted}\"")),
    }
}

/// A column of `list` by its name or its number (1 the first).
fn column_of(board: &Board, list: u32, value: &Value) -> Result<usize, String> {
    let columns = &board.list(list).ok_or("no such list")?.columns;
    if columns.is_empty() {
        return Err("that list has no columns".into());
    }
    if let Some(n) = value.as_u64() {
        return usize::try_from(n)
            .ok()
            .filter(|n| (1..=columns.len()).contains(n))
            .map(|n| n - 1)
            .ok_or_else(|| format!("the list has {} columns", columns.len()));
    }
    let name = value.as_str().unwrap_or_default();
    columns
        .iter()
        .position(|c| same(&c.name, name))
        .ok_or_else(|| {
            format!(
                "the list has no column \"{name}\"; its columns: {}",
                columns
                    .iter()
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
}

/// Whether `name` (as the user said it) is this person.
fn is_me(name: &str) -> bool {
    ["me", "я", "мне", "меня", "myself"].contains(&name.trim().to_lowercase().as_str())
}

/// Whether member `m` is who the user named `name`: the whole name, or how it starts.
fn named(m: &crate::planner::Member, name: &str) -> bool {
    same(&m.name, name)
        || m.name
            .to_lowercase()
            .starts_with(&name.trim().to_lowercase())
}

/// Where a new task goes when no list is named: the first list of the space named (a team), else a list the
/// people it is for all share with the user (a team's board before anything of the user's own), else the user's
/// own first list.
fn default_list(board: &Board, action: &Value) -> Result<u32, String> {
    if let Some(space) = action.get("space").filter(|v| !v.is_null()) {
        let space = space_of(board, space)?;
        return board
            .lists
            .iter()
            .filter(|l| l.space == space && may_write(board, l.id))
            .min_by_key(|l| (l.kind != Kind::Board, l.id))
            .map(|l| l.id)
            .ok_or_else(|| "you may not add tasks in that space".to_owned());
    }
    let others: Vec<String> = names(&action["assignees"])
        .unwrap_or_default()
        .into_iter()
        .filter(|n| !is_me(n))
        .collect();
    if others.is_empty() {
        // `Board::first_list`, of those the assistant may change.
        return board
            .lists
            .iter()
            .filter(|l| may_write(board, l.id))
            .min_by_key(|l| (l.space == LOCAL_SPACE, l.kind == Kind::Board))
            .map(|l| l.id)
            .ok_or_else(|| "there is no list you may add to".to_owned());
    }
    let own = board.own_space();
    board
        .lists
        .iter()
        .filter(|l| may_write(board, l.id))
        .filter(|l| {
            let may = board.assignable(l.id);
            others.iter().all(|n| may.iter().any(|m| named(m, n)))
        })
        .min_by_key(|l| (Some(&l.space) == own.as_ref(), l.kind != Kind::Board, l.id))
        .map(|l| l.id)
        .ok_or_else(|| {
            format!(
                "no list you may write to is shared with {}: invite them into a space first (invite)",
                others.join(", ")
            )
        })
}

/// People who may have a task of `list`, by their names ("me" is this person).
fn people_of(board: &Board, list: u32, wanted: &[String]) -> Result<Vec<String>, String> {
    let may = board.assignable(list);
    let mut ids = Vec::new();
    for name in wanted {
        let id = if is_me(name) {
            Some(board.me.0.clone()).filter(|id| may.iter().any(|m| m.person == *id))
        } else {
            let found: Vec<&str> = may
                .iter()
                .filter(|m| named(m, name))
                .map(|m| m.person.as_str())
                .collect();
            match found.as_slice() {
                [one] => Some((*one).to_owned()),
                [] => None,
                _ => {
                    return Err(format!(
                        "several people could be \"{name}\": give the whole name"
                    ));
                }
            }
        };
        match id {
            Some(id) if !ids.contains(&id) => ids.push(id),
            Some(_) => {}
            None => {
                let names: Vec<&str> = may.iter().map(|m| m.name.as_str()).collect();
                return Err(if names.is_empty() {
                    "nobody can be given tasks in that list".to_owned()
                } else {
                    format!(
                        "\"{name}\" cannot have tasks in that list; who can: {}",
                        names.join(", ")
                    )
                });
            }
        }
    }
    Ok(ids)
}

/// A due date from `due` ("YYYY-MM-DD", "" or null to clear) and `time` ("HH:MM"); `None` when not given.
fn due_of(action: &Value, today: Day) -> Result<Option<Option<Due>>, String> {
    let given = action.get("due");
    let time = action.get("time").and_then(Value::as_str).map(str::trim);
    if given.is_none() && time.is_none() {
        return Ok(None);
    }
    let day = match given {
        Some(Value::Null) => return Ok(Some(None)),
        Some(Value::String(text)) if text.trim().is_empty() => return Ok(Some(None)),
        Some(Value::String(text)) => match text.trim().to_lowercase().as_str() {
            "today" | "сегодня" => today,
            "tomorrow" | "завтра" => today.add(1),
            other => Day::parse(other).ok_or("due must be YYYY-MM-DD")?,
        },
        Some(_) => return Err("due must be YYYY-MM-DD".into()),
        None => today,
    };
    let minute = match time {
        None | Some("") => None,
        Some(text) => {
            let (h, m) = text.split_once(':').ok_or("time must be HH:MM")?;
            let (h, m) = (
                h.parse::<u32>().map_err(|_| "time must be HH:MM")?,
                m.parse::<u32>().map_err(|_| "time must be HH:MM")?,
            );
            if h > 23 || m > 59 {
                return Err("time must be HH:MM".into());
            }
            Some(h * 60 + m)
        }
    };
    Ok(Some(Some(Due { day, minute })))
}

/// One action of `KINDS` done on the planner (its messages for the hub go with the next `tasks_tell`); what it
/// did, as the AI is told it, or why it could not.
pub fn act(
    board: &mut Board,
    action: &Value,
    today: Day,
    clock: Clock,
    new_id: &mut dyn FnMut() -> String,
) -> Result<String, String> {
    let kind = action["type"].as_str().unwrap_or_default();
    // Several tasks at once: the same done to each, what worked told with what did not.
    if let Some(ids) = action["ids"].as_array().filter(|_| MANY.contains(&kind)) {
        let (mut said, mut failed) = (Vec::new(), Vec::new());
        for id in ids.iter().take(MAX_TASKS) {
            let mut one = action.clone();
            if let Some(fields) = one.as_object_mut() {
                fields.remove("ids");
                fields.insert("id".into(), id.clone());
            }
            match act_one(board, &one, today, clock, new_id) {
                Ok(done) => said.push(done),
                Err(why) => failed.push(format!("{id}: {why}")),
            }
        }
        return match (said.is_empty(), failed.is_empty()) {
            (true, true) => Err("ids is empty".into()),
            (true, false) => Err(failed.join("; ")),
            (false, true) => Ok(said.join(", ")),
            (false, false) => Ok(format!(
                "{}; not done: {}",
                said.join(", "),
                failed.join("; ")
            )),
        };
    }
    act_one(board, action, today, clock, new_id)
}

/// A task by its `id` (or `task`) that may only be read.
fn task_seen(board: &Board, action: &Value) -> Result<u32, String> {
    number(&action["id"], 'T')
        .or_else(|| number(&action["task"], 'T'))
        .filter(|id| {
            board
                .task(*id)
                .is_some_and(|t| ai_at(board, t.list) != AiAccess::Off)
        })
        .ok_or_else(|| "id must be a [T<n>] from what Ondaero knows or find_tasks found".to_owned())
}

/// What `open_task` and `open_list` open in the Tasks window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    Task(u32),
    List(u32),
    /// The dialog that gives it to an agent, the one named or none.
    Give(u32, Option<crate::agents::Agent>),
}

/// The task or list an `open_task` or `open_list` names.
pub fn shown(board: &Board, action: &Value) -> Result<Shown, String> {
    if action["type"] == "open_list" {
        let value = action
            .get("list")
            .or(action.get("id"))
            .unwrap_or(&Value::Null);
        list_of(board, value).map(Shown::List)
    } else if action["type"] == "give_task" {
        use crate::agents::Agent;
        let named = text_of(action, "name").to_lowercase();
        let agent = Agent::ALL.into_iter().find(|a| named.contains(a.id()));
        if agent.is_none() && !named.trim().is_empty() {
            return Err(
                "name must be Claude Code or Codex: Ondaero gives tasks to no other".into(),
            );
        }
        task_seen(board, action).map(|id| Shown::Give(id, agent))
    } else {
        task_seen(board, action).map(Shown::Task)
    }
}

/// When a found task may be due.
enum When {
    Any,
    Never,
    Before(Day),
    Between(Day, Day),
}

fn when_of(text: &str, today: Day) -> Result<When, String> {
    let text = text.trim().to_lowercase();
    let day = |t: &str| match t.trim() {
        "today" | "сегодня" => Ok(today),
        "tomorrow" | "завтра" => Ok(today.add(1)),
        "yesterday" | "вчера" => Ok(today.add(-1)),
        other => Day::parse(other).ok_or_else(|| format!("\"{other}\" is not a day: YYYY-MM-DD")),
    };
    Ok(match text.as_str() {
        "" | "any" | "all" => When::Any,
        "none" | "no" | "never" => When::Never,
        "overdue" | "late" | "просрочено" => When::Before(today),
        "week" | "next7" | "неделя" => When::Between(today, today.add(6)),
        range if range.contains("..") => {
            let (from, to) = range.split_once("..").unwrap_or_default();
            When::Between(day(from)?, day(to)?)
        }
        one => {
            let d = day(one)?;
            When::Between(d, d)
        }
    })
}

/// The tasks `find_tasks` asks for: by words (in the title, note, tags and subtasks), list, space, person, tag,
/// due date, done or not and on which day, importance, priority, hot or not, blocked or not, and My day.
fn find(board: &Board, action: &Value, today: Day, clock: Clock) -> Result<String, String> {
    let words = text_of(action, "query").to_lowercase();
    let list = match action.get("list").filter(|v| !v.is_null()) {
        Some(value) => Some(list_of(board, value)?),
        None => None,
    };
    let space = match action.get("space").filter(|v| !v.is_null()) {
        Some(value) => Some(space_of(board, value)?),
        None => None,
    };
    let person = text_of(action, "person");
    let person: Option<Option<String>> = if person.is_empty() {
        None
    } else if ["nobody", "none", "unassigned", "никто", "никому"]
        .contains(&person.to_lowercase().as_str())
    {
        Some(None)
    } else if is_me(&person) {
        Some(Some(board.me.0.clone()))
    } else {
        let mut ids: Vec<&str> = board
            .members
            .iter()
            .filter(|m| named(m, &person))
            .map(|m| m.person.as_str())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        match ids.as_slice() {
            [one] => Some(Some((*one).to_owned())),
            [] => return Err(format!("nobody named \"{person}\" shares a space with you")),
            _ => {
                return Err(format!(
                    "several people could be \"{person}\": give the whole name"
                ));
            }
        }
    };
    let tag = text_of(action, "tag")
        .trim_start_matches('#')
        .to_lowercase();
    let done = match &action["done"] {
        Value::Bool(done) => Some(*done),
        Value::String(any) if ["any", "all"].contains(&any.as_str()) => None,
        _ => Some(false),
    };
    let when = when_of(action["due"].as_str().unwrap_or_default(), today)?;
    let done_on = text_of(action, "done_on");
    let done_on = match when_of(&done_on, today)? {
        When::Any => None,
        When::Between(from, to) => Some((from, to)),
        _ => return Err("done_on is a day, or YYYY-MM-DD..YYYY-MM-DD".into()),
    };
    // Asked for by the day they were done: done ones, whatever else is said.
    let done = if done_on.is_some() { Some(true) } else { done };
    let priority = match text_of(action, "priority").to_uppercase().as_str() {
        "" => None,
        "P0" => Some(0),
        "P1" => Some(1),
        "P2" => Some(2),
        "P3" => Some(3),
        _ => return Err("priority is P0, P1, P2 or P3".into()),
    };
    let blocked = action["blocked"].as_bool();
    let hot = action["hot"].as_bool();
    let important = action["important"].as_bool();
    let my_day = action["my_day"].as_bool();
    let mut found: Vec<&Task> = board
        .tasks
        .iter()
        .filter(|t| done.is_none_or(|done| t.done == done))
        .filter(|t| list.is_none_or(|l| t.list == l))
        .filter(|t| {
            space
                .as_ref()
                .is_none_or(|s| board.list(t.list).is_some_and(|l| l.space == *s))
        })
        .filter(|t| match &person {
            None => true,
            Some(None) => t.assignees.is_empty(),
            Some(Some(id)) => t.assignees.contains(id),
        })
        .filter(|t| tag.is_empty() || t.tags.iter().any(|x| x.to_lowercase() == tag))
        .filter(|t| important.is_none_or(|i| t.pinned == i))
        .filter(|t| my_day.is_none_or(|m| t.my_day == m))
        .filter(|t| priority.is_none_or(|p| board.marks(t).0 == Some(p)))
        .filter(|t| blocked.is_none_or(|b| board.marks(t).1 == b))
        .filter(|t| hot.is_none_or(|h| board.is_hot(t) == h))
        .filter(|t| {
            done_on.is_none_or(|(from, to)| {
                t.done_at_ms
                    .and_then(clock.day_of)
                    .is_some_and(|day| day >= from && day <= to)
            })
        })
        .filter(|t| match when {
            When::Any => true,
            When::Never => t.due.is_none(),
            When::Before(day) => t.due.is_some_and(|d| d.day < day),
            When::Between(from, to) => t.due.is_some_and(|d| d.day >= from && d.day <= to),
        })
        .filter(|t| {
            words.is_empty()
                || t.title.to_lowercase().contains(&words)
                || t.note.to_lowercase().contains(&words)
                || t.tags.iter().any(|x| x.to_lowercase().contains(&words))
                || t.subtasks
                    .iter()
                    .any(|x| x.title.to_lowercase().contains(&words))
        })
        .collect();
    if found.is_empty() {
        return Ok("no task matches".into());
    }
    found.sort_by_key(|t| (t.due.is_none(), t.due, t.id));
    let mut text = format!("{} found:\n", found.len());
    for task in found.iter().take(MAX_FOUND) {
        text.push_str(&task_line(board, task, clock));
        text.push('\n');
    }
    if found.len() > MAX_FOUND {
        text.push_str(&format!(
            "…and {} more: ask more narrowly\n",
            found.len() - MAX_FOUND
        ));
    }
    Ok(text)
}

/// How a shared space is doing, as `team_overview` tells it: what each person has, and the tasks that are overdue,
/// nobody's or done lately. Only of what this person sees there.
fn team(board: &Board, action: &Value, today: Day, clock: Clock) -> Result<String, String> {
    let space = match action.get("space").filter(|v| !v.is_null()) {
        Some(value) => space_of(board, value)?,
        None => {
            let own = board.own_space();
            let shared: Vec<&String> = board
                .spaces
                .iter()
                .map(|s| &s.id)
                .filter(|id| Some(*id) != own.as_ref())
                .collect();
            match shared.as_slice() {
                [one] => (*one).clone(),
                [] => return Err("there is no shared space".into()),
                _ => return Err("there are several shared spaces: name one in space".into()),
            }
        }
    };
    let days = match action.get("days").filter(|v| !v.is_null()) {
        None => TEAM_DAYS,
        Some(days) => days
            .as_i64()
            .filter(|days| (1..=MAX_TEAM_DAYS).contains(days))
            .ok_or_else(|| format!("days is a number from 1 to {MAX_TEAM_DAYS}"))?,
    };
    let since = clock.now_ms.saturating_sub(days * 86_400_000);
    let soon = today.add(6);
    let mut tasks: Vec<&Task> = board
        .tasks
        .iter()
        .filter(|t| board.list(t.list).is_some_and(|l| l.space == space))
        .collect();
    tasks.sort_by_key(|t| (t.due.is_none(), t.due, t.id));
    let overdue = |t: &Task| !t.done && t.due.is_some_and(|d| d.day < today);
    let near = |t: &Task| !t.done && t.due.is_some_and(|d| d.day >= today && d.day <= soon);
    let finished = |t: &Task| t.done && t.done_at_ms.is_some_and(|at| at >= since);
    let counts = |of: &dyn Fn(&Task) -> bool| {
        let count =
            |test: &dyn Fn(&Task) -> bool| tasks.iter().filter(|t| of(t) && test(t)).count();
        format!(
            "{} open, {} overdue, {} due in 7 days, {} done in the last {days} days",
            count(&|t| !t.done),
            count(&overdue),
            count(&near),
            count(&finished)
        )
    };
    let mut text = format!(
        "Space \"{}\": {}\n",
        title(&board.space_name(&space)),
        counts(&|_| true)
    );
    for member in board.members.iter().filter(|m| m.space == space) {
        let me = if member.person == board.me.0 {
            ", you"
        } else {
            ""
        };
        text.push_str(&format!(
            "- {} ({}{me}): {}\n",
            title(&member.name),
            member.role,
            counts(&|t| t.assignees.contains(&member.person))
        ));
    }
    let nobody = |t: &Task| !t.done && t.assignees.is_empty();
    let mut part = |name: &str, mut found: Vec<&Task>, newest: bool| {
        if found.is_empty() {
            return;
        }
        if newest {
            found.sort_by_key(|t| std::cmp::Reverse(t.done_at_ms));
        }
        text.push_str(&format!("{name} ({}):\n", found.len()));
        for task in found.iter().take(MAX_TEAM) {
            text.push_str(&task_line(board, task, clock));
            text.push('\n');
        }
        if found.len() > MAX_TEAM {
            text.push_str(&format!("…and {} more\n", found.len() - MAX_TEAM));
        }
    };
    let those = |test: &dyn Fn(&Task) -> bool| tasks.iter().copied().filter(|t| test(t)).collect();
    part("Overdue", those(&overdue), false);
    part("Assigned to nobody", those(&nobody), false);
    part("Done lately", those(&finished), true);
    Ok(text)
}

/// All of one task, as `show_task` tells it: its line, the whole note, each subtask, the comments and files.
fn show(board: &Board, id: u32, clock: Clock) -> String {
    let Some(task) = board.task(id) else {
        return "no such task".into();
    };
    let mut text = task_line(board, task, clock);
    text.push('\n');
    if !board.task_writable(id) {
        text.push_str("You may only read it.\n");
    }
    if !task.note.trim().is_empty() {
        let note: String = task.note.chars().take(4000).collect();
        text.push_str(&format!("Note:\n{note}\n"));
    }
    if !task.subtasks.is_empty() {
        text.push_str("Subtasks:\n");
        for (n, sub) in task.subtasks.iter().enumerate() {
            let mark = if sub.done { "x" } else { " " };
            text.push_str(&format!("{}. [{mark}] {}\n", n + 1, title(&sub.title)));
        }
    }
    if let Some(comments) = board.comments.get(&id).filter(|c| !c.is_empty()) {
        text.push_str(&format!("Comments ({}):\n", comments.len()));
        for comment in comments.iter().rev().take(20).rev() {
            text.push_str(&format!(
                "- {}: {}\n",
                match &comment.agent {
                    Some(agent) =>
                        format!("{} (for {})", title(&agent.name), title(&comment.by_name)),
                    None => title(&comment.by_name).to_string(),
                },
                title(&comment.text)
            ));
        }
    }
    if !task.attachments.is_empty() {
        let files: Vec<String> = task.attachments.iter().map(|a| title(&a.name)).collect();
        text.push_str(&format!("Files: {}\n", files.join(", ")));
    }
    text
}

/// One subtask of `task` by its number (1 the first) or its title.
fn subtask_of(task: &Task, value: &Value) -> Result<usize, String> {
    if let Some(n) = value
        .as_u64()
        .or_else(|| value.as_str().and_then(|t| t.trim().parse().ok()))
    {
        return usize::try_from(n)
            .ok()
            .filter(|n| (1..=task.subtasks.len()).contains(n))
            .map(|n| n - 1)
            .ok_or_else(|| format!("the task has {} subtasks", task.subtasks.len()));
    }
    let wanted = value.as_str().unwrap_or_default().trim().to_lowercase();
    let found: Vec<usize> = task
        .subtasks
        .iter()
        .enumerate()
        .filter(|(_, s)| s.title.to_lowercase().contains(&wanted) && !wanted.is_empty())
        .map(|(n, _)| n)
        .collect();
    match found.as_slice() {
        [one] => Ok(*one),
        [] => Err("no such subtask: give its number from show_task".into()),
        _ => Err("several subtasks match: give its number from show_task".into()),
    }
}

fn act_one(
    board: &mut Board,
    action: &Value,
    today: Day,
    clock: Clock,
    new_id: &mut dyn FnMut() -> String,
) -> Result<String, String> {
    match action["type"].as_str().unwrap_or_default() {
        "find_tasks" => find(&visible(board), action, today, clock),
        "team_overview" => team(&visible(board), action, today, clock),
        "show_task" => {
            let id = task_seen(board, action)?;
            let awaited = board.ask_comments(id);
            let mut text = show(board, id, clock);
            if awaited {
                text.push_str("Its comments are on their way from the hub: show_task it again to read them.\n");
            }
            Ok(text)
        }
        // The island opens the window (`shown`); here only whether there is such a task or list.
        "open_task" | "open_list" => shown(board, action).map(|_| "opened in Tasks".to_owned()),
        // The same: the window asks for the folder, and the person starts it there.
        "give_task" => match shown(board, action)? {
            Shown::Give(id, _) if board.task(id).is_some_and(|t| t.done) => {
                Err("the task is done already".into())
            }
            Shown::Give(id, _) if !board.task_writable(id) => {
                Err("the person can only view this task".into())
            }
            _ => Ok("asked in Tasks: nothing started yet, the person picks the folder and presses Start".into()),
        },
        "duplicate_task" => {
            let from = task_seen(board, action)?;
            let task = board.task(from).ok_or("no such task")?.clone();
            let list = match action.get("list").filter(|v| !v.is_null()) {
                Some(value) => list_of(board, value)?,
                None => task.list,
            };
            if !may_write(board, list) {
                return Err("you may only read that list".into());
            }
            let name = Some(text_of(action, "title"))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| task.title.clone());
            let column = if list == task.list { task.column } else { 0 };
            let id = board
                .add(&name, list, column, task.due, false)
                .ok_or("the copy could not be added")?;
            // Its people only where they may have it.
            let may = board.assignable(list);
            let people: Vec<String> = task
                .assignees
                .iter()
                .filter(|p| may.iter().any(|m| m.person == **p))
                .cloned()
                .collect();
            let copy = board.task_mut(id).ok_or("no such task")?;
            copy.note = task.note;
            copy.tags = task.tags;
            copy.pinned = task.pinned;
            copy.remind = task.remind;
            copy.assignees = people;
            copy.subtasks = task
                .subtasks
                .iter()
                .map(|s| Subtask {
                    id: new_id(),
                    title: s.title.clone(),
                    done: false,
                })
                .collect();
            Ok(format!("copied as [T{id}]"))
        }
        "subtask" => {
            let id = task_of(board, action)?;
            let task = board.task_mut(id).ok_or("no such task")?;
            let n = subtask_of(task, subtask_named(action)?)?;
            if action["remove"] == true {
                let gone = task.subtasks.remove(n);
                return Ok(format!(
                    "subtask \"{}\" of [T{id}] deleted",
                    title(&gone.title)
                ));
            }
            let renamed = text_of(action, "title");
            if !renamed.is_empty() {
                task.subtasks[n].title = renamed.chars().take(200).collect();
            }
            if let Some(done) = action["done"].as_bool() {
                task.subtasks[n].done = done;
            }
            let sub = &task.subtasks[n];
            Ok(format!(
                "subtask {} of [T{id}]: \"{}\"{}",
                n + 1,
                title(&sub.title),
                if sub.done { ", done" } else { ", open" }
            ))
        }
        "clear_done" => {
            let list = list_of(board, action.get("list").unwrap_or(&Value::Null))?;
            let done = done_of(board, list)?;
            for id in &done {
                board.delete(*id);
            }
            Ok(format!("{} done tasks deleted", done.len()))
        }
        "add_task" => {
            let title = [text_of(action, "title"), text_of(action, "text")]
                .into_iter()
                .find(|t| !t.is_empty())
                .ok_or("a task needs a title")?;
            let list = match action.get("list") {
                Some(value) if !value.is_null() => list_of(board, value)?,
                _ => default_list(board, action)?,
            };
            if let Some(space) = action.get("space").filter(|v| !v.is_null()) {
                let expected = space_of(board, space)?;
                if text_of(action, "space").is_empty()
                    || board.list(list).is_none_or(|l| l.space != expected)
                {
                    return Err("the list does not match the requested space".into());
                }
            }
            if !may_write(board, list) {
                return Err("you may only read that list".into());
            }
            let column = match action.get("column") {
                Some(value) if !value.is_null() => column_of(board, list, value)?,
                _ => 0,
            };
            let due = due_of(action, today)?.flatten();
            let my_day = action["my_day"] == true;
            let id = board
                .add(&title, list, column, due, my_day)
                .ok_or("the task could not be added")?;
            if let Err(why) = change(board, id, action, today, new_id, true) {
                board.delete(id);
                return Err(why);
            }
            Ok(format!("added as [T{id}]"))
        }
        "update_task" | "move_task" => {
            let id = task_of(board, action)?;
            if action["type"] == "move_task"
                && action["list"].is_null()
                && action["column"].is_null()
            {
                return Err("move_task needs a list or column".into());
            }
            if !action["space"].is_null() {
                let target = if action["list"].is_null() {
                    board.task(id).ok_or("no such task")?.list
                } else {
                    list_of(board, &action["list"])?
                };
                let expected = space_of(board, &action["space"])?;
                if text_of(action, "space").is_empty()
                    || board.list(target).is_none_or(|l| l.space != expected)
                {
                    return Err("give a list in the requested space".into());
                }
            }
            // A rejected column, date or assignee must not leave a partially moved task.
            let before = board.task(id).ok_or("no such task")?.clone();
            if let Err(reason) = change(board, id, action, today, new_id, false) {
                *board.task_mut(id).ok_or("no such task")? = before;
                return Err(reason);
            }
            Ok(format!("[T{id}] changed"))
        }
        "done_task" | "reopen_task" => {
            let id = task_of(board, action)?;
            let done = action["type"] == "done_task";
            let task = board.task_mut(id).ok_or("no such task")?;
            task.done = done;
            Ok(if done {
                format!("[T{id}] done")
            } else {
                format!("[T{id}] open again")
            })
        }
        "remove_task" => {
            let id = task_of(board, action)?;
            board.delete(id).ok_or("no such task")?;
            Ok(format!("[T{id}] deleted"))
        }
        "comment_task" => {
            let id = task_of(board, action)?;
            let words = text_of(action, "text");
            if words.is_empty() {
                return Err("a comment needs text".into());
            }
            let message = board
                .comment(id, &words, clock.now_ms, new_id())
                .ok_or("comments need the hub, connected now")?;
            board.outbox.push(message);
            Ok(format!("commented on [T{id}]"))
        }
        "add_list" => {
            let name = text_of(action, "name");
            if name.is_empty() {
                return Err("a list needs a name".into());
            }
            let space = space_of(board, &action["space"])?;
            if board.ai_in(&space) != AiAccess::Write {
                return Err("AI may only read that space".into());
            }
            let id = if Some(&space) == board.own_space().as_ref() {
                board.add_list(&name)
            } else {
                let anchor = board
                    .lists
                    .iter()
                    .find(|l| l.space == space && l.kind == Kind::Board && may_write(board, l.id))
                    .map(|l| l.id)
                    .ok_or("you may not add lists to that space (or it has no board yet)")?;
                board.add_team_list(anchor, &name)
            }
            .ok_or("the list could not be added")?;
            if let Some(columns) = names(&action["columns"]).filter(|c| !c.is_empty()) {
                set_columns(board, id, &columns)?;
            }
            Ok(format!("added as [L{id}]"))
        }
        "update_list" => {
            let id = list_of(board, &action["list"])?;
            if !may_write(board, id) {
                return Err("you may only read that list".into());
            }
            let name = text_of(action, "name");
            if !name.is_empty() {
                if !board.list_renamable(id) {
                    return Err("you may not rename that list".into());
                }
                let list = board
                    .lists
                    .iter_mut()
                    .find(|l| l.id == id)
                    .ok_or("no such list")?;
                list.name = name.chars().take(100).collect();
            }
            if let Some(columns) = names(&action["columns"]) {
                set_columns(board, id, &columns)?;
            }
            Ok(format!("[L{id}] changed"))
        }
        "remove_list" => {
            let id = deletable(board, action)?;
            let gone = board
                .delete_list(id, clock.now_ms)
                .ok_or("that list cannot be deleted (the default list, or you may not)")?;
            Ok(format!("[L{id}] deleted with its {gone} tasks"))
        }
        "add_space" => {
            let name = text_of(action, "name");
            if name.is_empty() {
                return Err("a space needs a name".into());
            }
            if !board.teams() {
                return Err("spaces need a hub with teams, connected now".into());
            }
            board
                .outbox
                .push(serde_json::json!({"t": "team", "op": "space_create",
                "request_id": new_id(), "name": name.chars().take(100).collect::<String>()}));
            Ok("the hub was asked to make the space; it shows with a first board once made".into())
        }
        "invite" => {
            let (space, role, whom) = invited(board, action)?;
            Ok(match whom {
                Whom::Email(email) => {
                    board
                        .outbox
                        .push(serde_json::json!({"t": "team", "op": "invite_email",
                        "request_id": new_id(), "space_id": space, "email": email, "role": role}));
                    format!("an invitation goes to {email}")
                }
                Whom::Person(id, name) => {
                    board
                        .outbox
                        .push(serde_json::json!({"t": "team", "op": "invite_create",
                        "request_id": new_id(), "space_id": space, "person_id": id, "role": role}));
                    format!("{name} is invited")
                }
            })
        }
        other => Err(format!("{other} is not an action on tasks")),
    }
}

/// The done tasks of `list`, if they may be deleted.
fn done_of(board: &Board, list: u32) -> Result<Vec<u32>, String> {
    if !may_write(board, list) {
        return Err("you may only read that list".into());
    }
    Ok(board
        .tasks
        .iter()
        .filter(|t| t.list == list && t.done)
        .map(|t| t.id)
        .collect())
}

/// The list `remove_list` names, if it may be deleted.
fn deletable(board: &Board, action: &Value) -> Result<u32, String> {
    let id = list_of(board, &action["list"])?;
    if !may_write(board, id) || !board.list_deletable(id) {
        return Err("that list cannot be deleted (the default list, or you may not)".into());
    }
    Ok(id)
}

/// Who an `invite` is for: an address, or someone known (their id and name).
enum Whom {
    Email(String),
    Person(String, String),
}

/// An `invite` read and checked: the space, the role and who.
fn invited(board: &Board, action: &Value) -> Result<(String, &'static str, Whom), String> {
    if !board.teams() {
        return Err("invitations need a hub with teams, connected now".into());
    }
    let space = space_of(board, &action["space"])?;
    if board.role(&space) != "owner" {
        return Err("only the space's owner may invite".into());
    }
    if board.ai_in(&space) != AiAccess::Write {
        return Err("AI may only read that space".into());
    }
    let role = match text_of(action, "role").as_str() {
        "" | "editor" => "editor",
        "viewer" => "viewer",
        _ => return Err("role must be editor or viewer".into()),
    };
    let email = text_of(action, "email");
    let person = text_of(action, "person");
    if !email.is_empty() {
        if !board.email_invites {
            return Err("this hub does not send invitations by e-mail".into());
        }
        let (name, domain) = email
            .split_once('@')
            .ok_or("that is not an e-mail address")?;
        // Marks that are not seen would make the address asked about read as another.
        if name.is_empty()
            || !domain.contains('.')
            || email
                .chars()
                .any(|c| c.is_whitespace() || super::guard::unseen(c))
        {
            return Err("that is not an e-mail address".into());
        }
        return Ok((space, role, Whom::Email(email)));
    }
    if person.is_empty() {
        return Err("an invitation needs an email or a person".into());
    }
    let (id, name) = board
        .members
        .iter()
        .filter(|m| board.ai_in(&m.space) != AiAccess::Off)
        .find(|m| m.person != board.me.0 && same(&m.name, &person))
        .map(|m| (m.person.clone(), m.name.clone()))
        .ok_or("nobody of that name shares a space with you: invite them by e-mail")?;
    if board
        .members
        .iter()
        .any(|m| m.space == space && m.person == id)
    {
        return Err(format!("{name} is in that space already"));
    }
    Ok((space, role, Whom::Person(id, name)))
}

/// What the person must be asked before `act` runs `action` (`guard`): what would go, or who would come. The same
/// reading of the action as `act`'s own, so what is shown is what is done.
pub fn question(board: &Board, action: &Value) -> Result<Option<Question>, String> {
    let titles = |ids: &[u32]| -> Vec<String> {
        ids.iter()
            .filter_map(|id| board.task(*id))
            .map(|t| title(&t.title))
            .collect()
    };
    // Whole, by id: a task renamed or another in its place is not what was asked about.
    let about = |ids: &[u32]| -> Vec<String> {
        ids.iter()
            .filter_map(|id| board.task(*id))
            .map(|t| format!("T{} {}", t.id, t.title))
            .collect()
    };
    let in_list = |heading: String, list: u32, ids: &[u32]| {
        let name = board.list(list).map(|l| title(&l.name)).unwrap_or_default();
        let mut whole = vec![format!("L{list} {name}")];
        whole.extend(about(ids));
        let mut question = Question::of(heading, &titles(ids), whole);
        question.line = format!("{name}\n{}", question.line).trim_end().to_owned();
        question
    };
    Ok(match action["type"].as_str().unwrap_or_default() {
        "remove_task" => {
            let ids: Vec<u32> = match action["ids"].as_array() {
                Some(ids) => ids
                    .iter()
                    .take(MAX_TASKS)
                    .filter_map(|id| task_of(board, &serde_json::json!({"id": id})).ok())
                    .collect(),
                None => vec![task_of(board, action)?],
            };
            if ids.is_empty() {
                return Err("ids must be [T<n>] of tasks you may delete".into());
            }
            Some(Question::of(
                format!("Delete tasks: {}?", ids.len()),
                &titles(&ids),
                about(&ids),
            ))
        }
        "clear_done" => {
            let list = list_of(board, action.get("list").unwrap_or(&Value::Null))?;
            let ids = done_of(board, list)?;
            (!ids.is_empty())
                .then(|| in_list(format!("Delete done tasks: {}?", ids.len()), list, &ids))
        }
        "remove_list" => {
            let list = deletable(board, action)?;
            let ids: Vec<u32> = board
                .tasks
                .iter()
                .filter(|t| t.list == list)
                .map(|t| t.id)
                .collect();
            Some(in_list(
                format!("Delete the list and its tasks: {}?", ids.len()),
                list,
                &ids,
            ))
        }
        "subtask" if action["remove"] == true => {
            let id = task_of(board, action)?;
            let task = board.task(id).ok_or("no such task")?;
            let step = &task.subtasks[subtask_of(task, subtask_named(action)?)?];
            let mut question = Question::of(
                "Delete a subtask?",
                &[title(&step.title)],
                vec![format!("T{id}"), step.id.clone(), step.title.clone()],
            );
            question.line = format!("{}\n{}", title(&task.title), question.line);
            Some(question)
        }
        "invite" => {
            let (space, role, whom) = invited(board, action)?;
            let (id, name) = match whom {
                Whom::Email(email) => (email.clone(), email),
                Whom::Person(id, name) => (id, name),
            };
            let heading = if role == "viewer" {
                "Invite as a viewer?"
            } else {
                "Invite as an editor?"
            };
            Some(Question {
                title: heading.into(),
                line: format!("{name}\n{}", title(&board.space_name(&space))),
                about: vec![space, role.to_owned(), id],
            })
        }
        _ => None,
    })
}

/// The subtask an action names, as written.
fn subtask_named(action: &Value) -> Result<&Value, String> {
    action
        .get("subtask")
        .or(action.get("number"))
        .filter(|which| !which.is_null())
        .ok_or_else(|| "subtask must be its number from show_task, or its title".into())
}

/// The task an action names (`id` or `task`), if this person may change it.
fn task_of(board: &Board, action: &Value) -> Result<u32, String> {
    let id = number(&action["id"], 'T')
        .or_else(|| number(&action["task"], 'T'))
        .filter(|id| {
            board
                .task(*id)
                .is_some_and(|t| ai_at(board, t.list) != AiAccess::Off)
        })
        .ok_or("id must be a [T<n>] from what Ondaero knows")?;
    if !board.task(id).is_some_and(|t| may_write(board, t.list)) {
        return Err("you may only read that task".into());
    }
    Ok(id)
}

/// A reminder from `remind` ("YYYY-MM-DD HH:MM", "today 18:00", "tomorrow 9:00"; "" or null clears it) and
/// `repeat` (never, daily, weekly, monthly, yearly); `None` when not given.
fn remind_of(
    action: &Value,
    today: Day,
    had: Option<Remind>,
) -> Result<Option<Option<Remind>>, String> {
    let repeat = match action["repeat"].as_str().map(|r| r.trim().to_lowercase()) {
        None => None,
        Some(r) => Some(match r.as_str() {
            "" | "never" | "none" | "no" => Repeat::Never,
            "daily" | "day" | "every day" => Repeat::Daily,
            "weekly" | "week" | "every week" => Repeat::Weekly,
            "monthly" | "month" | "every month" => Repeat::Monthly,
            "yearly" | "year" | "every year" => Repeat::Yearly,
            other => {
                return Err(format!(
                    "repeat \"{other}\": never, daily, weekly, monthly or yearly"
                ));
            }
        }),
    };
    let at = match action.get("remind") {
        None => None,
        Some(Value::Null) => return Ok(Some(None)),
        Some(Value::String(text)) if text.trim().is_empty() => return Ok(Some(None)),
        Some(Value::String(text)) => {
            let text = text.trim().to_lowercase();
            let (day, time) = text.split_once(' ').unwrap_or((text.as_str(), "09:00"));
            let day = match day {
                "today" | "сегодня" => today,
                "tomorrow" | "завтра" => today.add(1),
                other => Day::parse(other).ok_or("remind must be YYYY-MM-DD HH:MM")?,
            };
            let (h, m) = time
                .trim()
                .split_once(':')
                .ok_or("remind must be YYYY-MM-DD HH:MM")?;
            let (h, m): (u32, u32) = (
                h.parse().map_err(|_| "remind must be YYYY-MM-DD HH:MM")?,
                m.parse().map_err(|_| "remind must be YYYY-MM-DD HH:MM")?,
            );
            if h > 23 || m > 59 {
                return Err("remind must be YYYY-MM-DD HH:MM".into());
            }
            Some(At::new(day, h, m))
        }
        Some(_) => return Err("remind must be YYYY-MM-DD HH:MM".into()),
    };
    Ok(match (at, repeat) {
        (Some(at), repeat) => Some(Some(Remind {
            at,
            repeat: repeat.or(had.map(|r| r.repeat)).unwrap_or_default(),
            before: None,
        })),
        // A repeat alone: the reminder there is repeats so.
        (None, Some(repeat)) => {
            let had = had.ok_or("a repeat needs a reminder: give remind too")?;
            Some(Some(Remind {
                repeat,
                before: None,
                ..had
            }))
        }
        (None, None) => None,
    })
}

/// A task's fields as `action` gives them: its list and column, title, note, due date, people, tags, My day,
/// importance and new subtasks. `new`: the task was just added (its list, column and date are set).
fn change(
    board: &mut Board,
    id: u32,
    action: &Value,
    today: Day,
    new_id: &mut dyn FnMut() -> String,
    new: bool,
) -> Result<(), String> {
    if !new {
        if let Some(value) = action.get("list").filter(|v| !v.is_null()) {
            let list = list_of(board, value)?;
            if !may_write(board, list) {
                return Err("you may only read that list".into());
            }
            if board.task(id).map(|t| t.list) != Some(list) && !board.move_to(id, list) {
                return Err(
                    "tasks of this computer and of the hub do not move between each other".into(),
                );
            }
        }
        if let Some(value) = action.get("column").filter(|v| !v.is_null()) {
            let list = board.task(id).ok_or("no such task")?.list;
            let column = column_of(board, list, value)?;
            board.put_in_column(id, column);
        }
        if let Some(due) = due_of(action, today)? {
            board.task_mut(id).ok_or("no such task")?.set_due(due);
        }
        let title = text_of(action, "title");
        if !title.is_empty() {
            board.task_mut(id).ok_or("no such task")?.title = title;
        }
        if let Some(done) = action["done"].as_bool() {
            board.task_mut(id).ok_or("no such task")?.done = done;
        }
    }
    let list = board.task(id).ok_or("no such task")?.list;
    if let Some(wanted) = names(&action["assignees"]) {
        let people = people_of(board, list, &wanted)?;
        board.task_mut(id).ok_or("no such task")?.assignees = people;
    }
    // People added to those it has, or taken off it.
    if let Some(wanted) = names(&action["assign"]) {
        let people = people_of(board, list, &wanted)?;
        let task = board.task_mut(id).ok_or("no such task")?;
        for person in people {
            if !task.assignees.contains(&person) {
                task.assignees.push(person);
            }
        }
    }
    if let Some(wanted) = names(&action["unassign"]) {
        let gone: Vec<String> = board
            .members
            .iter()
            .filter(|m| {
                wanted
                    .iter()
                    .any(|n| (is_me(n) && m.person == board.me.0) || named(m, n))
            })
            .map(|m| m.person.clone())
            .collect();
        board
            .task_mut(id)
            .ok_or("no such task")?
            .assignees
            .retain(|p| !gone.contains(p));
    }
    let had = board.task(id).ok_or("no such task")?.remind;
    if let Some(remind) = remind_of(action, today, had)? {
        board.task_mut(id).ok_or("no such task")?.remind = remind;
    }
    if let Some(my_day) = action["my_day"].as_bool()
        && !new
    {
        if !board.may_plan_my_day(id) {
            return Err("My day of this space is not ready yet".into());
        }
        board.task_mut(id).ok_or("no such task")?.my_day = my_day;
    }
    let task = board.task_mut(id).ok_or("no such task")?;
    if let Some(note) = action["note"].as_str() {
        task.note = note.chars().take(MAX_NOTE).collect();
    }
    // Words added under the note there is.
    let more = text_of(action, "note_append");
    if !more.is_empty() {
        let note = if task.note.trim().is_empty() {
            more
        } else {
            format!("{}\n{more}", task.note.trim_end())
        };
        task.note = note.chars().take(MAX_NOTE).collect();
    }
    if let Some(gone) = names(&action["remove_tags"]) {
        task.tags
            .retain(|t| !gone.iter().any(|g| same(g.trim_start_matches('#'), t)));
    }
    if let Some(more) = names(&action["add_tags"]) {
        for tag in more {
            let tag: String = tag.trim_start_matches('#').chars().take(32).collect();
            if !tag.is_empty() && !task.tags.iter().any(|t| same(t, &tag)) && task.tags.len() < 20 {
                task.tags.push(tag);
            }
        }
    }
    if let Some(tags) = names(&action["tags"]) {
        let mut kept: Vec<String> = Vec::new();
        for tag in tags {
            let tag: String = tag.trim_start_matches('#').chars().take(32).collect();
            if !tag.is_empty() && !kept.contains(&tag) && kept.len() < 20 {
                kept.push(tag);
            }
        }
        // The device tags (`@pc`, `@phone`) stay as they were.
        kept.extend(
            task.tags
                .iter()
                .filter(|t| t.starts_with("ondaero-"))
                .cloned(),
        );
        task.tags = kept;
    }
    if let Some(important) = action["important"].as_bool().or(action["pinned"].as_bool()) {
        task.pinned = important;
    }
    if let Some(subtasks) = names(&action["subtasks"]) {
        for title in subtasks.into_iter().take(MAX_SUBTASKS) {
            if task.subtasks.len() >= 100 {
                break;
            }
            task.subtasks.push(Subtask {
                id: new_id(),
                title: title.chars().take(200).collect(),
                done: false,
            });
        }
    }
    Ok(())
}

/// A board's columns made `wanted`, in that order: those of the same name kept (their tasks with them), new ones
/// added, the others deleted (their tasks to the first column).
fn set_columns(board: &mut Board, list: u32, wanted: &[String]) -> Result<(), String> {
    if !board.columns_editable(list) || board.list(list).is_none_or(|l| l.kind != Kind::Board) {
        return Err("only a shared board's owners and editors change its columns".into());
    }
    let mut wanted: Vec<String> = wanted
        .iter()
        .map(|name| name.trim().chars().take(40).collect::<String>())
        .filter(|name| !name.is_empty())
        .collect();
    wanted.dedup_by(|a, b| same(a, b));
    if wanted.is_empty() || wanted.len() > 12 {
        return Err("a board has 1 to 12 columns".into());
    }
    for name in &wanted {
        let have = board
            .list(list)
            .is_some_and(|l| l.columns.iter().any(|c| same(&c.name, name)));
        if !have && !board.add_column(list, name) {
            return Err(format!("the column \"{name}\" could not be added"));
        }
    }
    while let Some(at) = board.list(list).and_then(|l| {
        l.columns
            .iter()
            .position(|c| !wanted.iter().any(|w| same(w, &c.name)))
    }) {
        board
            .delete_column(list, at)
            .ok_or("a column could not be deleted")?;
    }
    // In the order asked: each task keeps its column, wherever that goes.
    let Some(columns) = board.list(list).map(|l| l.columns.clone()) else {
        return Err("no such list".into());
    };
    let order: Vec<usize> = wanted
        .iter()
        .filter_map(|name| columns.iter().position(|c| same(&c.name, name)))
        .collect();
    if order.iter().enumerate().any(|(to, from)| to != *from) {
        let moved: Vec<_> = order.iter().map(|&from| columns[from].clone()).collect();
        for task in board.tasks.iter_mut().filter(|t| t.list == list) {
            if let Some(to) = order.iter().position(|&from| from == task.column) {
                task.column = to;
            }
        }
        if let Some(l) = board.lists.iter_mut().find(|l| l.id == list) {
            l.columns = moved;
        }
    }
    Ok(())
}

#[cfg(test)]
use crate::planner::{Column, List, Member, Space};

#[cfg(test)]
fn list(id: u32, name: &str, space: &str, kind: Kind, columns: &[&str]) -> List {
    List {
        id,
        name: name.into(),
        icon: "isle-tasks",
        kind,
        depth: 0,
        columns: columns
            .iter()
            .map(|name| Column {
                hub: format!("c-{name}"),
                name: (*name).into(),
            })
            .collect(),
        hub: format!("l{id}"),
        space: space.into(),
        default: id == 101,
        position: None,
    }
}

/// Ana's own space with her Tasks list, and a team space "Ondaero" (she owns it) with a Dev board Bob edits.
/// A planner for tests, here and in `guard`.
#[cfg(test)]
pub fn sample() -> Board {
    let mut board = Board::empty();
    board.me = ("ana".into(), "Ana".into());
    board.online = true;
    board.email_invites = true;
    board.team = crate::planner::TeamCapabilities::of(&serde_json::json!({"team_capabilities":
        {"team": true, "invite_email": true, "list_delete": true, "board_columns": true}}));
    board.spaces = vec![
        Space {
            id: "own".into(),
            name: "Personal".into(),
            role: "owner".into(),
            ai: AiAccess::Write,
        },
        Space {
            id: "team".into(),
            name: "Ondaero".into(),
            role: "owner".into(),
            ai: AiAccess::Write,
        },
    ];
    board.members = vec![
        Member {
            space: "own".into(),
            person: "ana".into(),
            name: "Ana".into(),
            role: "owner".into(),
        },
        Member {
            space: "team".into(),
            person: "ana".into(),
            name: "Ana".into(),
            role: "owner".into(),
        },
        Member {
            space: "team".into(),
            person: "bob".into(),
            name: "Bob Stone".into(),
            role: "editor".into(),
        },
    ];
    board.lists = vec![
        list(101, "Tasks", "own", Kind::Personal, &[]),
        list(102, "Dev", "team", Kind::Board, &["To do", "Doing", "Done"]),
    ];
    board
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TODAY: Day = Day {
        year: 2026,
        month: 12,
        day: 18,
    };

    fn ids() -> impl FnMut() -> String {
        let mut n = 0;
        move || {
            n += 1;
            format!("id{n}")
        }
    }

    /// A clock whose days change at midnight in UTC.
    fn clock(now_ms: i64) -> Clock {
        Clock {
            now_ms,
            day_of: |ms| Some(Day::from_number(ms.div_euclid(86_400_000))),
        }
    }

    fn act_on(board: &mut Board, action: Value) -> Result<String, String> {
        act(board, &action, TODAY, clock(1_000), &mut ids())
    }

    #[test]
    fn structured_answer_reaches_the_team_board_and_rejects_partial_moves() {
        let mut board = sample();
        board.spaces[1].name = "DREAM TEAM".into();
        let mut message = json!({"say":"ok","actions":[
            {"type":"add_task","title":"Report","list":"[L102]","space":"DREAM TEAM","column":"Doing",
             "note":"Draft","due":"tomorrow","assignees":["Bob"],"subtasks":["Check","Send"]},
            {"type":"update_task","id":"T1","note":"Ready"},
            {"type":"move_task","id":"[T1]","list":"L102","column":3}
        ]});
        let schema: Value = serde_json::from_str(&answer_schema()).unwrap();
        let keys = schema["properties"]["actions"]["items"]["anyOf"][1]["properties"]
            .as_object()
            .unwrap();
        for action in message["actions"].as_array_mut().unwrap() {
            let object = action.as_object_mut().unwrap();
            assert!(object.keys().all(|name| keys.contains_key(name)));
            for name in keys.keys() {
                object.entry(name).or_insert(Value::Null);
            }
        }
        let answer = crate::ai::codex::parse_answer(&message.to_string()).unwrap();
        for action in answer.actions {
            act_on(&mut board, action).unwrap();
        }
        assert_eq!(board.tasks.len(), 1);
        let task = board.task(1).unwrap().clone();
        assert_eq!((task.list, task.column), (102, 2));
        assert_eq!(task.assignees, ["bob"]);
        assert_eq!(task.note, "Ready");
        assert_eq!(task.subtasks.len(), 2);
        assert_eq!(task.due.unwrap().day, TODAY.add(1));
        assert!(
            act_on(
                &mut board,
                json!({"type":"add_task","title":"Wrong","space":"DREAM TEAM","list":"L101"})
            )
            .is_err()
        );
        assert_eq!(board.tasks.len(), 1);
        assert!(
            act_on(
                &mut board,
                json!({"type":"move_task","id":1,"list":101,"column":"Missing"})
            )
            .is_err()
        );
        assert_eq!(board.task(1).unwrap(), &task);
    }

    #[test]
    fn a_task_goes_on_a_board_in_a_column_with_people_and_a_date() {
        let mut board = sample();
        let said = act_on(
            &mut board,
            json!({"type": "add_task", "title": "Fix login", "list": "L102",
            "column": "doing", "assignees": ["Bob"], "due": "2026-12-20", "time": "14:30",
            "tags": ["#web", "web"], "important": true, "subtasks": ["Repro", "Patch"]}),
        );
        assert_eq!(said, Ok("added as [T1]".into()));
        let task = board.task(1).unwrap();
        assert_eq!((task.list, task.column), (102, 1));
        assert_eq!(task.assignees, ["bob"]);
        assert_eq!(
            task.due,
            Some(Due {
                day: Day {
                    year: 2026,
                    month: 12,
                    day: 20
                },
                minute: Some(870)
            })
        );
        assert_eq!(task.tags, ["web"]);
        assert!(task.pinned);
        assert_eq!(task.subtasks.len(), 2);
        // No list named: the first of one's own.
        assert_eq!(
            act_on(&mut board, json!({"type": "add_task", "text": "Milk"})),
            Ok("added as [T2]".into())
        );
        assert_eq!(board.task(2).unwrap().list, 101);
    }

    #[test]
    fn wrong_names_are_told_back_and_nothing_is_left_half_made() {
        let mut board = sample();
        let said = act_on(
            &mut board,
            json!({"type": "add_task", "title": "X", "list": 102, "assignees": ["Eve"]}),
        );
        assert!(said.unwrap_err().contains("who can: Ana, Bob Stone"));
        assert!(board.tasks.is_empty());
        let said = act_on(
            &mut board,
            json!({"type": "add_task", "title": "X", "list": "L102", "column": "Later"}),
        );
        assert!(said.unwrap_err().contains("To do, Doing, Done"));
        assert!(
            act_on(
                &mut board,
                json!({"type": "add_task", "title": "X", "list": "Nope"})
            )
            .is_err()
        );
        assert!(
            act_on(
                &mut board,
                json!({"type": "add_task", "title": "X", "due": "20.12"})
            )
            .is_err()
        );
        assert!(board.tasks.is_empty());
    }

    #[test]
    fn a_task_moves_changes_and_closes() {
        let mut board = sample();
        act_on(
            &mut board,
            json!({"type": "add_task", "title": "Fix", "list": "Tasks", "due": "tomorrow"}),
        )
        .unwrap();
        assert_eq!(board.task(1).unwrap().due.unwrap().day, TODAY.add(1));
        act_on(
            &mut board,
            json!({"type": "move_task", "id": "[T1]", "list": "Dev", "column": 3}),
        )
        .unwrap();
        assert_eq!(
            (board.task(1).unwrap().list, board.task(1).unwrap().column),
            (102, 2)
        );
        act_on(
            &mut board,
            json!({"type": "update_task", "task": 1, "title": "Fix login", "due": "",
            "assignees": "me", "note": "See the log"}),
        )
        .unwrap();
        let task = board.task(1).unwrap();
        assert_eq!(
            (task.title.as_str(), task.due, task.note.as_str()),
            ("Fix login", None, "See the log")
        );
        assert_eq!(task.assignees, ["ana"]);
        act_on(&mut board, json!({"type": "done_task", "id": "T1"})).unwrap();
        assert!(board.task(1).unwrap().done);
        act_on(&mut board, json!({"type": "reopen_task", "id": 1})).unwrap();
        assert!(!board.task(1).unwrap().done);
        assert!(act_on(&mut board, json!({"type": "done_task", "id": 9})).is_err());
        act_on(&mut board, json!({"type": "remove_task", "id": 1})).unwrap();
        assert!(board.task(1).is_none());
    }

    #[test]
    fn a_viewer_only_reads() {
        let mut board = sample();
        board.spaces[1].role = "viewer".into();
        assert!(
            act_on(
                &mut board,
                json!({"type": "add_task", "title": "X", "list": "L102"})
            )
            .is_err()
        );
        assert!(
            describe(&board, clock(1_000))
                .contains("[L102] Dev (board, columns: To do | Doing | Done, read only)")
        );
    }

    #[test]
    fn lists_and_columns_are_made_renamed_and_reordered() {
        let mut board = sample();
        let said = act_on(
            &mut board,
            json!({"type": "add_list", "name": "Backlog", "space": "Ondaero",
            "columns": ["Ideas", "Ready"]}),
        );
        assert_eq!(said, Ok("added as [L1]".into()));
        let names = |board: &Board, id| {
            board
                .list(id)
                .unwrap()
                .columns
                .iter()
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&board, 1), ["Ideas", "Ready"]);
        assert_eq!(board.list(1).unwrap().kind, Kind::Board);
        // A card in Doing stays in Doing as the columns move round; Done goes, its cards to the first.
        act_on(
            &mut board,
            json!({"type": "add_task", "title": "A", "list": 102, "column": "Doing"}),
        )
        .unwrap();
        act_on(
            &mut board,
            json!({"type": "update_list", "list": "Dev", "name": "Development",
            "columns": ["Review", "Doing", "To do"]}),
        )
        .unwrap();
        assert_eq!(names(&board, 102), ["Review", "Doing", "To do"]);
        assert_eq!(board.task(2).unwrap().column, 1);
        assert_eq!(board.list(102).unwrap().name, "Development");
        assert!(
            act_on(
                &mut board,
                json!({"type": "update_list", "list": 101, "columns": ["A"]})
            )
            .is_err()
        );
        // A list of one's own space.
        assert_eq!(
            act_on(&mut board, json!({"type": "add_list", "name": "Home"})),
            Ok("added as [L3]".into())
        );
        assert_eq!(board.list(3).unwrap().space, "own");
        assert!(
            act_on(&mut board, json!({"type": "remove_list", "list": 101})).is_err(),
            "the default list stays"
        );
        assert_eq!(
            act_on(
                &mut board,
                json!({"type": "remove_list", "list": "Development"})
            ),
            Ok("[L102] deleted with its 1 tasks".into())
        );
    }

    #[test]
    fn spaces_invitations_and_comments_go_to_the_hub() {
        let mut board = sample();
        act_on(
            &mut board,
            json!({"type": "add_space", "name": "Ondaero dev"}),
        )
        .unwrap();
        act_on(
            &mut board,
            json!({"type": "invite", "space": "Ondaero", "email": "eve@example.com"}),
        )
        .unwrap();
        board.spaces.push(Space {
            id: "other".into(),
            name: "Home".into(),
            role: "owner".into(),
            ai: AiAccess::Write,
        });
        act_on(
            &mut board,
            json!({"type": "invite", "space": "Home", "person": "bob stone", "role": "viewer"}),
        )
        .unwrap();
        assert!(
            act_on(
                &mut board,
                json!({"type": "invite", "space": "Ondaero", "person": "Bob Stone"})
            )
            .is_err()
        );
        assert!(
            act_on(
                &mut board,
                json!({"type": "invite", "space": "Ondaero", "email": "nope"})
            )
            .is_err()
        );
        let ops: Vec<_> = board
            .outbox
            .iter()
            .map(|m| (m["op"].clone(), m["space_id"].clone(), m["role"].clone()))
            .collect();
        assert_eq!(
            ops,
            [
                (json!("space_create"), Value::Null, Value::Null),
                (json!("invite_email"), json!("team"), json!("editor")),
                (json!("invite_create"), json!("other"), json!("viewer")),
            ]
        );
        act_on(&mut board, json!({"type": "add_task", "title": "A"})).unwrap();
        // A comment needs the task on the hub's side; a task only made here is not there yet.
        let _ = act_on(
            &mut board,
            json!({"type": "comment_task", "id": 1, "text": "Done?"}),
        );
        board.online = false;
        assert!(act_on(&mut board, json!({"type": "add_space", "name": "X"})).is_err());
    }

    #[test]
    fn the_ai_is_told_spaces_lists_people_and_open_tasks() {
        let mut board = sample();
        act_on(
            &mut board,
            json!({"type": "add_task", "title": "Fix login", "list": 102, "column": "Doing",
            "assignees": ["Bob"], "due": "2026-12-20", "important": true}),
        )
        .unwrap();
        act_on(
            &mut board,
            json!({"type": "add_task", "title": "Old", "list": 101}),
        )
        .unwrap();
        act_on(&mut board, json!({"type": "done_task", "id": 2})).unwrap();
        let text = describe(&board, clock(1_000));
        assert!(
            text.contains("Space \"Personal\" (your own; you are owner):\n- [L101] Tasks (list)\n"),
            "{text}"
        );
        assert!(text.contains("- [L102] Dev (board, columns: To do | Doing | Done)\n  People: Ana (owner, you), Bob Stone (editor)\n"), "{text}");
        assert!(text.contains("- [T1] Fix login — [L102] Dev / Doing; due 2026-12-20; assigned to Bob Stone; important\n"), "{text}");
        assert!(text.contains("1 done tasks are not shown."), "{text}");
        assert!(!text.contains("Old"));
        assert!(ready(&board));
        assert!(!ready(&Board::empty()));
    }

    #[test]
    fn a_task_for_someone_lands_where_they_see_it() {
        let mut board = sample();
        // Bob is only in the team: no list named, it goes on the team's board, his, with its notes.
        let said = act_on(
            &mut board,
            json!({"type": "add_task", "title": "Review the release", "assignees": ["Bob"],
            "note": "Check the notes\nthen the installer"}),
        );
        assert_eq!(said, Ok("added as [T1]".into()));
        let task = board.task(1).unwrap();
        assert_eq!(
            (task.list, task.assignees.as_slice()),
            (102, ["bob".to_owned()].as_slice())
        );
        assert_eq!(task.note, "Check the notes\nthen the installer");
        // For the team, by its name.
        act_on(
            &mut board,
            json!({"type": "add_task", "title": "Plan", "space": "ondaero"}),
        )
        .unwrap();
        assert_eq!(board.task(2).unwrap().list, 102);
        // For the user alone: their own list.
        act_on(
            &mut board,
            json!({"type": "add_task", "title": "Mine", "assignees": ["me"]}),
        )
        .unwrap();
        assert_eq!(board.task(3).unwrap().list, 101);
        // Someone sharing no list: told to invite them.
        let said = act_on(
            &mut board,
            json!({"type": "add_task", "title": "X", "assignees": ["Zed"]}),
        );
        assert!(said.is_err_and(|why| why.contains("invite")));
    }

    #[test]
    fn tasks_are_found_by_person_date_words_and_done() {
        let mut board = sample();
        for action in [
            json!({"type": "add_task", "title": "Ship it", "list": "L102", "assignees": ["Bob"], "due": "today"}),
            json!({"type": "add_task", "title": "Old bug", "list": "L102", "due": "2026-12-01", "note": "the login page"}),
            json!({"type": "add_task", "title": "Mine", "tags": ["home"]}),
        ] {
            act_on(&mut board, action).unwrap();
        }
        act_on(&mut board, json!({"type": "done_task", "id": "T3"})).unwrap();
        let found = |board: &Board, q: Value| act_on(&mut board.clone(), q).unwrap();
        let bob = found(&board, json!({"type": "find_tasks", "person": "bob"}));
        assert!(bob.starts_with("1 found") && bob.contains("[T1]"), "{bob}");
        let late = found(&board, json!({"type": "find_tasks", "due": "overdue"}));
        assert!(late.contains("[T2]") && !late.contains("[T1]"), "{late}");
        assert!(found(&board, json!({"type": "find_tasks", "query": "login"})).contains("[T2]"));
        // Done ones only when asked for.
        assert_eq!(
            found(&board, json!({"type": "find_tasks", "tag": "home"})),
            "no task matches"
        );
        let done = found(&board, json!({"type": "find_tasks", "done": true}));
        assert!(done.contains("[T3]") && done.contains("; done"), "{done}");
        assert!(
            found(
                &board,
                json!({"type": "find_tasks", "person": "nobody", "done": "any"})
            )
            .contains("[T3]")
        );
        assert!(act_on(&mut board, json!({"type": "find_tasks", "person": "Zed"})).is_err());
    }

    #[test]
    fn what_was_done_on_a_day_and_what_matters_or_is_stuck_is_found() {
        let mut board = sample();
        for title in ["Yesterday's", "Older", "Urgent", "Stuck"] {
            act_on(
                &mut board,
                json!({"type": "add_task", "title": title, "list": "L102", "assignees": ["Bob"], "due": "today"}),
            )
            .unwrap();
        }
        act_on(
            &mut board,
            json!({"type": "done_task", "ids": ["T1", "T2"]}),
        )
        .unwrap();
        let noon = |ahead: i64| (TODAY.add(ahead).number() * 24 + 12) * 3_600_000;
        board.task_mut(1).unwrap().done_at_ms = Some(noon(-1));
        board.task_mut(2).unwrap().done_at_ms = Some(noon(-3));
        for (id, hub, mark) in [
            (
                3,
                "h3",
                json!({"task_id": "h3", "priority": "P0", "agent": {"name": "Claude"}, "until_ms": null}),
            ),
            (4, "h4", json!({"task_id": "h4", "blocked": true})),
        ] {
            board.task_mut(id).unwrap().hub = hub.into();
            board.hub_holder(&mark);
        }
        let found = |q: Value| act_on(&mut board.clone(), q);
        // The day it was done, not the day it was due.
        let done = found(json!({"type": "find_tasks", "done_on": "yesterday"})).unwrap();
        assert!(
            done.starts_with("1 found") && done.contains("[T1]"),
            "{done}"
        );
        assert!(
            done.contains(&format!("; done {}", TODAY.add(-1).key())),
            "{done}"
        );
        let range = format!("{}..{}", TODAY.add(-3).key(), TODAY.key());
        let done = found(json!({"type": "find_tasks", "done_on": range, "person": "Bob"})).unwrap();
        assert!(done.starts_with("2 found"), "{done}");
        assert!(found(json!({"type": "find_tasks", "done_on": "overdue"})).is_err());
        let urgent = found(json!({"type": "find_tasks", "priority": "p0"})).unwrap();
        assert!(
            urgent.starts_with("1 found") && urgent.contains("priority P0"),
            "{urgent}"
        );
        assert!(urgent.contains("AI agent on it: Claude"), "{urgent}");
        assert!(found(json!({"type": "find_tasks", "priority": "high"})).is_err());
        let stuck = found(json!({"type": "find_tasks", "blocked": true})).unwrap();
        assert!(
            stuck.starts_with("1 found") && stuck.contains("; blocked"),
            "{stuck}"
        );
    }

    #[test]
    fn the_team_is_told_person_by_person() {
        let mut board = sample();
        for action in [
            json!({"type": "add_task", "title": "Late one", "list": "L102", "assignees": ["Bob"], "due": "2026-12-01"}),
            json!({"type": "add_task", "title": "Free one", "list": "L102"}),
            json!({"type": "add_task", "title": "Closed one", "list": "L102", "assignees": ["Bob"]}),
            json!({"type": "add_task", "title": "Closed long ago", "list": "L102", "assignees": ["Bob"]}),
            json!({"type": "add_task", "title": "My own", "list": "L101"}),
        ] {
            act_on(&mut board, action).unwrap();
        }
        act_on(
            &mut board,
            json!({"type": "done_task", "ids": ["T3", "T4"]}),
        )
        .unwrap();
        let now = 100 * 86_400_000;
        board.task_mut(3).unwrap().done_at_ms = Some(now - 86_400_000);
        board.task_mut(4).unwrap().done_at_ms = Some(now - 20 * 86_400_000);
        let told = |action: Value| team(&board, &action, TODAY, clock(now));
        // The one shared space needs no name.
        let text = told(json!({})).unwrap();
        assert!(
            text.contains("- Bob Stone (editor): 1 open, 1 overdue, 0 due in 7 days, 1 done"),
            "{text}"
        );
        assert!(text.contains("- Ana (owner, you): 0 open"), "{text}");
        assert!(text.contains("Assigned to nobody (1):\n- [T2]"), "{text}");
        assert!(text.contains("Done lately (1):\n- [T3]"), "{text}");
        assert!(!text.contains("My own"), "{text}");
        assert!(
            told(json!({"space": "Ondaero", "days": 30}))
                .unwrap()
                .contains("Done lately (2)")
        );
        assert!(told(json!({"days": 0})).is_err());
        assert!(told(json!({"space": "Elsewhere"})).is_err());
    }

    #[test]
    fn a_task_s_comments_are_asked_of_the_hub_once() {
        let mut board = sample();
        act_on(
            &mut board,
            json!({"type": "add_task", "title": "Ship", "list": "L102"}),
        )
        .unwrap();
        board.task_mut(1).unwrap().hub = "h1".into();
        let show = json!({"type": "show_task", "id": "T1"});
        assert!(
            act_on(&mut board, show.clone())
                .unwrap()
                .contains("on their way")
        );
        assert_eq!(
            board.outbox.pop(),
            Some(json!({"t": "comments", "task_id": "h1"}))
        );
        board.hub_comments(
            "h1",
            &json!([{"id": "c1", "task_id": "h1", "text": "waiting for the key", "by": "bob",
                "by_name": "Bob Stone", "created_ms": 5, "updated_ms": 5}]),
        );
        let text = act_on(&mut board, show).unwrap();
        assert!(
            text.contains("Bob Stone: waiting for the key") && !text.contains("on their way"),
            "{text}"
        );
        assert!(board.outbox.is_empty());
    }

    #[test]
    fn one_task_is_told_whole_and_its_subtasks_change_one_by_one() {
        let mut board = sample();
        act_on(
            &mut board,
            json!({"type": "add_task", "title": "Release", "list": "L102", "note": "Line one\nLine two",
            "subtasks": ["Build", "Sign", "Upload"], "remind": "2026-12-19 10:30", "repeat": "weekly"}),
        )
        .unwrap();
        let task = board.task(1).unwrap();
        assert_eq!(
            task.remind,
            Some(Remind {
                at: At::new(
                    Day {
                        year: 2026,
                        month: 12,
                        day: 19
                    },
                    10,
                    30
                ),
                repeat: Repeat::Weekly,
                before: None,
            })
        );
        act_on(
            &mut board,
            json!({"type": "subtask", "id": 1, "subtask": 2, "done": true}),
        )
        .unwrap();
        act_on(
            &mut board,
            json!({"type": "subtask", "id": 1, "subtask": "upload", "title": "Publish"}),
        )
        .unwrap();
        act_on(
            &mut board,
            json!({"type": "subtask", "id": 1, "subtask": "build", "remove": true}),
        )
        .unwrap();
        let shown = act_on(&mut board, json!({"type": "show_task", "id": "T1"})).unwrap();
        assert!(shown.contains("Line one\nLine two"), "{shown}");
        assert!(
            shown.contains("1. [x] Sign") && shown.contains("2. [ ] Publish"),
            "{shown}"
        );
        assert!(
            shown.contains("reminder 2026-12-19 10:30 weekly"),
            "{shown}"
        );
        assert!(
            act_on(
                &mut board,
                json!({"type": "subtask", "id": 1, "subtask": 9})
            )
            .is_err()
        );
        // The repeat alone changes the reminder there is; "" clears it.
        act_on(
            &mut board,
            json!({"type": "update_task", "id": 1, "repeat": "daily"}),
        )
        .unwrap();
        assert_eq!(
            board.task(1).unwrap().remind.map(|r| r.repeat),
            Some(Repeat::Daily)
        );
        act_on(
            &mut board,
            json!({"type": "update_task", "id": 1, "remind": ""}),
        )
        .unwrap();
        assert_eq!(board.task(1).unwrap().remind, None);
        assert!(
            act_on(
                &mut board,
                json!({"type": "update_task", "id": 1, "repeat": "weekly"})
            )
            .is_err()
        );
    }

    #[test]
    fn people_tags_and_notes_are_added_to_and_taken_from() {
        let mut board = sample();
        act_on(
            &mut board,
            json!({"type": "add_task", "title": "Docs", "list": "L102", "tags": ["a", "b"], "note": "First"}),
        )
        .unwrap();
        act_on(
            &mut board,
            json!({"type": "update_task", "id": 1, "assign": ["Bob", "me"], "add_tags": ["#c", "A"],
            "remove_tags": ["b"], "note_append": "Second"}),
        )
        .unwrap();
        let task = board.task(1).unwrap();
        assert_eq!(task.assignees, ["bob", "ana"]);
        assert_eq!(task.tags, ["a", "c"]);
        assert_eq!(task.note, "First\nSecond");
        act_on(
            &mut board,
            json!({"type": "update_task", "id": 1, "unassign": ["bob"]}),
        )
        .unwrap();
        assert_eq!(board.task(1).unwrap().assignees, ["ana"]);
    }

    #[test]
    fn several_tasks_at_once_a_copy_and_done_ones_cleared() {
        let mut board = sample();
        for title in ["One", "Two", "Three"] {
            act_on(
                &mut board,
                json!({"type": "add_task", "title": title, "list": "L102", "subtasks": ["x"]}),
            )
            .unwrap();
        }
        let said = act_on(
            &mut board,
            json!({"type": "done_task", "ids": ["T1", 2, "T99"]}),
        )
        .unwrap();
        assert!(
            said.contains("[T1] done") && said.contains("[T2] done") && said.contains("not done"),
            "{said}"
        );
        act_on(
            &mut board,
            json!({"type": "subtask", "id": 3, "subtask": 1, "done": true}),
        )
        .unwrap();
        let copied = act_on(
            &mut board,
            json!({"type": "duplicate_task", "id": 3, "list": "L101"}),
        )
        .unwrap();
        assert_eq!(copied, "copied as [T4]");
        let copy = board.task(4).unwrap();
        assert_eq!(
            (copy.list, copy.title.as_str(), copy.subtasks[0].done),
            (101, "Three", false)
        );
        assert_eq!(
            act_on(&mut board, json!({"type": "clear_done", "list": "Dev"})),
            Ok("2 done tasks deleted".into())
        );
        assert!(board.task(1).is_none() && board.task(3).is_some());
        assert_eq!(
            shown(&board, &json!({"type": "open_list", "list": "Dev"})),
            Ok(Shown::List(102))
        );
        assert_eq!(
            shown(&board, &json!({"type": "open_task", "id": "T3"})),
            Ok(Shown::Task(3))
        );
        let give = |name: &str| json!({"type": "give_task", "id": "T3", "name": name});
        assert_eq!(
            shown(&board, &give("Claude Code")),
            Ok(Shown::Give(3, Some(crate::agents::Agent::Claude)))
        );
        assert_eq!(shown(&board, &give("")), Ok(Shown::Give(3, None)));
        assert!(shown(&board, &give("Gemini")).is_err());
        let before = board.tasks.len();
        assert!(
            act_on(&mut board, give("codex"))
                .unwrap()
                .contains("nothing started")
        );
        assert_eq!(board.tasks.len(), before);
    }

    /// T17: a space closed to AI is in nothing the model reads, and nothing it asks for reaches there.
    #[test]
    fn a_space_closed_to_ai_is_neither_told_nor_touched() {
        let mut board = sample();
        act_on(
            &mut board,
            json!({"type": "add_task", "title": "Payroll secret", "list": "L102"}),
        )
        .unwrap();
        act_on(
            &mut board,
            json!({"type": "add_task", "title": "Milk", "list": "L101"}),
        )
        .unwrap();
        let hidden = |text: &str| {
            ["Payroll", "Dev", "Ondaero\"", "Bob"]
                .iter()
                .all(|word| !text.contains(word))
        };
        assert!(!hidden(&describe(&board, clock(1_000))));
        board.spaces[1].ai = AiAccess::Off;
        let told = describe(&board, clock(1_000));
        assert!(hidden(&told) && told.contains("Milk"), "{told}");
        for action in [
            json!({"type": "find_tasks", "query": "payroll"}),
            json!({"type": "find_tasks", "done": "any"}),
            json!({"type": "find_tasks", "list": "Dev"}),
            json!({"type": "find_tasks", "person": "Bob"}),
            json!({"type": "team_overview", "space": "Ondaero"}),
            json!({"type": "team_overview"}),
            json!({"type": "show_task", "id": "T1"}),
            json!({"type": "open_task", "id": "T1"}),
            json!({"type": "give_task", "id": "T1", "name": "codex"}),
            json!({"type": "open_list", "list": "L102"}),
        ] {
            let said = act_on(&mut board, action.clone()).unwrap_or_else(|why| why);
            assert!(
                !said.contains("Payroll secret") && !said.contains("[T1]"),
                "{action}: {said}"
            );
        }
        let before = format!("{:?}{:?}{:?}", board.tasks, board.lists, board.outbox);
        for action in [
            json!({"type": "duplicate_task", "id": "T1", "list": "L101"}),
            json!({"type": "update_task", "id": "T1", "title": "x"}),
            json!({"type": "move_task", "id": "T1", "list": "L101"}),
            json!({"type": "move_task", "id": "T2", "list": "L102"}),
            json!({"type": "remove_task", "ids": ["T1"]}),
            json!({"type": "comment_task", "id": "T1", "text": "x"}),
            json!({"type": "add_task", "title": "x", "list": "L102"}),
            json!({"type": "add_task", "title": "x", "space": "Ondaero"}),
            json!({"type": "add_list", "name": "x", "space": "Ondaero"}),
            json!({"type": "update_list", "list": "L102", "name": "x"}),
            json!({"type": "remove_list", "list": "L102"}),
            json!({"type": "invite", "space": "Ondaero", "email": "eve@example.com"}),
        ] {
            assert!(act_on(&mut board, action.clone()).is_err(), "{action}");
        }
        assert_eq!(
            format!("{:?}{:?}{:?}", board.tasks, board.lists, board.outbox),
            before
        );
    }

    #[test]
    fn a_space_open_to_ai_for_reading_is_only_read() {
        let mut board = sample();
        act_on(
            &mut board,
            json!({"type": "add_task", "title": "One", "list": "L102"}),
        )
        .unwrap();
        board.spaces[1].ai = AiAccess::Read;
        assert!(describe(&board, clock(1_000)).contains("One"));
        assert!(act_on(&mut board, json!({"type": "show_task", "id": "T1"})).is_ok());
        for action in [
            json!({"type": "done_task", "id": "T1"}),
            json!({"type": "remove_task", "id": "T1"}),
            json!({"type": "add_task", "title": "x", "list": "L102"}),
            json!({"type": "update_list", "list": "L102", "columns": ["A"]}),
            json!({"type": "remove_list", "list": "L102"}),
            json!({"type": "add_list", "name": "x", "space": "Ondaero"}),
            json!({"type": "invite", "space": "Ondaero", "email": "eve@example.com"}),
        ] {
            assert!(act_on(&mut board, action.clone()).is_err(), "{action}");
            assert!(
                question(&board, &action).map_or(true, |q| q.is_none()),
                "{action}"
            );
        }
    }
}
