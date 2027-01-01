// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The open island at the display's side, a tall tab (`layout::side`): every page of it, on made-up data.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::json;

use super::pages::{Kind, reply};
use super::shelf::tests::{picture, run_for};
use super::with_app;
use crate::layout::State;
use crate::settings::{Edge, Settings};

pub fn from<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> T {
    serde_json::from_value(value).unwrap()
}

pub fn song(playing: bool) -> crate::media::Playing {
    crate::media::Playing {
        song: crate::media::Song {
            title: "Дорога домой через весь город".into(),
            artist: "Группа для проверки".into(),
            album: String::new(),
            cover: None,
            app: String::new(),
        },
        playing,
        position_ms: 65_000.0,
        length_ms: 214_000.0,
        rate: 1.0,
        at: Instant::now(),
    }
}

/// Everything the pages show, made up.
fn fill(app: &mut super::App) {
    fill_island(&mut app.island);
}

/// The same, on an island alone.
pub fn fill_island(island: &mut super::island::Island) {
    let now = super::island::now_ms();
    island.call.view = Some(super::call::Now {
        since: Instant::now()
            .checked_sub(Duration::from_secs(65))
            .unwrap_or_else(Instant::now),
        name: "Пример звонка".into(),
        window: 0,
        video: false,
        muted: false,
        icon: None,
    });
    island.music.playing = Some(song(true));
    island.music.volume = Some(super::audio::Volume {
        level: 0.6,
        muted: false,
    });
    island.music.outputs = ["Динамики", "Наушники с очень длинным названием", "Монитор"]
        .iter()
        .enumerate()
        .map(|(at, name)| super::audio::Output {
            id: format!("{at}"),
            name: (*name).into(),
            detail: "Проверочный звук".into(),
            active: at == 0,
            worn: at == 1,
        })
        .collect();
    let apps: Vec<_> = ["Браузер", "Плеер", "Встречи и звонки", "Игра", "Система"]
        .iter()
        .enumerate()
        .map(|(at, name)| super::audio::AppVolume {
            key: format!("{at}.exe"),
            name: (*name).into(),
            level: 0.2 * at as f64,
            muted: at == 3,
            icon: None,
        })
        .collect();
    island.music.apps = apps[..2].to_vec();
    island.mixer.output = "Динамики".into();
    island.mixer.master = island.music.volume;
    island.mixer.apps = apps;
    let said = "Пришлите, пожалуйста, договор до пятницы, чтобы мы успели его подписать";
    island.reply.to = Some(reply::Message {
        key: "1".into(),
        who: "Ольга".into(),
        said: said.into(),
    });
    island.notifications.reach = super::pages::notifications::Reach::Reading;
    let items = (0..6)
        .map(|at| crate::notifications::Item {
            id: at,
            app: format!("app{at}"),
            app_name: "Почта".into(),
            title: format!("Письмо номер {}", at + 1),
            body: said.into(),
            at_ms: now - i64::from(at) * 600_000,
            weekday: 3,
            day: 30,
            month: 12,
            logo: String::new(),
            link: String::new(),
            buttons: Vec::new(),
            urgent: false,
        })
        .collect();
    island.notifications.list.borrow_mut().update(items);
    let mut todo = ondaero_core::todo::TodoList::default();
    for title in [
        "Позвонить в мастерскую",
        "Купить билеты на поезд туда и обратно, лучше на утро субботы",
        "Оплатить интернет",
        "Полить цветы",
        "Записаться к врачу",
        "Забрать посылку",
        "Проверить почту",
        "Составить список покупок",
        "Вынести мусор",
        "Написать Ольге",
    ] {
        todo.add(title);
    }
    island.reminders.set_list(&todo);
    let clip = |id: u64, clip: serde_json::Value| -> ondaero_core::clipboard::ClipItem {
        from(
            json!({"id": id, "clip": clip, "app_id": "", "at_ms": now - id as i64 * 90_000, "pinned": id == 2}),
        )
    };
    let words = |id, text: &str| {
        clip(
            id,
            serde_json::to_value(ondaero_core::clipboard::Clip::Text { text: text.into() })
                .unwrap(),
        )
    };
    island.shelf.clips.set(
        vec![
            words(1, "ул. Садовая, 5, второй этаж"),
            words(2, said),
            words(3, "Код от двери меняется каждый месяц"),
            words(4, "Список: хлеб, молоко, сыр"),
            words(5, "Спасибо, увидимся завтра"),
        ],
        false,
    );
    island.shelf.transfers = (0..3)
        .map(|at| crate::transfers::Transfer {
            key: at,
            way: if at == 1 {
                crate::transfers::Way::Out
            } else {
                crate::transfers::Way::In
            },
            name: "Фотографии с дачи за лето.zip".into(),
            peer: "Телефон".into(),
            size: 48_000_000,
            done: 20_000_000,
            state: if at == 0 {
                crate::transfers::State::Going
            } else {
                crate::transfers::State::Done
            },
            path: "C:\\made-up.zip".into(),
            at: now as u64 / 1000,
            rate: 2_000_000.0,
        })
        .collect();
    let files = (0..6)
        .map(|at| {
            from(json!({"uri": format!("file:///C:/made-up/{at}.txt"),
                "name": format!("Отчёт за месяц {at}.txt"), "added_at_ms": now}))
        })
        .collect();
    island.shelf.set_items(files, "C:\\made-up-shelf");
    island.apps.on = true;
    let totals: Vec<_> = [
        "Браузер",
        "Почта",
        "Редактор с длинным именем",
        "Плеер",
        "Карты",
        "Заметки",
        "Калькулятор",
    ]
    .iter()
    .enumerate()
    .map(|(at, name)| ondaero_core::app_usage::AppTotal {
        id: format!("{at}"),
        name: (*name).into(),
        ms: 9_000_000 / (at as i64 + 1),
    })
    .collect();
    island.apps.stats.today = totals;
    island.devices.on = true;
    island.devices.radios = [Some(true), Some(true)];
    island.devices.devices = [
        ("Мышь", "input-mouse", Some(47)),
        ("Клавиатура", "input-keyboard", None),
        ("Наушники", "audio-headphones", Some(9)),
        ("Телефон", "phone", Some(100)),
    ]
    .iter()
    .map(|(name, kind, battery)| crate::devices::Device {
        id: (*name).into(),
        name: (*name).into(),
        icon: crate::devices::device_icon(kind),
        battery: *battery,
        ..Default::default()
    })
    .collect();
    let window = |label: &str, percent: f64| json!({"label": label, "percent": percent, "resets_at_ms": now + 4_000_000});
    island.usage.set(crate::usage::Usage { providers: from(json!([
        {"id": "claude", "name": "Claude", "plan": "Max", "updated_ms": now, "note": "",
            "windows": [window("Session", 42.0), window("Week", 81.0), window("Opus week", 12.0)]},
        {"id": "codex", "name": "Codex", "plan": "Plus", "updated_ms": now, "note": "",
            "windows": [window("Session", 97.0), window("Week", 20.0)]},
    ])) });
}

