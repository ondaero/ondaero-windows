// SPDX-License-Identifier: GPL-3.0-or-later

//! The whole app with a stand-in for Claude Code that asks for dangerous things: the question on the screen, and
//! what each answer does. Its data is in `ONDAERO_TEST_HOME`, addresses are written down rather than opened, and it
//! runs only on a window station of its own (`apart`), where the person's clipboard, mouse and keyboard are not.

use std::collections::BTreeSet;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows::Win32::Foundation::{HANDLE, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::StationsAndDesktops::{
    GetProcessWindowStation, GetUserObjectInformationW, UOI_NAME,
};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP,
};

use super::super::alert::Alert;
use super::super::pages::Action;
use super::super::shelf::tests::{find, picture, run_for};
use super::super::voice::Ask;
use super::super::{App, ru, with_app};
use crate::desk::Outcome;
use crate::layout::State;
use crate::voice::Phase;

/// Claude Code's stand-in: asks for what the request holds between two marks, then says it is done. All it is told
/// is kept in `prompts.jsonl`.
const FAKE: &str = r#"
const fs = require('fs'), path = require('path');
const told = path.join(__dirname, 'prompts.jsonl');
let n = 0;
require('readline').createInterface({input: process.stdin}).on('line', line => {
    const prompt = JSON.parse(line).message.content;
    fs.appendFileSync(told, JSON.stringify({prompt, args: process.argv.slice(2)}) + '\n');
    const asked = [...prompt.matchAll(/@@(.*?)@@/g)].pop();
    const answer = asked
        ? {say: '', done: false, actions: JSON.parse(asked[1])}
        : {say: 'TOLD ' + ++n, done: true, actions: []};
    console.log(JSON.stringify({type: 'result', subtype: 'success', session_id: 's', structured_output: answer}));
});
"#;

/// The addresses that would have been opened.
static OPENED: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub(super) fn opened(target: &str) {
    OPENED.lock().unwrap().push(target.to_owned());
}

/// A command that would have run, among them.
pub(super) fn ran(command: &crate::desk::Command) -> Outcome {
    opened(&command.line);
    Outcome {
        ok: true,
        detail: "ran".into(),
    }
}

/// What the planner sent the hub (kept for these tests alone).
static SENT: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub(in crate::win) fn sent(message: &Value) {
    if std::env::var_os("ONDAERO_TEST_HOME").is_some() {
        SENT.lock().unwrap().push(message.to_string());
    }
}

/// Stops the test on the person's own window station: their clipboard and their mouse are there.
fn apart() {
    let mut name = [0u16; 128];
    unsafe {
        let station = GetProcessWindowStation().unwrap();
        GetUserObjectInformationW(
            HANDLE(station.0),
            UOI_NAME,
            Some(name.as_mut_ptr().cast()),
            size_of_val(&name) as u32,
            None,
        )
        .unwrap();
    }
    let name = String::from_utf16_lossy(&name);
    let name = name.trim_end_matches('\0');
    assert!(name != "WinSta0", "run it on a window station of its own");
}

/// The app started on a folder of its own, with the stand-in as its only AI.
fn start(hub: Option<(&str, &str)>) -> PathBuf {
    apart();
    let home = PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap());
    let dir = super::super::paths::roaming();
    assert!(dir.starts_with(&home));
    let bin = home.join("bin");
    let claude = home.join("claude");
    for folder in [&dir, &bin, &claude] {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::write(bin.join("fake.js"), FAKE).unwrap();
    std::fs::write(
        bin.join("claude.cmd"),
        "@\"node\" \"%dp0%\\fake.js\" %*\r\n",
    )
    .unwrap();
    std::fs::write(
        claude.join("settings.json"),
        r#"{"env": {"ANTHROPIC_API_KEY": "not-a-key"}}"#,
    )
    .unwrap();
    if let Some((cloud, token)) = hub {
        let at = crate::cloud::Endpoint::parse(cloud).unwrap();
        at.hub("", "", "").save(&dir).unwrap();
        assert!(super::super::secret::keep(&dir, token));
    }
    let path = std::env::var_os("PATH").unwrap();
    let path =
        std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(&path)));
    // SAFETY: this test runs by itself, before the app has any thread.
    unsafe {
        std::env::set_var("PATH", path.unwrap());
        std::env::set_var("USERPROFILE", &home);
        std::env::set_var("CLAUDE_CONFIG_DIR", &claude);
        std::env::set_var("CODEX_HOME", home.join("codex"));
    }
    // Only ever the stand-in.
    let found = crate::ai::launch_of("claude", &crate::ai::places_here()).unwrap();
    assert_eq!(found.before, [bin.join("fake.js")]);
    let language = std::env::var("ONDAERO_TEST_LANGUAGE").unwrap_or("russian".into());
    std::fs::write(
        dir.join("settings.json"),
        json!({"language": language, "check_updates": false, "voice_provider": "claude",
            "hide_in_fullscreen": false, "open_on_hover": false, "new_song_alert": false,
            "alert_power": false, "alert_bluetooth": false, "alert_bluetooth_battery": false,
            "alert_network": false, "alert_caps_lock": false, "replace_osd": false,
            "notifications_muted": true, "agent_alerts_claude": false, "agent_alerts_codex": false,
            "event_alerts": false, "clipboard_history": false})
        .to_string(),
    )
    .unwrap();
    unsafe {
        super::super::RoInitialize(super::super::RO_INIT_SINGLETHREADED).unwrap();
        OleInitialize(None).unwrap();
        let app = super::super::start().unwrap();
        super::super::APP.with(|slot| *slot.borrow_mut() = Some(app));
    }
    run_for(1000);
    home
}

