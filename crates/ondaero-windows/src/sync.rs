// SPDX-License-Identifier: GPL-3.0-or-later

//! Isle Sync's sums (docs/sync-protocol.md), apart from Windows: the WebSocket's frames, the shared timer and tasks
//! as the server says them, and what of the to-do list the other devices have yet to hear.

use std::collections::BTreeMap;

use ondaero_core::pomodoro::{PomodoroConfig, TimerState};
use ondaero_core::todo::TodoList;
use serde_json::{Value, json};

/// A frame of the WebSocket: its kind (text 1, close 8, ping 9, pong 10) and its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub opcode: u8,
    pub payload: Vec<u8>,
}

pub const TEXT: u8 = 1;
pub const CLOSE: u8 = 8;
pub const PING: u8 = 9;
pub const PONG: u8 = 10;

/// A frame from this client: whole (FIN), masked with `mask` as a client's must be.
pub fn frame(opcode: u8, payload: &[u8], mask: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x80 | opcode);
    match payload.len() {
        n if n < 126 => out.push(0x80 | n as u8),
        n if n <= 0xFFFF => {
            out.push(0x80 | 126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(0x80 | 127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(&mask);
    out.extend(
        payload
            .iter()
            .enumerate()
            .map(|(i, byte)| byte ^ mask[i % 4]),
    );
    out
}

/// The first whole frame in `buffer` and the bytes it took; none until it is all in. Fragments are taken as their
/// pieces (the server never splits a message).
pub fn parse(buffer: &[u8]) -> Option<(Frame, usize)> {
    if buffer.len() < 2 {
        return None;
    }
    let opcode = buffer[0] & 0x0F;
    let masked = buffer[1] & 0x80 != 0;
    let (length, mut at) = match buffer[1] & 0x7F {
        126 => (
            u64::from(u16::from_be_bytes(buffer.get(2..4)?.try_into().ok()?)),
            4,
        ),
        127 => (u64::from_be_bytes(buffer.get(2..10)?.try_into().ok()?), 10),
        n => (u64::from(n), 2),
    };
    let mask = if masked {
        let mask: [u8; 4] = buffer.get(at..at + 4)?.try_into().ok()?;
        at += 4;
        Some(mask)
    } else {
        None
    };
    let end = at.checked_add(usize::try_from(length).ok()?)?;
    let mut payload = buffer.get(at..end)?.to_vec();
    if let Some(mask) = mask {
        payload
            .iter_mut()
            .enumerate()
            .for_each(|(i, byte)| *byte ^= mask[i % 4]);
    }
    Some((Frame { opcode, payload }, end))
}

/// Standard base64, for the handshake's key.
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, byte)| n | u32::from(*byte) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A random id as the server's are (a UUID's form).
pub fn new_id(random: u128) -> String {
    let hex = format!("{random:032x}");
    format!(
        "{}-{}-4{}-a{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..]
    )
}

/// The timer as the server sends it (`state`, its config within).
pub fn timer_of(state: &Value) -> Option<(PomodoroConfig, TimerState)> {
    let config = serde_json::from_value(state.get("config")?.clone()).ok()?;
    let mut state: TimerState = serde_json::from_value(state.clone()).ok()?;
    // A phase not running keeps its time left; one running is known by its end.
    if state.running {
        state.remaining_ms = 0;
    }
    Some((config, state))
}

/// The timer told whole (`{"t":"timer","action":"set"}`), as the server keeps it.
pub fn timer_message(config: &PomodoroConfig, state: &TimerState) -> Value {
    let mut args = serde_json::to_value(state).unwrap_or_else(|_| json!({}));
    args["config"] = serde_json::to_value(config).unwrap_or_else(|_| json!({}));
    json!({"t": "timer", "action": "set", "args": args})
}

/// What tells two timers apart: the time left of one running is its end, however late it is read.
pub fn timer_key(config: &PomodoroConfig, state: &TimerState) -> String {
    let left = if state.running { 0 } else { state.remaining_ms };
    format!(
        "{:?}|{:?}|{:?}|{left}|{}|{}|{config:?}",
        state.phase,
        state.ends_at_ms,
        state.started_at_ms,
        state.duration_ms,
        state.completed_sessions
    )
}

/// A task as the server sends it: what this computer's list holds of it, and the server's whole word, so that
/// a change made here carries the fields this computer has no place for (a due date, notes, My day…).
#[derive(Debug, Clone, PartialEq)]
pub struct SharedTask {
    pub id: String,
    pub title: String,
    pub done: bool,
    pub done_at_ms: Option<i64>,
    pub updated_ms: i64,
    pub raw: Value,
}

pub fn task_of(task: &Value) -> Option<SharedTask> {
    Some(SharedTask {
        id: task.get("id")?.as_str()?.to_owned(),
        title: task
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        done: task.get("done").and_then(Value::as_bool).unwrap_or(false),
        done_at_ms: task.get("done_at_ms").and_then(Value::as_i64),
        updated_ms: task.get("updated_ms").and_then(Value::as_i64).unwrap_or(0),
        raw: task.clone(),
    })
}

/// A task as the server last had it, by this computer's knowledge.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct KnownTask {
    pub title: String,
    pub done: bool,
    #[serde(default)]
    pub updated_ms: i64,
    /// The server's task as it came (or as last put from here).
    #[serde(default)]
    pub raw: Value,
}