fn started(edge: &str) -> PathBuf {
    let home = PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap());
    let dir = super::paths::roaming();
    assert!(dir.starts_with(&home));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("settings.json"),
        json!({"language": "russian", "check_updates": false, "voice_assistant": true,
            "clipboard_history": false, "onboarding_done": true, "island_edge": edge,
            "hide_in_fullscreen": false, "open_on_hover": false, "new_song_alert": false,
            "alert_bluetooth": false, "alert_bluetooth_battery": false, "alert_power": false,
            "alert_network": false, "agent_alerts_claude": false, "agent_alerts_codex": false,
            "event_alerts": false, "capture_button": true, "devices_page": false,
            "home_cards": ["music", "calendar", "reminders", "timer", "notifications", "devices"]})
        .to_string(),
    )
    .unwrap();
    unsafe {
        super::RoInitialize(super::RO_INIT_SINGLETHREADED).unwrap();
        windows::Win32::System::Ole::OleInitialize(None).unwrap();
        let app = super::start().unwrap();
        super::APP.with(|slot| *slot.borrow_mut() = Some(app));
    }
    home
}

/// Each page at the right edge and a few at the left: pictures of them (`ONDAERO_TEST_SHOTS`), every click's place
/// within the island, and the tabs where they were on the page before.
#[test]
#[ignore = "needs a desktop: ONDAERO_TEST_HOME"]
fn every_page_fits_the_tall_tab() {
    started("right");
    let show = |name: &str, kind: Kind, more: &dyn Fn(&mut super::App)| {
        with_app(|app| {
            fill(app);
            more(app);
            app.island.show_page(kind);
            app.island
                .go(&app.graphics, State::Open, &app.settings.clone());
            app.island.changed(&app.graphics, &app.settings.clone());
        });
        run_for(700);
        // What this computer tells of itself meanwhile (no call, no song) is made up again.
        let hwnd = with_app(|app| {
            fill(app);
            more(app);
            app.island.show_page(kind);
            app.island
                .go(&app.graphics, State::Open, &app.settings.clone());
            app.island.changed(&app.graphics, &app.settings.clone());
            app.island.hwnd
        })
        .unwrap();
        run_for(700);
        with_app(|app| {
            assert_eq!(app.island.page(), kind, "{name}");
            app.island.assert_targets_within(name);
        });
        picture(name, hwnd);
    };
    let nothing = |_: &mut super::App| {};
    show("01-call", Kind::Call, &nothing);
    show("02-home", Kind::Home, &nothing);
    show("03-music", Kind::Music, &nothing);
    show("04-audio", Kind::Music, &|app| {
        if !app.island.music.audio_mode() {
            app.island.music.toggle_audio();
        }
    });
    let line = |at: i64, text: &str| json!({"time_ms": at * 9000, "text": text});
    show("05-lyrics", Kind::Music, &|app| {
        if !app.island.music.wide() {
            app.island.music.toggle_lyrics();
        }
        let song = song(true).song;
        let track = crate::lyrics::TrackQuery {
            title: song.title,
            artist: song.artist,
            album: song.album,
            length_s: 214.0,
        }
        .key();
        app.island
            .music
            .set_lyrics(Some(std::sync::Arc::new(crate::lyrics::Lyrics {
                track,
                status: crate::lyrics::Status::Synced,
                lines: (0..20)
                    .map(|at| from(line(at, "Строка для проверки, довольно длинная")))
                    .collect(),
            })));
    });
    show("06-mixer", Kind::Mixer, &nothing);
    show("07-notifications", Kind::Notifications, &nothing);
    show("08-timer", Kind::Timer, &nothing);
    show("09-timer-more", Kind::Timer, &|app| {
        app.island.timer.more = true;
    });
    show("10-tasks", Kind::Reminders, &nothing);
    for (at, tab) in [
        super::pages::shelf::Tab::Clipboard,
        super::pages::shelf::Tab::Files,
        super::pages::shelf::Tab::Transfers,
    ]
    .into_iter()
    .enumerate()
    {
        show(&format!("11-shelf{at}"), Kind::Shelf, &|app| {
            app.island.shelf.show_tab(tab);
        });
    }
    show("12-phone", Kind::Shelf, &|app| {
        let row = "1011001110001011010111001".to_owned();
        app.island
            .shelf
            .set_phone(Some(super::pages::shelf::Sharing {
                qr: vec![row; 25],
                url: "http://192.0.2.1/x".into(),
                trust: crate::share::Trust::Home,
                firewall: true,
                asking: Vec::new(),
                phones: Vec::new(),
            }));
        app.island.shelf.show_tab(super::pages::shelf::Tab::Phone);
    });
    show("13-calendar", Kind::Calendar, &nothing);
    show("14-calendar-time", Kind::Calendar, &|app| {
        app.island.calendar.time_open = true;
    });
    show("15-apps", Kind::Apps, &nothing);
    show("16-devices", Kind::Devices, &nothing);
    show("17-usage", Kind::Usage, &nothing);
    for (at, look) in [
        crate::settings::UsageLayout::Rows,
        crate::settings::UsageLayout::Columns,
    ]
    .into_iter()
    .enumerate()
    {
        show(&format!("18-usage{at}"), Kind::Usage, &|app| {
            app.island.usage.set_look(&[], look, 80, 95);
        });
    }
    show("19-reply", Kind::Reply, &nothing);
    with_app(|app| {
        let next = Settings {
            island_edge: Edge::Left,
            ..app.settings.clone()
        };
        app.adopt(next);
    });
    run_for(500);
    show("20-left", Kind::Home, &nothing);
    show("21-left-notifications", Kind::Notifications, &nothing);
    with_app(super::App::finish);
    super::APP.with(|slot| slot.borrow_mut().take());
}

