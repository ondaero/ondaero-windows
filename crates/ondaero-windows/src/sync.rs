// SPDX-License-Identifier: GPL-3.0-or-later

//! Isle Sync's sums (docs/sync-protocol.md), apart from Windows: the WebSocket's frames, the shared timer and tasks
//! as the server says them, and what of the to-do list the other devices have yet to hear.

use std::collections::BTreeMap;
use std::time::Instant;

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

/// A task as the server sends it: what this computer's list holds of it, and the server's whole word.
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
    /// The server's task as it came.
    #[serde(default)]
    pub raw: Value,
}

/// The tasks as the server last said it has them, by shared id: kept in a file, so that a change made here while the
/// line was down (or as it dropped) is still told once it is back, and not taken for the server's.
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

/// What was sent of a task and the server has not answered yet: it answers a change it took with the task as it then
/// is, and says nothing of one it did not take, or that the line lost. Forgotten as the line drops: `known` still
/// says what the server had, so it is told again.
#[derive(Debug, Clone, PartialEq)]
pub struct SentTask {
    title: String,
    done: bool,
    /// Its delete was sent.
    gone: bool,
    updated_ms: i64,
}

pub type SentTasks = BTreeMap<String, SentTask>;

impl SentTask {
    /// Whether `task`, as the server says it, has this change in it (or a newer one).
    fn taken(&self, task: &SharedTask) -> bool {
        task.updated_ms >= self.updated_ms
            || !self.gone && task.title == self.title && task.done == self.done
    }
}