/// The tasks as the server last had them, by shared id: kept in a file, so that a change made here while the
/// line was down is still told once it is back, and not taken for the server's.
pub type Known = BTreeMap<String, KnownTask>;

fn known_of(task: &SharedTask) -> KnownTask {
    KnownTask {
        title: task.title.clone(),
        done: task.done,
        updated_ms: task.updated_ms,
        raw: task.raw.clone(),
    }
}

/// A tick this old is no longer waited with for the line: the list lets go of it, told or not.
const TICK_KEPT_MS: i64 = 30 * 24 * 3_600_000;

fn done_before(done: bool, done_at_ms: Option<i64>, day_start: i64) -> bool {
    done && done_at_ms.is_none_or(|at| at < day_start)
}

/// The tasks ticked off before `day_start` leave this computer's list, and only it: they are forgotten in `known`
/// too, so `task_changes` does not take them for deleted and delete them for everyone. One whose tick the server
/// has not heard of yet stays until it has. Whether the list changed.
pub fn drop_done_before(list: &mut TodoList, known: &mut Known, day_start: i64) -> bool {
    let old: Vec<u64> = list
        .items()
        .iter()
        .filter(|item| done_before(item.done, item.done_at_ms, day_start))
        .filter(|item| {
            let told = list
                .shared_id(item.id)
                .and_then(|id| known.get(id))
                .is_none_or(|was| was.done && was.title == item.title);
            told || done_before(true, item.done_at_ms, day_start - TICK_KEPT_MS)
        })
        .map(|item| item.id)
        .collect();
    for id in &old {
        if let Some(shared) = list.shared_id(*id) {
            known.remove(shared);
        }
        list.remove(*id);
    }
    // Those an older version dropped while the line was down: still known, and not to be deleted either.
    known.retain(|id, was| {
        let at = was.raw.get("done_at_ms").and_then(Value::as_i64);
        list.local_id(id).is_some() || !done_before(was.done, at, day_start)
    });
    !old.is_empty()
}

/// The server's tasks taken into `list`; with `whole` (all of them, as one connects) those shared before and gone
/// there deleted here too. Whether the list changed. `known` is what the server now has.
///
/// With `whole`, a task the server has not changed since this computer last heard of it does not overwrite a
/// change made here meanwhile (ticked, renamed or deleted while away): that change is still to be told.
///
/// One done before `day_start` and not in the list is left out of it (see `drop_done_before`).
pub fn take_tasks(
    list: &mut TodoList,
    tasks: &[SharedTask],
    whole: bool,
    known: &mut Known,
    day_start: i64,
) -> bool {
    let before = format!("{:?}", list.items());
    for task in tasks {
        if done_before(task.done, task.done_at_ms, day_start) && list.local_id(&task.id).is_none() {
            known.remove(&task.id);
            continue;
        }
        if whole
            && let Some(was) = known.get(&task.id)
            && task.updated_ms <= was.updated_ms
        {
            let here = list
                .local_id(&task.id)
                .and_then(|id| list.items().iter().find(|item| item.id == id));
            let changed_here = match here {
                None => true,
                Some(item) => item.title != was.title || item.done != was.done,
            };
            if changed_here {
                continue;
            }
        }
        list.take_shared(&task.id, &task.title, task.done, task.done_at_ms);
        known.insert(task.id.clone(), known_of(task));
    }
    if whole {
        let there: Vec<&str> = tasks.iter().map(|task| task.id.as_str()).collect();
        let gone: Vec<u64> = list
            .items()
            .iter()
            .filter(|item| {
                list.shared_id(item.id)
                    .is_some_and(|id| !there.contains(&id))
            })
            .map(|item| item.id)
            .collect();
        for id in gone {
            list.remove(id);
        }
        known.retain(|id, _| there.contains(&id.as_str()));
    }
    format!("{:?}", list.items()) != before
}