/// A slider held: the island neither closes, nor turns its tab, nor shows an alert over it, wherever the pointer goes;
/// let go, or taken away, it closes as it should. And the mixer by the keys. This computer's own volume is only read and
/// put back where it is: the slider held is pressed at the level it has.
#[test]
#[ignore = "opens the island on this computer"]
fn a_held_slider_keeps_the_island() {
    use super::pages::Action;
    use super::pages::mixer::{Ask, Who};
    use super::shelf::tests::run_for;
    use super::{PRETEND, with_app};
    use crate::layout::State;
    use crate::win::pages::Kind;
    use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        PostMessageW, WM_CAPTURECHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    };

    for edge in ["top", "left", "right", "bottom"] {
        started(edge);
        let was = super::audio::volume();
        let send = |message: u32, at: (i32, i32), wparam: usize| {
            PRETEND.with(|cursor| cursor.set(Some(at)));
            with_app(|app| {
                let mut to = POINT { x: at.0, y: at.1 };
                unsafe {
                    if message != WM_MOUSEWHEEL {
                        let _ =
                            windows::Win32::Graphics::Gdi::ScreenToClient(app.island.hwnd, &mut to);
                    }
                    let place = LPARAM((((to.y & 0xFFFF) << 16) | (to.x & 0xFFFF)) as isize);
                    PostMessageW(Some(app.island.hwnd), message, WPARAM(wparam), place).unwrap();
                }
            });
            run_for(60);
        };
        let state = || with_app(|app| app.island.state).unwrap();
        let open = || {
            for _ in 0..20 {
                with_app(|app| {
                    if app.island.state != State::Open || app.island.page() != Kind::Mixer {
                        app.open_on(Kind::Mixer);
                    }
                });
                run_for(700);
                let at = super::shelf::tests::find(|action| {
                    matches!(action, Action::Mixer(Ask::Level(Who::Output, _)))
                });
                if let Some(at) = at {
                    return (at.x, at.y);
                }
            }
            panic!("{edge}: no slider, {:?}", state());
        };
        let Some(was) = was else {
            eprintln!("no sound output here");
            with_app(super::App::finish);
            super::APP.with(|slot| slot.borrow_mut().take());
            return;
        };
        let mut lost = 0;
        let mut rounds = vec![true, false];
        while let Some(taken) = rounds.pop() {
            let at = open();
            // Where the slider stands now, so that nothing gets louder.
            let now = if was.muted { 0.0 } else { was.level };
            let x = with_app(|app| {
                let inner = |x: i32| app.island.screen_to_inner(POINT { x, y: at.1 }).x;
                let off = |x: i32| {
                    let level = app.island.mixer.level_at(&Who::Output, f64::from(inner(x)));
                    ((level - now).abs() * 1e6) as i64
                };
                (at.0 - 600..at.0 + 600).min_by_key(|x| (off(*x), (x - at.0).abs()))
            });
            let at = (x.flatten().unwrap(), at.1);
            // Straight away from the island, whichever edge it is at.
            let display = with_app(|app| app.island.display).unwrap();
            let far = if edge == "bottom" {
                display.top + 5
            } else {
                display.bottom - 5
            };
            let far = (at.0, far);
            send(WM_MOUSEMOVE, at, 0);
            send(WM_LBUTTONDOWN, at, 1);
            send(WM_MOUSEMOVE, far, 1);
            run_for(900);
            // No button of this computer's is down: Windows may take the capture back, and it closes then. So it
            // does on Esc, pressed by whoever works here meanwhile. Again.
            let by = super::island::CLOSED_BY.with(|by| by.get());
            let escaped =
                state() != State::Open && by.is_some_and(|by| by.file().ends_with("shortcuts.rs"));
            if escaped || with_app(|app| app.slide.is_none()).unwrap() {
                eprintln!("{edge}: taken away, by Esc: {escaped}");
                send(WM_LBUTTONUP, far, 0);
                lost += 1;
                assert!(lost < 6, "{edge}: never held");
                rounds.push(taken);
                super::audio::set_level(was.level);
                super::audio::set_muted(was.muted);
                run_for(1500);
                assert_ne!(state(), State::Open, "{edge}: left open");
                continue;
            }
            assert_eq!(state(), State::Open, "{edge}: closed while held, {by:?}");
            // The wheel and an alert meanwhile.
            send(WM_MOUSEWHEEL, at, 120 << 16);
            with_app(|app| {
                app.post(super::alert::Alert {
                    key: "test",
                    title: "Проба".into(),
                    millis: 1_000,
                    ..Default::default()
                });
            });
            run_for(300);
            assert_eq!(state(), State::Open, "{edge}: an alert took its place");
            assert_eq!(with_app(|app| app.island.page()), Some(Kind::Mixer));
            PRETEND.with(|cursor| cursor.set(Some(far)));
            if taken {
                send(WM_CAPTURECHANGED, far, 0);
            } else {
                send(WM_LBUTTONUP, far, 0);
            }
            assert!(with_app(|app| app.slide.is_none()).unwrap());
            run_for(1500);
            assert_ne!(state(), State::Open, "{edge}: left open, taken {taken}");
            run_for(1500);
            // Back where this computer had it.
            super::audio::set_level(was.level);
            super::audio::set_muted(was.muted);
        }
        // By the keys: whose volume, and louder or softer by 5%.
        open();
        with_app(|app| app.keys_open = true);
        let key = |key: u16| with_app(|app| app.island_key(key, false)).unwrap();
        assert!(key(0x28), "{edge}: Down");
        assert_eq!(
            with_app(|app| app.island.mixer.chosen_or_first()),
            Some(Who::Output)
        );
        // (Muted, it would be heard again.)
        if !was.muted && was.level > 0.05 {
            assert!(key(0x25));
            let changed = super::audio::volume().unwrap().level;
            let less = was.level - changed;
            assert!((less - 0.05).abs() < 0.011, "{} {changed}", was.level);
            assert!(key(0x27));
        }
        super::audio::set_level(was.level);
        super::audio::set_muted(was.muted);
        PRETEND.with(|cursor| cursor.set(None));
        with_app(super::App::finish);
        super::APP.with(|slot| slot.borrow_mut().take());
        run_for(600);
    }
}