fn finish(home: &Path) {
    with_app(App::finish);
    super::super::APP.with(|slot| slot.borrow_mut().take());
    // Nothing of any clipboard was written.
    assert!(
        !super::super::paths::roaming()
            .join("clipboard.json")
            .exists()
    );
    assert!(home.exists());
}

/// Runs the app until `there`, at most ten seconds.
fn until(what: &str, there: impl Fn() -> bool) {
    let start = Instant::now();
    while !there() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "no {what}: {}",
            shown()
        );
        run_for(30);
    }
}

fn shown() -> String {
    with_app(|app| {
        let shown = app.island.alerts.shown.as_ref();
        format!(
            "{:?}, moving {}, hidden {}, on show {:?}, waiting for an answer {}",
            app.island.state,
            app.island.moving(),
            app.island.hidden,
            shown.map(|a| (a.key, a.title.clone())),
            app.assistant.shared.lock().unwrap().offer.is_some(),
        )
    })
    .unwrap()
}

fn waiting() -> bool {
    with_app(|app| app.assistant.shared.lock().unwrap().offer.is_some()).unwrap()
}

/// The question's title and what it shows, when it is on the island.
fn question() -> Option<(String, String)> {
    with_app(|app| {
        let alert = app.island.alerts.shown.as_ref()?;
        (app.island.state == State::Alert && alert.key == "task-ask" && alert.waits()).then(|| {
            let code = alert.decision.as_ref().and_then(|d| d.code.clone());
            (alert.title.clone(), code.unwrap_or_default())
        })
    })
    .unwrap()
}

/// Everything the actions could change, each thing on its own.
fn things() -> BTreeSet<String> {
    with_app(|app| {
        let mut all = BTreeSet::new();
        let board = app.planner_now().unwrap();
        for list in &board.lists {
            all.insert(format!("list {}", list.name));
        }
        for task in &board.tasks {
            all.insert(format!("task {} done {}", task.title, task.done));
            all.extend(task.subtasks.iter().map(|s| format!("step {}", s.title)));
        }
        let sent = SENT.lock().unwrap();
        let waiting = board.outbox.iter().map(Value::to_string);
        for (n, message) in sent.iter().cloned().chain(waiting).enumerate() {
            all.insert(format!("to the hub {message} #{n}"));
        }
        all.extend(
            app.island
                .calendar
                .own
                .events()
                .iter()
                .map(|e| format!("event {} {}", e.date, e.title)),
        );
        let (todo, timed) = app.reminders.lists();
        all.extend(todo.items().iter().map(|i| format!("to-do {}", i.title)));
        all.extend(timed.items().iter().map(|i| format!("reminder {}", i.text)));
        all.extend(OPENED.lock().unwrap().iter().map(|o| format!("opened {o}")));
        all
    })
    .unwrap()
}

/// The question's buttons, as they stand.
const DENY: usize = 0;
const ALLOW: usize = 1;

fn there(index: usize) -> bool {
    find(|action| *action == Action::Decide(index)).is_some()
}

