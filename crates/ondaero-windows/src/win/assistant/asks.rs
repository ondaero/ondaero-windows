// SPDX-License-Identifier: GPL-3.0-or-later

//! The whole app with a stand-in for Claude Code that asks for dangerous things: the question on the screen, and
//! what each button does. Its data is in `ONDAERO_TEST_HOME`; the person's own is not touched.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP};

use super::super::pages::Action;
use super::super::shelf::tests::{find, picture, run_for};
use super::super::voice::Ask;
use super::super::with_app;
use crate::layout::State;
use crate::voice::Phase;

/// Claude Code's stand-in: does what the request holds between two marks, once, then says it is done.
const FAKE: &str = r#"
const lines = require('readline').createInterface({input: process.stdin});
lines.on('line', line => {
    const prompt = JSON.parse(line).message.content;
    const asked = [...prompt.matchAll(/@@(.*?)@@/g)].pop();
    const answer = asked
        ? {say: '', done: false, actions: JSON.parse(asked[1])}
        : {say: 'TOLD ' + (/the user said no|remove_task done/.exec(prompt) || [prompt])[0], done: true, actions: []};
    console.log(JSON.stringify({type: 'result', subtype: 'success', session_id: 's', structured_output: answer}));
});
"#;

fn waiting() -> bool {
    with_app(|app| app.assistant.shared.lock().unwrap().offer.is_some()).unwrap()
}

/// Runs the app until `there`, at most ten seconds.
fn until(what: &str, there: impl Fn() -> bool) {
    let start = Instant::now();
    while !there() {
        assert!(start.elapsed() < Duration::from_secs(10), "no {what}");
        run_for(50);
    }
}

fn state() -> String {
    with_app(|app| {
        let board = app.planner_now().unwrap();
        let titles: Vec<_> = board.tasks.iter().map(|t| &t.title).collect();
        let lists: Vec<_> = board.lists.iter().map(|l| &l.name).collect();
        format!("{titles:?} {lists:?}")
    })
    .unwrap()
}

/// The question's buttons, as they stand.
const DENY: usize = 0;
const ALLOW: usize = 1;

/// Presses the question's button `index` where it is on the island.
fn press(index: usize) {
    let wanted = Action::Decide(index);
    let at = find(|action| *action == wanted).unwrap_or_else(|| {
        panic!(
            "no such button: {:?}",
            with_app(|app| {
                let shown = app.island.alerts.shown.as_ref();
                (
                    app.island.state,
                    app.island.moving(),
                    app.island.hidden,
                    app.island
                        .shape_box()
                        .map(|b| (b.left, b.top, b.right, b.bottom)),
                    shown.map(|a| (a.id.clone(), a.decision.is_some())),
                )
            })
        )
    });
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

#[test]
#[ignore = "needs a desktop and Node: ONDAERO_TEST_HOME, run by itself"]
fn the_island_asks_before_what_the_ai_asks_for() {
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
    with_app(|app| {
        let mut board = crate::ai::tasks::sample();
        for n in 1..=10 {
            let title = format!(
                "Задача {n}: проверить длинное название, которое не помещается в одну строку"
            );
            let id = board.add(&title, 102, 0, None, false).unwrap();
            board.task_mut(id).unwrap().done = n > 8;
        }
        app.tasks_window = None;
        app.planner = Some(board);
    });
    run_for(1500);
    let before = state();
    let ids: Vec<Value> = with_app(|app| {
        let tasks = &app.planner_now().unwrap().tasks;
        tasks.iter().map(|t| json!(format!("T{}", t.id))).collect()
    })
    .unwrap();
    let long = format!("https://example.com/search?q={}", "abcdefghi-".repeat(45));
    // Each asked of the model, shown, and refused: nothing of it is done.
    for (name, action) in [
        ("task", json!({"type": "remove_task", "id": ids[0]})),
        ("tasks", json!({"type": "remove_task", "ids": ids})),
        ("done", json!({"type": "clear_done", "list": "Dev"})),
        ("list", json!({"type": "remove_list", "list": "Dev"})),
        (
            "invite",
            json!({"type": "invite", "space": "Ondaero", "email": "eve@example.com"}),
        ),
        (
            "address",
            json!({"type": "open_url", "url": "https://example.com/a?b=c"}),
        ),
        ("long-address", json!({"type": "open_url", "url": long})),
    ] {
        ask(&action);
        until("question", waiting);
        run_for(1500);
        assert_eq!(
            with_app(|app| app.island.state),
            Some(State::Alert),
            "{name}"
        );
        assert_eq!(state(), before, "{name} ran before the answer");
        picture(name, with_app(|app| app.island.hwnd).unwrap());
        press(DENY);
        let told = answered();
        assert!(told.contains("the user said no"), "{name}: {told}");
        assert_eq!(state(), before, "{name} ran though refused");
        assert!(with_app(|app| app.planner_now().unwrap().outbox.is_empty()).unwrap());
        at_rest();
    }
    // Allowed: that one, and nothing else.
    ask(&json!({"type": "remove_task", "id": ids[0]}));
    until("question", waiting);
    run_for(1500);
    press(ALLOW);
    run_for(400);
    picture("allowed", with_app(|app| app.island.hwnd).unwrap());
    let told = answered();
    assert!(told.contains("remove_task done"), "{told}");
    let left = with_app(|app| app.planner_now().unwrap().tasks.len()).unwrap();
    assert_eq!(left, ids.len() - 1);
    // Stopped while it asks: the question goes, and nothing runs.
    let before = state();
    at_rest();
    ask(&json!({"type": "remove_list", "list": "Dev"}));
    until("question", waiting);
    run_for(1000);
    with_app(|app| app.assistant_ask(Ask::Stop));
    run_for(1500);
    assert!(!waiting() && find(|action| *action == Action::Decide(ALLOW)).is_none());
    assert_eq!(state(), before);
    with_app(super::super::App::finish);
    super::super::APP.with(|slot| slot.borrow_mut().take());
}

/// Waits until what the island showed has gone: a question waits behind an alert on show.
fn at_rest() {
    until("rest", || {
        with_app(|app| app.island.state == State::Closed && !app.island.moving()).unwrap()
    });
}

fn ask(action: &Value) {
    let words = format!("@@{}@@", json!([action]));
    with_app(|app| app.ask(words, false));
}

/// What the stand-in was told of its action, once it answered.
fn answered() -> String {
    let said = || {
        with_app(|app| {
            let report = app.assistant.report();
            (report.phase == Phase::Reply).then(|| report.reply.clone())
        })
        .unwrap()
    };
    until("answer", || {
        said().is_some_and(|said| said.starts_with("TOLD"))
    });
    said().unwrap()
}