/// The pointer at each edge: past the island it opens nothing; resting on it, it opens; over what the island holds and
/// from tab to tab it stays open, its tabs where they were; gone for a moment it stays, gone for good it closes. The
/// pointer is a made-up one: this computer's own is not moved.
fn pointer_at(edge: &str) {
    use super::pages::Action;
    use super::shelf::tests::{find, run_for};
    use super::{PRETEND, WM_MOUSELEAVE, with_app};
    use crate::layout::State;
    use crate::win::pages::Kind;
    use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
    use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_MOUSEMOVE};

    for still in [false, true] {
        let name = format!("{edge}, less motion: {still}");
        started(edge);
        with_app(|app| {
            let next = crate::settings::Settings {
                open_on_hover: true,
                hover_tabs: true,
                ..app.settings.clone()
            };
            app.adopt(next);
            // As with Windows' animation effects turned off.
            app.island.animations = !still;
        });
        let state = || with_app(|app| app.island.state).unwrap();
        let by = || super::island::CLOSED_BY.with(|by| by.get());
        let post = |message: u32, at: (i32, i32)| {
            PRETEND.with(|cursor| cursor.set(Some(at)));
            with_app(|app| unsafe {
                let mut to = POINT { x: at.0, y: at.1 };
                let _ = ScreenToClient(app.island.hwnd, &mut to);
                let place = LPARAM((((to.y & 0xFFFF) << 16) | (to.x & 0xFFFF)) as isize);
                PostMessageW(Some(app.island.hwnd), message, WPARAM(0), place).unwrap();
            });
        };
        let onto = |at| post(WM_MOUSEMOVE, at);
        let far = with_app(|app| {
            let all = app.island.display;
            let middle = i32::midpoint(all.top, all.bottom);
            (i32::midpoint(all.left, all.right), middle)
        })
        .unwrap();
        let off = || post(WM_MOUSELEAVE, far);
        // The island's shape on the screen: left, top, right, bottom.
        let shape = || {
            with_app(|app| {
                let all = app.island.shape_box().unwrap();
                let corner = |x, y| {
                    let mut at = app.island.outer(POINT { x, y });
                    unsafe {
                        let _ = ClientToScreen(app.island.hwnd, &mut at);
                    }
                    at
                };
                let (a, b) = (corner(all.left, all.top), corner(all.right, all.bottom));
                [a.x, a.y, b.x, b.y]
            })
            .unwrap()
        };
        let middle = |r: [i32; 4]| (i32::midpoint(r[0], r[2]), i32::midpoint(r[1], r[3]));
        off();
        run_for(1500);
        assert_eq!(state(), State::Closed, "{name}");
        let rest = middle(shape());

        // Past it.
        for _ in 0..3 {
            onto(rest);
            run_for(30);
            off();
            run_for(400);
            assert_eq!(state(), State::Closed, "{name}: opened in passing");
        }
        // Resting on it.
        onto(rest);
        run_for(1500);
        assert_eq!(state(), State::Open, "{name}: not opened");

        // Over all it holds, edge to edge. What the pointer passes may turn the page, and never closes it.
        let held = shape();
        let across = |part: i32, of: i32| held[0] + (held[2] - held[0]) * part / of;
        let down = |part: i32, of: i32| held[1] + (held[3] - held[1]) * part / of;
        for row in 1..8 {
            for column in 1..12 {
                onto((across(column, 12), down(row, 8)));
                run_for(20);
                assert_eq!(state(), State::Open, "{name}: {column} {row}, {:?}", by());
            }
        }
        // Tab after tab. At the side each stays where it was; at the top and the bottom the open one spells its
        // name and the others move for it, but never another under a hand that rests.
        let pages = if still || edge != "top" {
            vec![Kind::Shelf, Kind::Mixer, Kind::Notifications, Kind::Home]
        } else {
            let all = [Kind::Home, Kind::Shelf, Kind::Mixer, Kind::Notifications];
            let pairs = all
                .iter()
                .flat_map(|from| all.iter().map(move |to| [*from, *to]));
            pairs
                .filter(|[from, to]| from != to)
                .flatten()
                .collect::<Vec<_>>()
        };
        let place = |kind: Kind| {
            let at = find(|action| matches!(action, Action::Tab(one) if *one == kind));
            at.map(|at| (at.x, at.y))
        };
        let mut strayed = Vec::new();
        onto(middle(shape()));
        run_for(600);
        for from in pages {
            let at = place(from).unwrap_or_else(|| {
                let all = Kind::ALL.map(|kind| (kind, place(kind)));
                let page = with_app(|app| (app.island.page(), app.island.moving()));
                let state = state();
                panic!(
                    "{name}: no tab {from:?}, {state:?} {page:?} {:?} {all:?}",
                    shape()
                )
            });
            let was = with_app(|app| app.island.page()).unwrap();
            let hand = (at.0 + 14, at.1 + 14);
            onto(hand);
            run_for(450);
            assert_eq!(state(), State::Open, "{name}: {from:?}, {:?}", by());
            let page = with_app(|app| app.island.page()).unwrap();
            assert_eq!(page, from, "{name}");
            onto((hand.0 + 1, hand.1));
            run_for(450);
            let after = with_app(|app| app.island.page()).unwrap();
            if after != from {
                strayed.push((was, from, after));
                // Nothing can be found while the pages slide.
                onto(middle(shape()));
                run_for(700);
                continue;
            }
            let now = place(from).unwrap();
            let moved = (now.0 - at.0).abs().max((now.1 - at.1).abs());
            // Found every 4 pixels.
            assert!(
                moved <= 4 || matches!(edge, "top" | "bottom"),
                "{name}: {from:?} moved from {at:?} to {now:?}"
            );
            // From the tab into the page.
            onto(middle(shape()));
            run_for(300);
            assert_eq!(state(), State::Open, "{name}: into {from:?}, {:?}", by());
        }
        assert!(
            strayed.is_empty(),
            "{name}: turned on under a hand that rests: {strayed:?}"
        );
        // Off for a moment, and back.
        off();
        run_for(120);
        onto(middle(shape()));
        run_for(700);
        assert_eq!(state(), State::Open, "{name}: a slip closed it, {:?}", by());
        // Gone.
        off();
        run_for(1600);
        assert_eq!(state(), State::Closed, "{name}: left open");
        PRETEND.with(|cursor| cursor.set(None));
        with_app(super::App::finish);
        super::APP.with(|slot| slot.borrow_mut().take());
        run_for(600);
    }
}