/// Presses the question's button `index` where it is on the island.
fn press(index: usize) {
    let wanted = Action::Decide(index);
    let at =
        find(|action| *action == wanted).unwrap_or_else(|| panic!("no such button: {}", shown()));
    with_app(|app| {
        let mut at = POINT { x: at.x, y: at.y };
        unsafe {
            let _ = ScreenToClient(app.island.hwnd, &mut at);
            let place = LPARAM(((at.y << 16) | (at.x & 0xFFFF)) as isize);
            for message in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
                PostMessageW(Some(app.island.hwnd), message, WPARAM(0), place).unwrap();
            }
        }
    });
}

fn ask(action: &Value) {
    let words = format!("@@{}@@", json!([action]));
    with_app(|app| app.ask(words, false));
}

fn prompts(home: &Path) -> Vec<String> {
    std::fs::read_to_string(home.join("bin").join("prompts.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|line| {
            let line: Value = serde_json::from_str(line).unwrap();
            format!("{} {}", line["prompt"].as_str().unwrap(), line["args"])
        })
        .collect()
}

/// What the stand-in was told of its action, once it said it is done.
fn told(home: &Path) -> String {
    until("answer", || {
        with_app(|app| {
            let report = app.assistant.report();
            report.phase == Phase::Reply && report.reply.starts_with("TOLD")
        })
        .unwrap()
    });
    prompts(home).pop().unwrap()
}

/// What the island shows goes, as a swipe sends it away: a question waits behind an alert on show.
fn rest() {
    until("rest", || {
        with_app(|app| {
            let waits = app.island.alerts.shown.as_ref().is_some_and(Alert::waits);
            if app.island.state == State::Alert && !app.island.moving() && !waits {
                app.alert_done();
            }
            app.island.state == State::Closed && !app.island.moving()
        })
        .unwrap()
    });
}

/// Made-up things to ask about, the same each time; the ids of the event, the reminder and the to-do.
struct Made {
    tasks: Vec<String>,
    event: u64,
    reminder: u64,
    todo: u64,
}

fn made(before: Option<Made>, planner: bool) -> Made {
    let made = with_app(|app| {
        if let Some(old) = before {
            app.calendar_remove(old.event);
            app.reminder_cancel(old.reminder);
            app.todo_remove(old.todo);
        }
        let event = app.calendar_add_on("2027-03-05", "Ужин 19:00").unwrap();
        let reminder = app.remind("Позвонить", 3 * 3_600_000).unwrap();
        let todo = app.todo_add("Купить чай").unwrap();
        let mut board = crate::ai::tasks::sample();
        let mut tasks = Vec::new();
        for n in 1..=10 {
            let title =
                format!("Задача {n}: проверить длинное название, которое не помещается в строку");
            let id = board.add(&title, 102, 0, None, false).unwrap();
            let task = board.task_mut(id).unwrap();
            task.done = n > 8;
            if n == 1 {
                task.subtasks = ["Шаг один", "Шаг два"]
                    .map(|title| crate::planner::Subtask {
                        id: title.into(),
                        title: title.into(),
                        done: false,
                    })
                    .into();
            }
            tasks.push(format!("T{id}"));
        }
        board.outbox.clear();
        app.tasks_window = None;
        app.planner = Some(if planner {
            board
        } else {
            crate::planner::Board::empty()
        });
        // What is made here is told now, not with the first thing asked.
        app.tasks_tell();
        Made {
            tasks,
            event,
            reminder,
            todo,
        }
    })
    .unwrap();
    OPENED.lock().unwrap().clear();
    SENT.lock().unwrap().clear();
    made
}

/// One dangerous thing: what the AI asks for, what the question must show, and what a yes takes away and brings.
struct Danger {
    name: &'static str,
    action: Value,
    shows: Vec<String>,
    /// How each thing that goes begins; the same for what comes.
    goes: Vec<String>,
    comes: Vec<String>,
}

const DANGERS: usize = 17;