/// A task deleted on another device, deleted here; whether it was here.
pub fn drop_task(list: &mut TodoList, shared_id: &str, known: &mut Known) -> bool {
    known.remove(shared_id);
    list.local_id(shared_id).is_some_and(|id| list.remove(id))
}

/// What the other devices have yet to hear of `list`: its new tasks shared (`new_id` names each), the changed ones
/// put, the deleted ones deleted; `known` brought up to date. Times are the server's (`now`).
///
/// A changed task is put as the server last had it, with only its title and whether done changed: the fields
/// this computer does not show go back as they were, not cleared.
pub fn task_changes(
    list: &mut TodoList,
    known: &mut Known,
    now: i64,
    mut new_id: impl FnMut() -> String,
) -> Vec<Value> {
    let mut out = Vec::new();
    let items: Vec<_> = list.items().to_vec();
    let mut here = Vec::new();
    for item in items {
        let id = match list.shared_id(item.id) {
            Some(id) => id.to_owned(),
            None => {
                let id = new_id();
                list.share(item.id, &id);
                id
            }
        };
        here.push(id.clone());
        let was = known.get(&id).cloned();
        if was
            .as_ref()
            .is_some_and(|was| was.title == item.title && was.done == item.done)
        {
            continue;
        }
        let updated = was.as_ref().map_or(now, |was| now.max(was.updated_ms + 1));
        let mut task = match was.as_ref().map(|was| &was.raw) {
            Some(Value::Object(raw)) => raw.clone(),
            _ => serde_json::Map::new(),
        };
        task.insert("id".into(), json!(id));
        task.insert("title".into(), json!(item.title));
        task.insert("done".into(), json!(item.done));
        task.insert("done_at_ms".into(), json!(item.done_at_ms));
        task.entry("created_ms").or_insert(json!(now));
        task.insert("updated_ms".into(), json!(updated));
        let task = Value::Object(task);
        known.insert(
            id.clone(),
            KnownTask {
                title: item.title.clone(),
                done: item.done,
                updated_ms: updated,
                raw: task.clone(),
            },
        );
        out.push(json!({"t": "task", "op": "put", "task": task}));
    }
    let gone: Vec<(String, i64)> = known
        .iter()
        .filter(|(id, _)| !here.contains(id))
        .map(|(id, was)| (id.clone(), now.max(was.updated_ms + 1)))
        .collect();
    for (id, updated) in gone {
        known.remove(&id);
        out.push(json!({"t": "task", "op": "delete", "id": id, "updated_ms": updated}));
    }
    out
}

/// Where a song from another device is: playing, its title, artist, player, and the moment it was so.
#[derive(Debug, Clone, PartialEq)]
pub struct Remote {
    pub title: String,
    pub artist: String,
    pub app: String,
    pub playing: bool,
    pub position_ms: f64,
    pub length_ms: f64,
    /// The server's time it was read at.
    pub at_ms: i64,
}

pub fn media_of(data: &Value) -> Option<Remote> {
    let title = data.get("title")?.as_str()?.trim().to_owned();
    if title.is_empty() {
        return None;
    }
    Some(Remote {
        title,
        artist: data
            .get("artist")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        app: data
            .get("app")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        playing: data
            .get("playing")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        position_ms: data
            .get("position_ms")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        length_ms: data
            .get("duration_ms")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        at_ms: data.get("at_ms").and_then(Value::as_i64).unwrap_or(0),
    })
}