#[test]
#[ignore = "opens the island on this computer"]
fn the_pointer_opens_and_keeps_the_island_at_the_top() {
    pointer_at("top");
}

#[test]
#[ignore = "opens the island on this computer"]
fn the_pointer_opens_and_keeps_the_island_at_the_left() {
    pointer_at("left");
}

#[test]
#[ignore = "opens the island on this computer"]
fn the_pointer_opens_and_keeps_the_island_at_the_right() {
    pointer_at("right");
}

#[test]
#[ignore = "opens the island on this computer"]
fn the_pointer_opens_and_keeps_the_island_at_the_bottom() {
    pointer_at("bottom");
}

/// A task's reminder on the island: Done ticks the task, Undo takes it back, and put off it is told again.
#[test]
#[ignore = "needs a desktop: ONDAERO_TEST_HOME"]
fn a_reminder_is_answered_on_the_island() {
    started("top");
    let app = |run: &mut dyn FnMut(&mut super::App)| {
        with_app(|app| run(app)).unwrap();
        run_for(700);
    };
    let words = || {
        with_app(|app| {
            let shown = app.island.alerts.shown.as_ref()?;
            let buttons = shown.decision.as_ref().map(|one| {
                let labels = one.buttons.iter().map(|one| one.label.clone());
                labels.collect::<Vec<_>>().join(" ")
            });
            Some((shown.key, shown.title.clone(), buttons.unwrap_or_default()))
        })
        .flatten()
    };
    let mut id = 0;
    app(&mut |app| {
        let board = app.planner_mut();
        let list = board.lists[0].id;
        id = board.add("Позвонить в банк", list, 0, None, false).unwrap();
        app.device_notice(id);
    });
    let done = || with_app(|app| app.planner_mut().task(id).unwrap().done).unwrap();
    let (key, title, buttons) = words().unwrap();
    assert_eq!((key, title.as_str()), ("task-reminder", "Позвонить в банк"));
    assert_eq!(buttons, "Open Done In 10 minutes");

    app(&mut |app| app.decide(1));
    assert!(done());
    assert_eq!(words().unwrap().0, "task-done");
    app(&mut |app| app.decide(0));
    assert!(!done());

    app(&mut |app| app.device_notice(id));
    app(&mut |app| app.decide(2));
    assert!(words().is_none(), "{:?}", words());
    app(&mut |app| app.later_now());
    assert_eq!(words().unwrap().2, "Open Done In 10 minutes");
    // Ticked off elsewhere before it came back: said no more.
    app(&mut |app| app.decide(2));
    app(&mut |app| app.planner_mut().task_mut(id).unwrap().done = true);
    app(&mut |app| app.later_now());
    assert!(words().is_none(), "{:?}", words());

    with_app(super::App::finish);
    super::APP.with(|slot| slot.borrow_mut().take());
    run_for(600);
}

/// Files on the Shelf as Explorer brings and takes them: several at once, once each, and none when they do not all
/// fit; a drag given up leaves nothing; they are there after a restart; taken into a folder they are copies, whatever
/// key is held, and the files themselves stay where they were. Real files and a real folder, in the test's own home.
#[test]
#[ignore = "opens the island on this computer"]
fn the_shelf_takes_and_gives_files() {
    super::shelf::tests::files_come_and_go(started);
}