fn danger(index: usize, made: &Made) -> Danger {
    let task = |n: usize| format!("Задача {n}:");
    let gone = |from: usize, to: usize| -> Vec<String> {
        let mut gone: Vec<_> = (from..=to).map(|n| format!("task {}", task(n))).collect();
        if from == 1 {
            gone.extend(["step Шаг один".into(), "step Шаг два".into()]);
        }
        gone
    };
    let long = format!("https://example.com/?q={}", "abcdefghi-".repeat(50));
    let long = long[..500].to_owned();
    let sent = |what: &str, times: usize| vec![format!("to the hub {{\"t\":{what}"); times];
    let deleted = "\"task\",\"op\":\"delete\"";
    let (name, action, shows, goes, comes): (_, _, Vec<String>, Vec<String>, Vec<String>) =
        match index {
            0 => (
                "task",
                json!({"type": "remove_task", "id": made.tasks[0]}),
                vec![task(1)],
                gone(1, 1),
                sent(deleted, 1),
            ),
            1 => (
                "tasks",
                json!({"type": "remove_task", "ids": made.tasks}),
                (1..=8).map(task).chain(["+2".into()]).collect(),
                gone(1, 10),
                sent(deleted, 10),
            ),
            2 => (
                "done",
                json!({"type": "clear_done", "list": "Dev"}),
                vec!["Dev".into(), task(9), task(10)],
                gone(9, 10),
                sent(deleted, 2),
            ),
            3 => (
                "list",
                json!({"type": "remove_list", "list": "Dev"}),
                vec!["Dev".into(), task(1), "+2".into()],
                gone(1, 10).into_iter().chain(["list Dev".into()]).collect(),
                sent("\"list\",\"op\":\"delete\"", 1),
            ),
            4 => (
                "subtask",
                json!({"type": "subtask", "id": made.tasks[0], "subtask": 1, "remove": true}),
                vec![task(1), "Шаг один".into()],
                vec!["step Шаг один".into()],
                sent("\"task\",\"op\":\"put\"", 1),
            ),
            5 => (
                "invite",
                json!({"type": "invite", "space": "Ondaero", "email": "eve@example.com"}),
                vec!["eve@example.com".into(), "Ondaero".into()],
                vec![],
                sent("\"team\",\"op\":\"invite_email\"", 1),
            ),
            6 => (
                "event",
                json!({"type": "remove_event", "id": made.event}),
                vec!["Ужин".into(), "2027-03-05".into(), "19:00".into()],
                vec!["event 2027-03-05 Ужин".into()],
                vec![],
            ),
            7 => (
                "reminder",
                json!({"type": "cancel_reminder", "id": made.reminder}),
                vec!["Позвонить".into()],
                vec!["reminder Позвонить".into()],
                vec![],
            ),
            8 => (
                "todo",
                json!({"type": "remove_task", "id": made.todo}),
                vec!["Купить чай".into()],
                vec!["to-do Купить чай".into()],
                vec![],
            ),
            9 => (
                "address",
                json!({"type": "open_url", "url": "https://example.com/a?b=c"}),
                vec!["https://example.com/a?b=c".into()],
                vec![],
                vec!["opened https://example.com/a?b=c".into()],
            ),
            10 => (
                "long-address",
                json!({"type": "open_url", "url": long}),
                vec![long.clone()],
                vec![],
                vec![format!("opened {long}")],
            ),
            11 => (
                "mail",
                json!({"type": "open_url", "url": "mailto:eve@example.com?body=hi"}),
                vec!["mailto:eve@example.com?body=hi".into()],
                vec![],
                vec!["opened mailto:eve@example.com?body=hi".into()],
            ),
            12 => (
                "ping",
                json!({"type": "check", "command": "ping 127.0.0.1"}),
                vec!["ping".into(), "127.0.0.1".into()],
                vec![],
                vec![],
            ),
            13.. => {
                let (name, command, line) = [
                    (
                        "install",
                        "winget install --id VideoLAN.VLC -e",
                        "winget install --id VideoLAN.VLC --exact",
                    ),
                    ("restart", "restart", "shutdown /r /t 0"),
                    ("shutdown", "shutdown", "shutdown /s"),
                    ("sleep", "sleep", "Sleep"),
                ][index - 13];
                (
                    name,
                    json!({"type": "run", "command": command}),
                    vec![line.into()],
                    vec![],
                    vec![format!("opened {line}")],
                )
            }
        };
    Danger {
        name,
        action,
        shows,
        goes,
        comes,
    }
}

/// Each of `found` begins as one of `expected` does, and none is left over.
fn matches(found: &[&String], expected: &[String]) -> bool {
    let mut left = expected.to_vec();
    found.len() == expected.len()
        && found.iter().all(|one| {
            let at = left.iter().position(|start| one.starts_with(start));
            at.map(|at| left.remove(at)).is_some()
        })
}