/// The tasks ticked off before `day_start` leave this computer's list, and only it: they are forgotten in `known`
/// too, so `task_changes` does not take them for deleted and delete them for everyone. One whose tick the server
/// has not heard of yet stays until it has. Whether the list changed.
pub fn drop_done_before(
    list: &mut TodoList,
    known: &mut Known,
    sent: &mut SentTasks,
    day_start: i64,
) -> bool {
    let old: Vec<u64> = list
        .items()
        .iter()
        .filter(|item| done_before(item.done, item.done_at_ms, day_start))
        .filter(|item| {
            let told = list.shared_id(item.id).is_none_or(|id| {
                known
                    .get(id)
                    .is_some_and(|was| was.done && was.title == item.title)
            });
            told || done_before(true, item.done_at_ms, day_start - TICK_KEPT_MS)
        })
        .map(|item| item.id)
        .collect();
    for id in &old {
        if let Some(shared) = list.shared_id(*id) {
            known.remove(shared);
            sent.remove(shared);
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
/// With `whole`, what was changed here and not there since this computer last heard of the task stands (its title,
/// whether it is done, that it is deleted): it is still to be told. So does a task the server never said it has.
/// Else a word older than a change on its way (`sent`) does not undo it.
///
/// One done before `day_start` and not in the list is left out of it (see `drop_done_before`).
pub fn take_tasks(
    list: &mut TodoList,
    tasks: &[SharedTask],
    whole: bool,
    known: &mut Known,
    sent: &mut SentTasks,
    day_start: i64,
) -> bool {
    let before = format!("{:?}", list.items());
    if whole {
        sent.clear();
    }
    for task in tasks {
        if done_before(task.done, task.done_at_ms, day_start) && list.local_id(&task.id).is_none() {
            known.remove(&task.id);
            sent.remove(&task.id);
            continue;
        }
        if let Some(change) = sent.get(&task.id) {
            if !change.taken(task) {
                known.insert(task.id.clone(), known_of(task));
                continue;
            }
            sent.remove(&task.id);
        }
        let (mut title, mut done, mut done_at_ms) = (&task.title, task.done, task.done_at_ms);
        let here = list
            .local_id(&task.id)
            .and_then(|id| list.items().iter().find(|item| item.id == id))
            .cloned();
        if whole && let Some(was) = known.get(&task.id) {
            match &here {
                None if task.updated_ms <= was.updated_ms => continue,
                None => {}
                Some(item) => {
                    if task.title == was.title {
                        title = &item.title;
                    }
                    if task.done == was.done && item.done != was.done {
                        (done, done_at_ms) = (item.done, item.done_at_ms);
                    }
                }
            }
        }
        list.take_shared(&task.id, title, done, done_at_ms);
        known.insert(task.id.clone(), known_of(task));
    }
    if whole {
        let there: Vec<&str> = tasks.iter().map(|task| task.id.as_str()).collect();
        let gone: Vec<u64> = list
            .items()
            .iter()
            .filter(|item| {
                list.shared_id(item.id)
                    .is_some_and(|id| !there.contains(&id) && known.contains_key(id))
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
pub fn drop_task(
    list: &mut TodoList,
    shared_id: &str,
    known: &mut Known,
    sent: &mut SentTasks,
) -> bool {
    known.remove(shared_id);
    sent.remove(shared_id);
    list.local_id(shared_id).is_some_and(|id| list.remove(id))
}

/// What the other devices have yet to hear of `list`: its new tasks shared (`new_id` names each), the changed ones
/// put, the deleted ones deleted; each once (`sent`), until the server says it has it (`take_tasks`, `drop_task`).
/// Times are the server's (`now`).
///
/// A changed task is put with only what this computer shows of it: the server keeps the rest as it is.
pub fn task_changes(
    list: &mut TodoList,
    known: &Known,
    sent: &mut SentTasks,
    now: i64,
    mut new_id: impl FnMut() -> String,
) -> Vec<Value> {
    let mut out = Vec::new();
    let items: Vec<_> = list.items().to_vec();
    let mut here = Vec::new();
    // Later than what the server has, and than what is on its way there.
    let later = |id: &str, sent: &SentTasks| {
        let was = known.get(id).map(|was| was.updated_ms);
        let last = was.max(sent.get(id).map(|change| change.updated_ms));
        last.map_or(now, |last| now.max(last + 1))
    };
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
        let same = match (sent.get(&id), known.get(&id)) {
            (Some(change), _) => {
                !change.gone && change.title == item.title && change.done == item.done
            }
            (None, Some(was)) => was.title == item.title && was.done == item.done,
            (None, None) => false,
        };
        if same {
            continue;
        }
        let updated_ms = later(&id, sent);
        let mut task = json!({
            "id": id, "title": item.title, "done": item.done, "done_at_ms": item.done_at_ms,
            "updated_ms": updated_ms,
        });
        if !known.contains_key(&id) {
            task["created_ms"] = json!(now);
        }
        out.push(json!({"t": "task", "op": "put", "task": task}));
        sent.insert(
            id,
            SentTask {
                title: item.title,
                done: item.done,
                gone: false,
                updated_ms,
            },
        );
    }
    let mut gone: Vec<String> = known
        .keys()
        .chain(sent.keys())
        .filter(|id| !here.contains(id) && sent.get(*id).is_none_or(|change| !change.gone))
        .cloned()
        .collect();
    gone.sort_unstable();
    gone.dedup();
    for id in gone {
        let updated_ms = later(&id, sent);
        out.push(json!({"t": "task", "op": "delete", "id": id, "updated_ms": updated_ms}));
        sent.insert(
            id,
            SentTask {
                title: String::new(),
                done: false,
                gone: true,
                updated_ms,
            },
        );
    }
    out
}

/// The server's time: what it said as this computer connected and what has passed since, by a clock nobody sets. The
/// computer's own put right meanwhile does not make a change made after look older than what the server has.
#[derive(Debug, Clone, Copy, Default)]
pub struct HubClock {
    told: Option<(i64, Instant)>,
}

impl HubClock {
    pub const fn new() -> Self {
        Self { told: None }
    }

    /// What the server said its time is, heard at `at`.
    pub fn hear(&mut self, server_ms: Option<i64>, at: Instant) {
        self.told = server_ms.map(|ms| (ms, at));
    }

    /// Its time at `at`; this computer's (`here_ms`) until it has said.
    pub fn now(&self, here_ms: i64, at: Instant) -> i64 {
        self.told.map_or(here_ms, |(ms, since)| {
            ms + at.saturating_duration_since(since).as_millis() as i64
        })
    }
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
        let mut sent = SentTasks::new();
        list.add("Milk");
        let mut n = 0;
        let out = task_changes(&mut list, &known, &mut sent, 10, || {
            n += 1;
            format!("id-{n}")
        });
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["task"]["id"], "id-1");
        // Nothing new: nothing said, before the server answers and after.
        assert!(task_changes(&mut list, &known, &mut sent, 11, || unreachable!()).is_empty());
        answered(&out, &mut list, &mut known, &mut sent);
        assert!(task_changes(&mut list, &known, &mut sent, 11, || unreachable!()).is_empty());
        // Another device's task comes, and Milk is deleted there while away.
        let theirs = shared("x", "Bread", false, 5);
        assert!(take_tasks(
            &mut list,
            &[theirs],
            true,
            &mut known,
            &mut sent,
            0
        ));
        assert_eq!(list.items().len(), 1);
        assert!(task_changes(&mut list, &known, &mut sent, 12, || unreachable!()).is_empty());
        // Ticked off here: put; deleted here: deleted.
        let id = list.items()[0].id;
        list.set_done(id, true, 13);
        let out = task_changes(&mut list, &known, &mut sent, 13, || unreachable!());
        assert_eq!(out[0]["task"]["done"], true);
        list.remove(id);
        let out = task_changes(&mut list, &known, &mut sent, 14, || unreachable!());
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
        let mut sent = SentTasks::new();
        take_tasks(&mut list, tasks, true, &mut known, &mut sent, 0);
        (list, known)
    }

    #[test]
    fn a_change_here_sends_only_what_this_computer_shows() {
        let mut sent = SentTasks::new();
        let (mut list, known) = welcomed(&[shared("x", "Report", false, 5)]);
        let id = list.items()[0].id;
        list.set_done(id, true, 50);
        let out = task_changes(&mut list, &known, &mut sent, 40, || unreachable!());
        let task = &out[0]["task"];
        // The rest (a due date, notes) stays as the server has it, which may be newer than what is known here.
        assert_eq!(
            *task,
            json!({"id": "x", "title": "Report", "done": true, "done_at_ms": 50, "updated_ms": 40})
        );
    }

    #[test]
    fn ticked_off_while_away_is_told_when_back() {
        let mut sent = SentTasks::new();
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
            &mut sent,
            0,
        );
        assert!(list.items()[0].done);
        let out = task_changes(&mut list, &known, &mut sent, 60, || unreachable!());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["task"]["done"], true);
    }

    #[test]
    fn deleted_while_away_stays_deleted() {
        let mut sent = SentTasks::new();
        let (mut list, mut known) = welcomed(&[shared("x", "Report", false, 5)]);
        list.remove(list.items()[0].id);
        take_tasks(
            &mut list,
            &[shared("x", "Report", false, 5)],
            true,
            &mut known,
            &mut sent,
            0,
        );
        assert!(list.items().is_empty());
        let out = task_changes(&mut list, &known, &mut sent, 60, || unreachable!());
        assert_eq!(out[0]["op"], "delete");
        assert_eq!(out[0]["id"], "x");
    }

    /// What the server says to `out`: each task as it was put, each delete.
    fn answered(out: &[Value], list: &mut TodoList, known: &mut Known, sent: &mut SentTasks) {
        for message in out {
            if message["op"] == "delete" {
                drop_task(list, message["id"].as_str().unwrap(), known, sent);
            } else {
                let task = task_of(&message["task"]).unwrap();
                take_tasks(list, &[task], false, known, sent, 0);
            }
        }
    }

    #[test]
    fn what_the_line_lost_is_told_again() {
        let there = [
            shared("tick", "Tick", false, 5),
            shared("gone", "Gone", false, 5),
        ];
        let (mut list, mut known) = welcomed(&there);
        let mut sent = SentTasks::new();
        let id = |list: &TodoList, title: &str| {
            let item = list.items().iter().find(|item| item.title == title);
            item.unwrap().id
        };
        // Queued while the line is dead and not known to be: the server gets none of it.
        list.set_done(id(&list, "Tick"), true, 10);
        list.remove(id(&list, "Gone"));
        list.add("New");
        let lost = task_changes(&mut list, &known, &mut sent, 10, || "new".into());
        assert_eq!(lost.len(), 3);
        // The app closed and started again, or not: only the list and what is known are kept.
        known = serde_json::from_str(&serde_json::to_string(&known).unwrap()).unwrap();
        take_tasks(&mut list, &there, true, &mut known, &mut sent, 0);
        assert!(list.items().iter().any(|i| i.title == "New"));
        assert!(list.items().iter().any(|i| i.title == "Tick" && i.done));
        assert!(list.items().iter().all(|i| i.title != "Gone"));
        let again = task_changes(&mut list, &known, &mut sent, 20, || unreachable!());
        assert_eq!(again.len(), 3);
        assert_eq!(again[0]["task"]["done"], true);
        assert_eq!(again[1]["task"]["id"], "new");
        assert_eq!(
            (&again[2]["op"], &again[2]["id"]),
            (&json!("delete"), &json!("gone"))
        );
        answered(&again, &mut list, &mut known, &mut sent);
        assert!(sent.is_empty());
        assert!(task_changes(&mut list, &known, &mut sent, 21, || unreachable!()).is_empty());
        assert_eq!(list.items().len(), 2);
    }

    #[test]
    fn an_older_word_does_not_undo_a_change_on_its_way() {
        let (mut list, mut known) = welcomed(&[shared("x", "Report", false, 5)]);
        let mut sent = SentTasks::new();
        let id = list.items()[0].id;
        list.set_done(id, true, 10);
        let out = task_changes(&mut list, &known, &mut sent, 10, || unreachable!());
        let older = shared("x", "Report", false, 9);
        take_tasks(&mut list, &[older], false, &mut known, &mut sent, 0);
        assert!(list.items()[0].done);
        // Put back as it was before the server answers: told too.
        list.set_done(id, false, 11);
        let back = task_changes(&mut list, &known, &mut sent, 11, || unreachable!());
        assert_eq!(back[0]["task"]["done"], false);
        answered(&out, &mut list, &mut known, &mut sent);
        assert!(!list.items()[0].done);
        answered(&back, &mut list, &mut known, &mut sent);
        assert!(!list.items()[0].done && sent.is_empty());
    }

    #[test]
    fn a_tick_made_away_stands_beside_another_change_there() {
        let (mut list, mut known) = welcomed(&[shared("x", "Report", false, 5)]);
        let mut sent = SentTasks::new();
        list.set_done(list.items()[0].id, true, 10);
        let renamed = shared("x", "Report, final", false, 9);
        take_tasks(&mut list, &[renamed], true, &mut known, &mut sent, 0);
        let out = task_changes(&mut list, &known, &mut sent, 20, || unreachable!());
        assert_eq!(out[0]["task"]["title"], "Report, final");
        assert_eq!(out[0]["task"]["done"], true);
    }

    #[test]
    fn the_hub_s_time_goes_on_when_this_computer_s_clock_is_set() {
        let start = Instant::now();
        let later = start + std::time::Duration::from_secs(60);
        let mut clock = HubClock::new();
        assert_eq!(clock.now(1_000, start), 1_000);
        // This computer is an hour ahead as it connects, and put right a minute after.
        clock.hear(Some(500_000), start);
        assert_eq!(clock.now(4_100_000, start), 500_000);
        assert_eq!(clock.now(560_000, later), 560_000);
    }

    const DAY: i64 = 24 * 3_600_000;

    fn done_at(id: &str, at: i64) -> SharedTask {
        task_of(&json!({"id": id, "title": id, "done": true, "done_at_ms": at, "created_ms": 1, "updated_ms": at}))
            .unwrap()
    }

    #[test]
    fn yesterdays_done_tasks_leave_this_list_and_nobody_elses() {
        let mut sent = SentTasks::new();
        let there = [done_at("old", DAY - 5), done_at("new", DAY + 5)];
        let (mut list, mut known) = welcomed(&there);
        assert!(drop_done_before(&mut list, &mut known, &mut sent, DAY));
        assert_eq!(list.items().len(), 1);
        assert_eq!(list.items()[0].title, "new");
        // Nothing is deleted for the others, and the server's copy does not bring it back here.
        assert!(task_changes(&mut list, &known, &mut sent, DAY + 6, || unreachable!()).is_empty());
        take_tasks(&mut list, &there, true, &mut known, &mut sent, DAY);
        take_tasks(&mut list, &there[..1], false, &mut known, &mut sent, DAY);
        assert_eq!(list.items().len(), 1);
        assert!(task_changes(&mut list, &known, &mut sent, DAY + 7, || unreachable!()).is_empty());
        // Deleted by hand it is still deleted, done or not.
        list.remove(list.items()[0].id);
        let out = task_changes(&mut list, &known, &mut sent, DAY + 8, || unreachable!());
        assert_eq!(out.len(), 1);
        assert_eq!(
            (&out[0]["op"], &out[0]["id"]),
            (&json!("delete"), &json!("new"))
        );
    }

    #[test]
    fn a_tick_not_told_yet_waits_for_the_line() {
        let mut sent = SentTasks::new();
        let there = shared("x", "Report", false, 5);
        let (mut list, mut known) = welcomed(std::slice::from_ref(&there));
        list.set_done(list.items()[0].id, true, DAY - 5);
        assert!(!drop_done_before(&mut list, &mut known, &mut sent, DAY));
        take_tasks(&mut list, &[there], true, &mut known, &mut sent, DAY);
        let out = task_changes(&mut list, &known, &mut sent, DAY + 1, || unreachable!());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["task"]["done_at_ms"], DAY - 5);
        // Sent, not answered: still not dropped.
        assert!(!drop_done_before(&mut list, &mut known, &mut sent, DAY));
        answered(&out, &mut list, &mut known, &mut sent);
        assert!(drop_done_before(&mut list, &mut known, &mut sent, DAY));
        assert!(task_changes(&mut list, &known, &mut sent, DAY + 2, || unreachable!()).is_empty());
        // Never told (the computer left the hub): not kept for ever.
        let (mut list, mut known) = welcomed(&[shared("x", "Report", false, 5)]);
        list.set_done(list.items()[0].id, true, DAY);
        assert!(drop_done_before(&mut list, &mut known, &mut sent, 40 * DAY));
    }

    #[test]
    fn what_an_older_version_dropped_is_not_deleted_after_the_update() {
        let mut sent = SentTasks::new();
        let (_, mut known) = welcomed(&[done_at("old", DAY - 5), shared("open", "Open", false, 5)]);
        let mut list = TodoList::default();
        drop_done_before(&mut list, &mut known, &mut sent, DAY);
        let out = task_changes(&mut list, &known, &mut sent, DAY + 1, || unreachable!());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["id"], "open");
    }

    #[test]
    fn a_newer_change_there_wins() {
        let mut sent = SentTasks::new();
        let (mut list, mut known) = welcomed(&[shared("x", "Report", false, 5)]);
        let id = list.items()[0].id;
        list.rename(id, "Report (here)");
        take_tasks(
            &mut list,
            &[shared("x", "Report (phone)", false, 9)],
            true,
            &mut known,
            &mut sent,
            0,
        );
        assert_eq!(list.items()[0].title, "Report (phone)");
        assert!(task_changes(&mut list, &known, &mut sent, 60, || unreachable!()).is_empty());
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
