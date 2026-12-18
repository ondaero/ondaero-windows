// SPDX-License-Identifier: GPL-3.0-or-later
//! The assistant and the Tasks window's planner: what of the spaces, lists, boards, people and tasks the AI is told
//! (`describe`), and the actions it takes on them (`act`), with this person's own rights, through the planner, so
//! the hub hears of them as of any change made in the window (`Board::changes`, `outbox`).
use serde_json::Value;

use crate::calendar::Day;
use crate::planner::{Board, Due, Kind, Subtask};

/// The actions on tasks the assistant may list. `add_task`, `done_task` and `remove_task` are the island's to-do
/// list's while the planner has no list to write to.
pub const KINDS: [&str; 12] = [
    "add_task",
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

/// At most this many open tasks are told; the rest are counted.
const MAX_TASKS: usize = 200;
/// At most this many subtasks one action adds.
const MAX_SUBTASKS: usize = 50;
/// The longest note the assistant writes on a task (the hub's).
const MAX_NOTE: usize = 60_000;

/// Whether the planner has a list this person may write to: then tasks are its, not the island's to-do list's.
pub fn ready(board: &Board) -> bool {
    board.lists.iter().any(|list| board.writable(list.id))
}

/// What the AI is told of the planner: each space with its lists (a board's columns), its people, and the open
/// tasks with where they are, when they are due and who has them.
pub fn describe(board: &Board) -> String {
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
            let name = if list.space == crate::planner::LOCAL_SPACE {
                "This computer".to_owned()
            } else {
                board.space_name(&list.space)
            };
            spaces.push((list.space.clone(), name, board.role(&list.space).to_owned()));
        }
    }
    let own = board.own_space();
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
            let read_only = if board.writable(list.id) {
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
        text.push_str(&line);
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
        && board.list(id).is_some()
    {
        return Ok(id);
    }
    let name = value.as_str().unwrap_or_default();
    let found: Vec<u32> = board
        .lists
        .iter()
        .filter(|l| same(&l.name, name))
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
            .ok_or_else(|| "there is no space of your own here".to_owned());
    }
    let found: Vec<&str> = board
        .spaces
        .iter()
        .filter(|s| s.id == wanted || same(&s.name, wanted))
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
            .filter(|l| l.space == space && board.writable(l.id))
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
        return board
            .first_list()
            .ok_or_else(|| "there is no list you may add to".to_owned());
    }
    let own = board.own_space();
    board
        .lists
        .iter()
        .filter(|l| board.writable(l.id))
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
    now_ms: i64,
    new_id: &mut dyn FnMut() -> String,
) -> Result<String, String> {
    match action["type"].as_str().unwrap_or_default() {
        "add_task" => {
            let title = [text_of(action, "title"), text_of(action, "text")]
                .into_iter()
                .find(|t| !t.is_empty())
                .ok_or("a task needs a title")?;
            let list = match action.get("list") {
                Some(value) if !value.is_null() => list_of(board, value)?,
                _ => default_list(board, action)?,
            };
            if !board.writable(list) {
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
            change(board, id, action, today, new_id, false)?;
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
                .comment(id, &words, now_ms, new_id())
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
            let id = if Some(&space) == board.own_space().as_ref() {
                board.add_list(&name)
            } else {
                let anchor = board
                    .lists
                    .iter()
                    .find(|l| l.space == space && l.kind == Kind::Board && board.writable(l.id))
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
            let id = list_of(board, &action["list"])?;
            let gone = board
                .delete_list(id, now_ms)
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
            if !board.teams() {
                return Err("invitations need a hub with teams, connected now".into());
            }
            let space = space_of(board, &action["space"])?;
            if board.role(&space) != "owner" {
                return Err("only the space's owner may invite".into());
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
                if name.is_empty()
                    || !domain.contains('.')
                    || email.chars().any(char::is_whitespace)
                {
                    return Err("that is not an e-mail address".into());
                }
                board
                    .outbox
                    .push(serde_json::json!({"t": "team", "op": "invite_email",
                    "request_id": new_id(), "space_id": space, "email": email, "role": role}));
                Ok(format!("an invitation goes to {email}"))
            } else if !person.is_empty() {
                let found: Vec<(String, String)> = board
                    .members
                    .iter()
                    .filter(|m| m.person != board.me.0 && same(&m.name, &person))
                    .map(|m| (m.person.clone(), m.name.clone()))
                    .collect();
                let (id, name) = found
                    .first()
                    .cloned()
                    .ok_or("nobody of that name shares a space with you: invite them by e-mail")?;
                if board
                    .members
                    .iter()
                    .any(|m| m.space == space && m.person == id)
                {
                    return Err(format!("{name} is in that space already"));
                }
                board
                    .outbox
                    .push(serde_json::json!({"t": "team", "op": "invite_create",
                    "request_id": new_id(), "space_id": space, "person_id": id, "role": role}));
                Ok(format!("{name} is invited"))
            } else {
                Err("an invitation needs an email or a person".into())
            }
        }
        other => Err(format!("{other} is not an action on tasks")),
    }
}

/// The task an action names (`id` or `task`), if this person may change it.
fn task_of(board: &Board, action: &Value) -> Result<u32, String> {
    let id = number(&action["id"], 'T')
        .or_else(|| number(&action["task"], 'T'))
        .filter(|id| board.task(*id).is_some())
        .ok_or("id must be a [T<n>] from what Ondaero knows")?;
    if !board.task_writable(id) {
        return Err("you may only read that task".into());
    }
    Ok(id)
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
            if !board.writable(list) {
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
            board.task_mut(id).ok_or("no such task")?.column = column;
        }
        if let Some(due) = due_of(action, today)? {
            board.task_mut(id).ok_or("no such task")?.due = due;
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
    if !board.columns_editable(list) {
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
mod tests {
    use super::*;
    use crate::planner::{Column, List, Member, Space};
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
        }
    }

    /// Ana's own space with her Tasks list, and a team space "Ondaero" (she owns it) with a Dev board Bob edits.
    fn board() -> Board {
        let mut board = Board::empty();
        board.me = ("ana".into(), "Ana".into());
        board.online = true;
        board.email_invites = true;
        board.team = crate::planner::TeamCapabilities::of(&json!({"team_capabilities":
            {"team": true, "invite_email": true, "list_delete": true, "board_columns": true}}));
        board.spaces = vec![
            Space {
                id: "own".into(),
                name: "Personal".into(),
                role: "owner".into(),
            },
            Space {
                id: "team".into(),
                name: "Ondaero".into(),
                role: "owner".into(),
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

    fn act_on(board: &mut Board, action: Value) -> Result<String, String> {
        act(board, &action, TODAY, 1_000, &mut ids())
    }

    #[test]
    fn a_task_goes_on_a_board_in_a_column_with_people_and_a_date() {
        let mut board = board();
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
        let mut board = board();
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
        let mut board = board();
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
        let mut board = board();
        board.spaces[1].role = "viewer".into();
        assert!(
            act_on(
                &mut board,
                json!({"type": "add_task", "title": "X", "list": "L102"})
            )
            .is_err()
        );
        assert!(
            describe(&board)
                .contains("[L102] Dev (board, columns: To do | Doing | Done, read only)")
        );
    }

    #[test]
    fn lists_and_columns_are_made_renamed_and_reordered() {
        let mut board = board();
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
        let mut board = board();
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
        let mut board = board();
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
        let text = describe(&board);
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
        let mut board = board();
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
}