#[test]
#[ignore = "a window station of its own and Node: ONDAERO_TEST_HOME, ONDAERO_TEST_ANSWER (deny, allow or stop)"]
fn every_dangerous_thing_waits_for_an_answer() {
    let answer = std::env::var("ONDAERO_TEST_ANSWER").unwrap();
    let home = start(None);
    let russian = ru::on();
    let mut last = None;
    for index in 0..DANGERS {
        // The to-do list of its own answers only without the planner.
        let made = made(last.take(), index != 8);
        let danger = danger(index, &made);
        let name = danger.name;
        rest();
        let before = things();
        ask(&danger.action);
        until("question", || question().is_some());
        let (title, line) = question().unwrap();
        for what in &danger.shows {
            assert!(line.contains(what), "{name}: {what} not in {line}");
        }
        assert_eq!(russian, ru::tr(&title) != title, "{name}: {title}");
        // Pressed the moment its buttons came: too soon to have been read, so nothing.
        until("buttons", || there(ALLOW));
        let age = with_app(|app| {
            let shown = app.island.alerts.shown.as_ref()?;
            Some(shown.decision.as_ref()?.shown_at?.elapsed())
        })
        .flatten()
        .unwrap();
        assert!(
            age < Duration::from_millis(400),
            "{name}: buttons after {age:?}"
        );
        press(ALLOW);
        run_for(200);
        assert!(waiting(), "{name}: a press at once was taken");
        // The keyboard answers nothing.
        with_app(|app| unsafe {
            for key in [0x0D, 0x20, 0x1B, 0x59] {
                for message in [WM_KEYDOWN, WM_KEYUP] {
                    PostMessageW(Some(app.island.hwnd), message, WPARAM(key), LPARAM(0)).unwrap();
                }
            }
        });
        run_for(700);
        assert!(waiting() && question().is_some(), "{name}: {}", shown());
        assert_eq!(things(), before, "{name} ran before the answer");
        picture(name, with_app(|app| app.island.hwnd).unwrap());
        assert!(there(DENY) && there(ALLOW), "{name}: {}", shown());
        let asked_so_far = prompts(&home).len();
        match answer.as_str() {
            "deny" => {
                press(DENY);
                let told = told(&home);
                assert!(
                    told.contains("the user said no") || told.contains("the user denied it"),
                    "{name}: {told}"
                );
                assert_eq!(things(), before, "{name} ran though refused");
            }
            "allow" => {
                press(ALLOW);
                let told = told(&home);
                assert!(
                    !told.contains(" failed: ") && !told.contains("the user said no"),
                    "{name}: {told}"
                );
                if name == "ping" {
                    assert!(told.contains("127.0.0.1"), "{told}");
                }
                let after = things();
                let gone: Vec<_> = before.difference(&after).collect();
                let come: Vec<_> = after.difference(&before).collect();
                println!("CHANGED {name}: gone {gone:?}, come {come:?}");
                assert!(
                    matches(&gone, &danger.goes) && matches(&come, &danger.comes),
                    "{name}: gone {gone:?}, come {come:?}"
                );
            }
            "stop" => {
                with_app(|app| app.assistant_ask(Ask::Stop));
                run_for(800);
                assert!(
                    !waiting() && question().is_none() && !there(ALLOW),
                    "{name}"
                );
                assert_eq!(things(), before, "{name} ran though stopped");
                // The AI is asked nothing more of that request.
                assert_eq!(prompts(&home).len(), asked_so_far, "{name}");
            }
            other => panic!("no such answer: {other}"),
        }
        println!("CASE {name} {answer}: ok");
        last = Some(made);
    }
    finish(&home);
}