/// The song from another device the island shows when this computer plays nothing: the one playing told last.
pub fn remote_on_show<'a>(
    media: &'a BTreeMap<String, Remote>,
    me: &str,
) -> Option<(&'a str, &'a Remote)> {
    media
        .iter()
        .filter(|(device, _)| device.as_str() != me)
        .max_by_key(|(_, remote)| (remote.playing, remote.at_ms))
        .map(|(device, remote)| (device.as_str(), remote))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ondaero_core::pomodoro::Pomodoro;

    #[test]
    fn frames_go_out_masked_and_come_back() {
        let out = frame(TEXT, b"hello", [1, 2, 3, 4]);
        let (back, used) = parse(&out).unwrap();
        assert_eq!(used, out.len());
        assert_eq!(
            back,
            Frame {
                opcode: TEXT,
                payload: b"hello".to_vec()
            }
        );
        let long = vec![b'x'; 300];
        let (back, _) = parse(&frame(TEXT, &long, [9, 9, 9, 9])).unwrap();
        assert_eq!(back.payload, long);
        // Not all in yet.
        assert!(parse(&out[..out.len() - 1]).is_none());
        // The server's, unmasked.
        assert_eq!(parse(&[0x89, 0]).unwrap().0.opcode, PING);
    }

    #[test]
    fn base64_as_the_standard_has_it() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(&[0u8; 16]), "AAAAAAAAAAAAAAAAAAAAAA==");
    }

    #[test]
    fn timer_goes_and_comes_whole() {
        let mut timer = Pomodoro::new(PomodoroConfig {
            focus_minutes: 50,
            ..PomodoroConfig::default()
        });
        timer.start(1_000);
        let sent = timer_message(timer.config(), &timer.state());
        let mut state = sent["args"].clone();
        // The server adds the time left as it reads it.
        state["remaining_ms"] = json!(123);
        let (config, back) = timer_of(&state).unwrap();
        assert_eq!(
            timer_key(&config, &back),
            timer_key(timer.config(), &timer.state())
        );
    }

    #[test]
    fn tasks_shared_both_ways() {
        let mut list = TodoList::default();
        let mut known = Known::new();
        list.add("Milk");
        let mut n = 0;
        let out = task_changes(&mut list, &mut known, 10, || {
            n += 1;
            format!("id-{n}")
        });
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["task"]["id"], "id-1");
        // Nothing new: nothing said.
        assert!(task_changes(&mut list, &mut known, 11, || unreachable!()).is_empty());
        // Another device's task comes, and Milk is deleted there while away.
        let theirs = shared("x", "Bread", false, 5);
        assert!(take_tasks(&mut list, &[theirs], true, &mut known, 0));
        assert_eq!(list.items().len(), 1);
        assert!(task_changes(&mut list, &mut known, 12, || unreachable!()).is_empty());
        // Ticked off here: put; deleted here: deleted.
        let id = list.items()[0].id;
        list.set_done(id, true, 13);
        let out = task_changes(&mut list, &mut known, 13, || unreachable!());
        assert_eq!(out[0]["task"]["done"], true);
        list.remove(id);
        let out = task_changes(&mut list, &mut known, 14, || unreachable!());
        assert_eq!(out[0]["op"], "delete");
        assert_eq!(out[0]["id"], "x");
    }

    fn shared(id: &str, title: &str, done: bool, updated_ms: i64) -> SharedTask {
        task_of(&json!({
            "id": id, "title": title, "done": done, "created_ms": 1, "updated_ms": updated_ms,
            "due_ms": 99_000, "note": "from the phone",
        }))
        .unwrap()
    }

    /// The list as it is after the line came up with `tasks` (shared here before).
    fn welcomed(tasks: &[SharedTask]) -> (TodoList, Known) {
        let mut list = TodoList::default();
        let mut known = Known::new();
        take_tasks(&mut list, tasks, true, &mut known, 0);
        (list, known)
    }

    #[test]
    fn a_change_here_keeps_the_fields_this_computer_does_not_show() {
        let (mut list, mut known) = welcomed(&[shared("x", "Report", false, 5)]);
        let id = list.items()[0].id;
        list.set_done(id, true, 50);
        let out = task_changes(&mut list, &mut known, 40, || unreachable!());
        let task = &out[0]["task"];
        assert_eq!(task["done"], true);
        assert_eq!(task["due_ms"], 99_000);
        assert_eq!(task["note"], "from the phone");
        assert_eq!(task["created_ms"], 1);
        assert_eq!(task["updated_ms"], 40);
    }

    #[test]
    fn ticked_off_while_away_is_told_when_back() {
        let (mut list, mut known) = welcomed(&[shared("x", "Report", false, 5)]);
        let id = list.items()[0].id;
        // The line is down: ticked here, nothing told.
        list.set_done(id, true, 50);
        // Back: the server's task is as it was, so this computer's tick stands and is told.
        take_tasks(
            &mut list,
            &[shared("x", "Report", false, 5)],
            true,
            &mut known,
            0,
        );
        assert!(list.items()[0].done);
        let out = task_changes(&mut list, &mut known, 60, || unreachable!());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["task"]["done"], true);
    }

    #[test]
    fn deleted_while_away_stays_deleted() {
        let (mut list, mut known) = welcomed(&[shared("x", "Report", false, 5)]);
        list.remove(list.items()[0].id);
        take_tasks(
            &mut list,
            &[shared("x", "Report", false, 5)],
            true,
            &mut known,
            0,
        );
        assert!(list.items().is_empty());
        let out = task_changes(&mut list, &mut known, 60, || unreachable!());
        assert_eq!(out[0]["op"], "delete");
        assert_eq!(out[0]["id"], "x");
    }

    const DAY: i64 = 24 * 3_600_000;

    fn done_at(id: &str, at: i64) -> SharedTask {
        task_of(&json!({"id": id, "title": id, "done": true, "done_at_ms": at, "created_ms": 1, "updated_ms": at}))
            .unwrap()
    }

    #[test]
    fn yesterdays_done_tasks_leave_this_list_and_nobody_elses() {
        let there = [done_at("old", DAY - 5), done_at("new", DAY + 5)];
        let (mut list, mut known) = welcomed(&there);
        assert!(drop_done_before(&mut list, &mut known, DAY));
        assert_eq!(list.items().len(), 1);
        assert_eq!(list.items()[0].title, "new");
        // Nothing is deleted for the others, and the server's copy does not bring it back here.
        assert!(task_changes(&mut list, &mut known, DAY + 6, || unreachable!()).is_empty());
        take_tasks(&mut list, &there, true, &mut known, DAY);
        take_tasks(&mut list, &there[..1], false, &mut known, DAY);
        assert_eq!(list.items().len(), 1);
        assert!(task_changes(&mut list, &mut known, DAY + 7, || unreachable!()).is_empty());
        // Deleted by hand it is still deleted, done or not.
        list.remove(list.items()[0].id);
        let out = task_changes(&mut list, &mut known, DAY + 8, || unreachable!());
        assert_eq!(out.len(), 1);
        assert_eq!(
            (&out[0]["op"], &out[0]["id"]),
            (&json!("delete"), &json!("new"))
        );
    }

    #[test]
    fn a_tick_not_told_yet_waits_for_the_line() {
        let there = shared("x", "Report", false, 5);
        let (mut list, mut known) = welcomed(std::slice::from_ref(&there));
        list.set_done(list.items()[0].id, true, DAY - 5);
        assert!(!drop_done_before(&mut list, &mut known, DAY));
        take_tasks(&mut list, &[there], true, &mut known, DAY);
        let out = task_changes(&mut list, &mut known, DAY + 1, || unreachable!());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["task"]["done_at_ms"], DAY - 5);
        assert!(drop_done_before(&mut list, &mut known, DAY));
        assert!(task_changes(&mut list, &mut known, DAY + 2, || unreachable!()).is_empty());
        // Never told (the computer left the hub): not kept for ever.
        let (mut list, mut known) = welcomed(&[shared("x", "Report", false, 5)]);
        list.set_done(list.items()[0].id, true, DAY);
        assert!(drop_done_before(&mut list, &mut known, 40 * DAY));
    }

    #[test]
    fn what_an_older_version_dropped_is_not_deleted_after_the_update() {
        let (_, mut known) = welcomed(&[done_at("old", DAY - 5), shared("open", "Open", false, 5)]);
        let mut list = TodoList::default();
        drop_done_before(&mut list, &mut known, DAY);
        let out = task_changes(&mut list, &mut known, DAY + 1, || unreachable!());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["id"], "open");
    }

    #[test]
    fn a_newer_change_there_wins() {
        let (mut list, mut known) = welcomed(&[shared("x", "Report", false, 5)]);
        let id = list.items()[0].id;
        list.rename(id, "Report (here)");
        take_tasks(
            &mut list,
            &[shared("x", "Report (phone)", false, 9)],
            true,
            &mut known,
            0,
        );
        assert_eq!(list.items()[0].title, "Report (phone)");
        assert!(task_changes(&mut list, &mut known, 60, || unreachable!()).is_empty());
    }

    #[test]
    fn what_is_known_survives_a_restart() {
        let (_, known) = welcomed(&[shared("x", "Report", false, 5)]);
        let text = serde_json::to_string(&known).unwrap();
        let back: Known = serde_json::from_str(&text).unwrap();
        assert_eq!(back, known);
    }

    #[test]
    fn the_song_on_show_is_the_one_playing() {
        let song = |playing, at_ms| Remote {
            title: "t".into(),
            artist: String::new(),
            app: String::new(),
            playing,
            position_ms: 0.0,
            length_ms: 0.0,
            at_ms,
        };
        let mut media = BTreeMap::new();
        media.insert("phone".to_owned(), song(true, 1));
        media.insert("laptop".to_owned(), song(false, 5));
        media.insert("me".to_owned(), song(true, 9));
        assert_eq!(remote_on_show(&media, "me").unwrap().0, "phone");
        assert!(media_of(&json!({"title": " "})).is_none());
    }
}