/// A question something else covers is neither answered nor lost.
#[test]
#[ignore = "a window station of its own and Node: ONDAERO_TEST_HOME"]
fn a_question_covered_by_something_else_comes_back() {
    let home = start(None);
    let made = made(None, true);
    let danger = danger(1, &made);
    rest();
    let before = things();
    ask(&danger.action);
    until("question", || question().is_some());
    run_for(700);
    // As the volume keys do (`osd`): another alert at once, the question first in line behind it.
    with_app(|app| {
        app.island.alerts.shelve_unless(Alert::passing);
        app.post(Alert {
            key: "test-volume",
            title: "Volume".into(),
            millis: 900,
            ..Alert::default()
        });
    });
    run_for(300);
    assert!(waiting() && !there(ALLOW) && !there(DENY), "{}", shown());
    println!("CASE covered: no buttons, no answer, still waiting");
    until("question again", || question().is_some());
    assert_eq!(things(), before);
    // The person opens the island and closes it.
    with_app(|app| app.open());
    run_for(800);
    assert!(waiting() && question().is_none(), "{}", shown());
    with_app(|app| {
        app.island.go(&app.graphics, State::Closed, &app.settings);
    });
    until("question after the island closed", || question().is_some());
    println!("CASE opened and closed: {}", shown());
    assert!(waiting());
    assert_eq!(things(), before);
    with_app(|app| app.assistant_ask(Ask::Stop));
    run_for(500);
    assert_eq!(things(), before);
    finish(&home);
}

/// The hub's line as the app has it, which can be cut: what the app would lose with the network.
fn cable(port: u16) -> (u16, Arc<AtomicBool>) {
    let up = Arc::new(AtomicBool::new(true));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let here = listener.local_addr().unwrap().port();
    let on = up.clone();
    std::thread::spawn(move || {
        for app in listener.incoming().flatten() {
            if !on.load(Ordering::SeqCst) {
                continue;
            }
            let Ok(hub) = TcpStream::connect(("127.0.0.1", port)) else {
                continue;
            };
            for (from, to) in [(&app, &hub), (&hub, &app)] {
                let (mut from, mut to) = (from.try_clone().unwrap(), to.try_clone().unwrap());
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut from, &mut to);
                    let _ = to.shutdown(Shutdown::Both);
                });
            }
            let on = on.clone();
            std::thread::spawn(move || {
                while on.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                let _ = app.shutdown(Shutdown::Both);
                let _ = hub.shutdown(Shutdown::Both);
            });
        }
    });
    (here, up)
}

fn named(board: &crate::planner::Board, title: &str) -> Option<u32> {
    board.tasks.iter().find(|t| t.title == title).map(|t| t.id)
}

/// The app with a real hub (its `tests/for_windows.rs`, on 127.0.0.1 with made-up people): what the hub says AI may
/// do holds here at once and after the line was cut, and only a yes reaches the hub.
#[test]
#[ignore = "a window station of its own, Node and a hub: ONDAERO_TEST_HOME, ONDAERO_STAND"]
fn the_hubs_word_on_ai_holds_and_only_a_yes_reaches_it() {
    let stand = std::fs::read_to_string(std::env::var_os("ONDAERO_STAND").unwrap()).unwrap();
    let mails = PathBuf::from(std::env::var_os("ONDAERO_STAND").unwrap()).with_extension("mail");
    let stand: Value = serde_json::from_str(&stand).unwrap();
    let word = |key: &str| stand[key].as_str().unwrap().to_owned();
    let (space, list, other) = (word("space"), word("list"), word("other"));
    let port = stand["port"].as_u64().unwrap() as u16;
    let call = |method: &str, path: &str, body: Option<Value>| {
        let pin = crate::line::Pin::plain();
        let wait = Duration::from_secs(10);
        let (status, answer) = crate::line::request(
            "127.0.0.1",
            port,
            &pin,
            method,
            path,
            Some(&other),
            body.as_ref(),
            wait,
        )
        .unwrap();
        assert!(status < 300, "{method} {path}: {status} {answer}");
        answer
    };
    let policy = |word: &str| {
        let path = format!("/api/v1/spaces/{space}/integrations");
        call("PUT", &path, Some(json!({"policy": word})));
    };
    // The titles of the board, as the hub has them.
    let on_hub = || -> BTreeSet<String> {
        let all = call("GET", &format!("/api/v1/tasks?list_id={list}"), None).to_string();
        [
            "Secret plan",
            "Deny me",
            "Stop me",
            "Allow me",
            "Too late",
            "By AI",
        ]
        .iter()
        .filter(|title| all.contains(*title))
        .map(|title| title.to_string())
        .collect()
    };
    let everything = on_hub();
    assert_eq!(everything.len(), 5, "{everything:?}");

    policy("off");
    let (cut, up) = cable(port);
    let home = start(Some((&format!("http://127.0.0.1:{cut}"), &word("app"))));
    let access = || {
        with_app(|app| {
            let board = app.planner_now()?;
            named(board, "Secret plan")?;
            Some(board.ai_in(&space))
        })
        .flatten()
    };
    let id = |title: &str| {
        let id = with_app(|app| named(app.planner_now().unwrap(), title));
        format!("T{}", id.flatten().unwrap())
    };
    let remove = |title: &str| json!({"type": "remove_task", "id": id(title)});
    let titles = ["Secret plan", "Deny me", "Space \"Studio\"", "Studio board"];
    // Asks, and expects no question; all the AI was told of it.
    let refused = |action: Value| {
        rest();
        let so_far = prompts(&home).len();
        ask(&action);
        let last = told(&home);
        assert!(question().is_none() && !waiting());
        assert!(
            last.contains("remove_task failed: ") || last.contains("add_task failed: "),
            "{action}: {last}"
        );
        assert_eq!(on_hub(), everything, "{action}");
        prompts(&home).split_off(so_far).join("\n")
    };
    let add = || {
        let list = with_app(|app| {
            let lists = &app.planner_now().unwrap().lists;
            lists.iter().find(|l| l.name == "Studio board").unwrap().id
        });
        json!({"type": "add_task", "title": "By AI", "list": format!("L{}", list.unwrap())})
    };
    use crate::planner::AiAccess::{Off, Read, Write};
    let now = |what: &str, wanted| until(what, || access() == Some(wanted));

    now("closed space in the welcome", Off);
    for action in [remove("Secret plan"), add()] {
        let all = refused(action);
        for title in titles {
            assert!(!all.contains(title), "{title} was told: {all}");
        }
    }
    println!("CASE hub: closed from the start, nothing told, nothing done");
    policy("read");
    now("reading at once", Read);
    // Told once in a conversation, and again only when it changes.
    let all = refused(remove("Secret plan")) + &refused(add());
    assert!(titles.iter().all(|title| all.contains(title)), "{all}");
    println!("CASE hub: reading only, told, nothing done");
    // Changed while the line is cut: held once it is back.
    up.store(false, Ordering::SeqCst);
    run_for(300);
    policy("off");
    run_for(300);
    assert_eq!(access(), Some(Read));
    up.store(true, Ordering::SeqCst);
    until("closed after the cut", || {
        run_for(500);
        access() == Some(Off)
    });
    let all = refused(remove("Secret plan"));
    assert!(titles.iter().all(|title| !all.contains(title)), "{all}");
    println!("CASE hub: closed while the line was cut, held after");

    policy("write");
    now("writing at once", Write);
    let asked = |action: Value| {
        rest();
        ask(&action);
        until("question", || question().is_some());
        run_for(700);
        assert_eq!(on_hub().len(), everything.len(), "{action} ran unasked");
        assert!(waiting() && question().is_some(), "{}", shown());
    };
    asked(remove("Deny me"));
    press(DENY);
    assert!(told(&home).contains("the user said no"));
    asked(remove("Stop me"));
    with_app(|app| app.assistant_ask(Ask::Stop));
    run_for(1500);
    assert_eq!(on_hub(), everything);
    println!("CASE hub: a no and a stop leave it as it was");
    // Closed while the question waits: the yes comes too late.
    asked(remove("Too late"));
    policy("off");
    now("closed under the question", Off);
    press(ALLOW);
    let late = told(&home);
    run_for(1000);
    assert!(late.contains("remove_task failed: "), "{late}");
    assert_eq!(on_hub(), everything);
    println!("CASE hub: closed while the question waited, the yes did nothing");
    policy("write");
    now("writing again", Write);
    asked(remove("Allow me"));
    press(ALLOW);
    told(&home);
    until("the task gone from the hub", || {
        !on_hub().contains("Allow me")
    });
    assert_eq!(on_hub().len(), everything.len() - 1);
    println!("CASE hub: a yes took that one task away");
    let to_eve = || std::fs::read_to_string(&mails).unwrap().contains("eve@");
    let invite = json!({"type": "invite", "space": "Studio", "email": "eve@example.test"});
    rest();
    ask(&invite);
    until("question", || question().is_some());
    run_for(700);
    press(DENY);
    assert!(told(&home).contains("the user said no"));
    run_for(1000);
    assert!(!to_eve());
    rest();
    ask(&invite);
    until("question", || question().is_some());
    run_for(700);
    press(ALLOW);
    told(&home);
    until("the invitation", to_eve);
    println!("CASE hub: invited after the yes alone (its mail kept, not sent)");
    finish(&home);
}
