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

/// A reminder of this computer's own task rings with no hub; one told late says when it was, and how many others were
/// missed.
#[test]
#[ignore = "needs a desktop: ONDAERO_TEST_HOME"]
fn a_reminder_rings_without_a_hub_and_late() {
    use crate::planner::{Remind, Repeat};
    started("top");
    let shown = || {
        with_app(|app| {
            let shown = app.island.alerts.shown.as_ref()?;
            Some((shown.key, shown.title.clone(), shown.subtitle.clone()))
        })
        .flatten()
    };
    let wait = |title: &str| {
        for _ in 0..100 {
            if let Some(one) = shown().filter(|one| one.1 == title) {
                return one;
            }
            run_for(100);
        }
        panic!("{title}: {:?}", shown());
    };
    // A minute has just begun or is about to: the task is set to the next one, and the look is told it is that time.
    let mut id = 0;
    let at = super::tasks_hub::at_of(super::now_ms() + 60_000).unwrap();
    with_app(|app| {
        let board = app.planner_mut();
        let list = board.local_lists()[0];
        id = board.add("Таблетки", list, 0, None, false).unwrap();
        board.task_mut(id).unwrap().remind = Some(Remind {
            at,
            repeat: Repeat::Daily,
            before: None,
        });
        app.tasks_tell();
    });
    run_for(300);
    assert!(shown().is_none(), "{:?}", shown());
    let started = Instant::now();
    while shown().is_none() && started.elapsed() < Duration::from_secs(64) {
        run_for(200);
    }
    let (key, title, words) = shown().unwrap();
    assert_eq!(
        (key, title.as_str(), words.as_str()),
        ("reminder", "Таблетки", "Reminder")
    );
    let next = with_app(|app| app.planner_mut().task(id).unwrap().remind.unwrap().at).unwrap();
    assert_eq!(next.day, at.day.add(1));
    with_app(|app| app.decide(1));
    run_for(700);
    with_app(super::App::alert_done);
    run_for(700);

    // From the hub, two days late.
    with_app(|app| {
        let board = app.planner_mut();
        let list = board.local_lists()[0];
        let id = board.add("Банк", list, 0, None, false).unwrap();
        board.task_mut(id).unwrap().hub = "t1".into();
        let was = super::now_ms() - 2 * 86_400_000;
        app.task_reminder("Банк", "t1", Some(was), Some(2));
    });
    let (key, _, words) = wait("Банк");
    assert_eq!(key, "reminder");
    assert!(
        words.starts_with("Напоминание \u{b7} ") && words.ends_with("\u{b7} ещё пропущено: 2"),
        "{words}"
    );
    run_for(900);
    picture("reminder-late", with_app(|app| app.island.hwnd).unwrap());

    with_app(super::App::finish);
    super::APP.with(|slot| slot.borrow_mut().take());
    run_for(600);
}

/// A screen reader, that asked nothing of the island, hears the reminder on it, finds its buttons where they are drawn
/// and presses one. As Windows hands it over: from the whole desktop, not from the island's own window.
#[test]
#[ignore = "opens the island on this computer"]
fn a_reminder_is_heard_and_answered() {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::UI::Accessibility::*;
    use windows::core::{BSTR, Ref, Result, implement};

    #[implement(IUIAutomationNotificationEventHandler)]
    struct Told(std::sync::mpsc::Sender<String>);
    impl IUIAutomationNotificationEventHandler_Impl for Told_Impl {
        fn HandleNotificationEvent(
            &self,
            _: Ref<IUIAutomationElement>,
            _: NotificationKind,
            _: NotificationProcessing,
            words: &BSTR,
            _: &BSTR,
        ) -> Result<()> {
            let _ = self.0.send(String::from_utf16_lossy(words));
            Ok(())
        }
    }

    for edge in ["top", "right", "bottom", "left"] {
        started(edge);
        let at = with_app(|app| app.island.hwnd.0 as isize).unwrap();
        let (told, heard) = std::sync::mpsc::channel::<String>();
        let (ready, listens) = std::sync::mpsc::channel();
        let (go, shown) = std::sync::mpsc::channel::<()>();
        let (seen, saw) = std::sync::mpsc::channel();
        let (press, pressed) = std::sync::mpsc::channel::<()>();
        let client = std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let all: IUIAutomation5 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap();
            let told: IUIAutomationNotificationEventHandler = Told(told).into();
            let desktop = all.GetRootElement().unwrap();
            all.AddNotificationEventHandler(&desktop, TreeScope_Subtree, None, &told)
                .unwrap();
            ready.send(()).unwrap();
            shown.recv().unwrap();
            let island = all.ElementFromHandle(super::HWND(at as *mut _)).unwrap();
            let everything = all.CreateTrueCondition().unwrap();
            let there = island.FindAll(TreeScope_Children, &everything).unwrap();
            let mut names = Vec::new();
            let mut places = Vec::new();
            let mut done = None;
            for i in 0..there.Length().unwrap() {
                let one = there.GetElement(i).unwrap();
                let name = String::from_utf16_lossy(&one.CurrentName().unwrap());
                if one.CurrentControlType().unwrap() == UIA_ButtonControlTypeId {
                    let r = one.CurrentBoundingRectangle().unwrap();
                    places.push(((r.left + r.right) / 2, (r.top + r.bottom) / 2));
                }
                if name == "Готово" {
                    done = Some(one.clone());
                }
                names.push(name);
            }
            seen.send((names, places)).unwrap();
            pressed.recv().unwrap();
            let press: IUIAutomationInvokePattern = done
                .unwrap()
                .GetCurrentPatternAs(UIA_InvokePatternId)
                .unwrap();
            press.Invoke().unwrap();
            std::thread::sleep(Duration::from_millis(1500));
            all.RemoveAllEventHandlers().unwrap();
        });
        while listens.try_recv().is_err() {
            run_for(50);
        }
        run_for(500);
        let id = with_app(|app| {
            let board = app.planner_mut();
            let list = board.lists[0].id;
            let id = board.add("Позвонить в банк", list, 0, None, false).unwrap();
            app.device_notice(id);
            id
        })
        .unwrap();
        run_for(900);
        go.send(()).unwrap();
        let (names, places) = loop {
            run_for(50);
            if let Ok(all) = saw.try_recv() {
                break all;
            }
            assert!(!client.is_finished(), "{edge}");
        };
        for (i, (x, y)) in places.into_iter().enumerate() {
            let hit = with_app(|app| {
                let at = app.island.screen_to_inner(super::POINT { x, y });
                app.island.hit(at.x, at.y)
            });
            let hit = hit.flatten();
            assert!(
                matches!(hit, Some(super::pages::Action::Decide(n)) if n == i),
                "{edge} {i} {hit:?}"
            );
        }
        press.send(()).unwrap();
        while !client.is_finished() {
            run_for(50);
        }
        client.join().unwrap();
        assert_eq!(names.len(), 4, "{names:?}");
        assert!(names[0].starts_with("Позвонить в банк"), "{names:?}");
        assert_eq!(names[1..], ["Открыть", "Готово", "Через 10 минут"]);
        assert!(with_app(|app| app.planner_mut().task(id).unwrap().done).unwrap());
        let heard: Vec<String> = heard.try_iter().collect();
        let first = heard.iter().filter(|s| **s == names[0]).count();
        // (From the same process Windows may hand each over more than once: all of them as often.)
        let done = heard.len() - first;
        assert!(first > 0 && done == first, "{heard:?}");

        with_app(super::App::finish);
        super::APP.with(|slot| slot.borrow_mut().take());
        run_for(600);
    }
}

/// Files on the Shelf as Explorer brings and takes them: several at once, once each, and none when they do not all
/// fit; a drag given up leaves nothing; they are there after a restart; taken into a folder they are copies, whatever
/// key is held, and the files themselves stay where they were. Real files and a real folder, in the test's own home.
#[test]
#[ignore = "opens the island on this computer"]
fn the_shelf_takes_and_gives_files() {
    super::shelf::tests::files_come_and_go(started);
}

/// The island on every display of this computer (two at least), at each edge.
#[test]
#[ignore = "opens the island on this computer, needs two displays"]
fn the_island_works_on_every_display() {
    for edge in ["top", "left", "right", "bottom"] {
        super::shelf::tests::works_on_every_display(edge, started);
    }
}

/// A large file saved from the Shelf into Downloads, by presses, with the island at each edge.
#[test]
#[ignore = "opens the island on this computer"]
fn a_save_from_the_shelf_is_seen_and_stopped() {
    for edge in ["top", "left", "right", "bottom"] {
        super::shelf::tests::a_save_is_seen_and_stopped(edge, started);
    }
}

/// Real programs with sound (silent ones, started here) come to the mixer and go while it shows: one row each, at the
/// level Windows has; changed elsewhere, the page follows; one gone under a held slider harms nothing; what is set for
/// one output never lands on another. This computer's own apps are left as they are, its volume put back.
#[test]
#[ignore = "opens the island on this computer, and starts programs with silent sound"]
fn apps_come_to_the_mixer_and_go() {
    use super::pages::Action;
    use super::pages::mixer::{Ask, Who};
    use super::shelf::tests::{find, picture, run_for};
    use super::{PRETEND, audio, with_app};
    use crate::layout::State;
    use crate::win::pages::Kind;
    use std::process::{Child, Command, Stdio};
    use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };

    const ONE: &str = "ondaero-sound-one.exe";
    const TWO: &str = "ondaero-sound-two.exe";
    let home = started("top");
    let (Some(was), Some(_)) = (audio::volume(), audio::output_id()) else {
        eprintln!("no sound output here");
        with_app(super::App::finish);
        super::APP.with(|slot| slot.borrow_mut().take());
        return;
    };
    let run = |name: &str| -> Child {
        let exe = home.join(name);
        if !exe.exists() {
            std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        }
        Command::new(exe)
            .args([
                "--ignored",
                "--exact",
                "win::audio::tests::a_silent_program",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    };
    let quit = |mut child: Child| {
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
    };
    let rows = || {
        with_app(|app| {
            let apps = app.island.mixer.apps.iter();
            apps.map(|a| (a.key.clone(), a.level, a.muted))
                .collect::<Vec<_>>()
        })
        .unwrap()
    };
    let row = |key: &str| {
        let all = rows();
        let mut of = all.into_iter().filter(|(k, ..)| k == key);
        let first = of.next();
        assert!(of.next().is_none(), "{key} twice");
        first.map(|(_, level, muted)| (level, muted))
    };
    let others = || {
        let mut all = rows();
        all.retain(|(key, ..)| key != ONE && key != TWO);
        all
    };
    // Without asking for it: the page looks by itself.
    let until = |what: &str, done: &dyn Fn() -> bool| {
        for _ in 0..30 {
            if done() {
                return;
            }
            run_for(100);
        }
        panic!("{what}: {:?}", rows());
    };
    let near = |a: f64, b: f64| (a - b).abs() < 0.011;
    let open = || with_app(|app| (app.island.state, app.island.page())).unwrap();
    // The pointer, made up, rests on the island, so that it stays.
    let show = || {
        with_app(|app| app.open_on(Kind::Mixer));
        run_for(900);
        assert_eq!(open(), (State::Open, Kind::Mixer));
    };
    show();
    let mine = others();

    let (one, two) = (run(ONE), run(TWO));
    until("not come", &|| row(ONE).is_some() && row(TWO).is_some());
    let again = run(ONE);
    until("not both", &|| audio::tests::levels_of(ONE).len() == 2);
    run_for(1700);
    assert!(row(ONE).is_some());
    assert_eq!(others(), mine);
    // Its level is set for both of its processes, and for nobody else.
    with_app(|app| app.mixer_ask(Ask::Level(Who::App(ONE.into()), 0.4)));
    assert!(near(row(ONE).unwrap().0, 0.4));
    assert!(audio::tests::levels_of(ONE).iter().all(|l| near(*l, 0.4)));
    // Changed elsewhere (Windows' own mixer): followed.
    audio::set_app_level(TWO, 0.3);
    until("not followed", &|| near(row(TWO).unwrap().0, 0.3));
    with_app(|app| app.mixer_ask(Ask::Mute(Who::App(TWO.into()))));
    assert!(row(TWO).unwrap().1);
    with_app(|app| app.mixer_ask(Ask::Mute(Who::App(TWO.into()))));
    let (level, muted) = row(TWO).unwrap();
    assert!(near(level, 0.3) && !muted, "its level was kept");
    assert_eq!(others(), mine);

    let send = |message: u32, at: (i32, i32), held: usize| {
        PRETEND.with(|cursor| cursor.set(Some(at)));
        with_app(|app| {
            let mut to = POINT { x: at.0, y: at.1 };
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(app.island.hwnd, &mut to);
                let place = LPARAM((((to.y & 0xFFFF) << 16) | (to.x & 0xFFFF)) as isize);
                PostMessageW(Some(app.island.hwnd), message, WPARAM(held), place).unwrap();
            }
        });
        run_for(60);
    };
    // Chosen by the keys, its row is on show.
    let choose = |key: &str| {
        with_app(|app| {
            app.island.mixer.unchoose();
            for _ in 0..=app.island.mixer.apps.len() {
                app.island.mixer.choose_next(true);
                if app.island.mixer.chosen_or_first() == Who::App(key.into()) {
                    break;
                }
            }
            app.redraw();
        });
        run_for(200);
        assert_eq!(
            with_app(|app| app.island.mixer.chosen_or_first()),
            Some(Who::App(key.into()))
        );
    };
    let slider = |who: Who| {
        let at = find(|action| matches!(action, Action::Mixer(Ask::Level(w, _)) if *w == who));
        at.map(|at| (at.x + 40, at.y + 8))
            .unwrap_or_else(|| panic!("{who:?}: no slider, {:?}", open()))
    };
    // Gone while its slider is held and while the keys are on it.
    choose(ONE);
    picture("mixer-apps", with_app(|app| app.island.hwnd).unwrap());
    show();
    choose(ONE);
    let at = slider(Who::App(ONE.into()));
    send(WM_MOUSEMOVE, at, 0);
    send(WM_LBUTTONDOWN, at, 1);
    let set = row(ONE).unwrap().0;
    assert!(!near(set, 0.4), "the slider did not move it");
    quit(one);
    quit(again);
    for step in 0..30 {
        send(WM_MOUSEMOVE, (at.0 + step, at.1), 1);
    }
    until("not gone", &|| row(ONE).is_none());
    send(WM_LBUTTONUP, at, 0);
    assert_eq!(open(), (State::Open, Kind::Mixer));
    assert_eq!(
        with_app(|app| app.island.mixer.chosen_or_first()),
        Some(Who::Output)
    );
    assert!(near(row(TWO).unwrap().0, 0.3));
    assert_eq!(others(), mine);

    // The output's own: changed elsewhere it is followed at once. (Muted, it would be heard again.)
    if !was.muted && was.level > 0.05 {
        audio::set_level(was.level - 0.02);
        run_for(400);
        let now = with_app(|app| app.island.mixer.master.unwrap().level).unwrap();
        audio::set_level(was.level);
        assert!(near(now, was.level - 0.02), "{now} {}", was.level);
        run_for(400);
    }
    // Held as another output takes over: the slider is let go of, and the new one is not touched.
    let from = slider(Who::Output);
    let level = if was.muted { 0.0 } else { was.level };
    let here = (from.0 - 600..from.0 + 600).min_by_key(|x| {
        let at = with_app(|app| {
            let x = app.island.screen_to_inner(POINT { x: *x, y: from.1 }).x;
            app.island.mixer.level_at(&Who::Output, f64::from(x))
        });
        (
            ((at.unwrap() - level).abs() * 1e6) as i64,
            (x - from.0).abs(),
        )
    });
    let here = (here.unwrap(), from.1);
    send(WM_MOUSEMOVE, here, 0);
    send(WM_LBUTTONDOWN, here, 1);
    let held = audio::volume().unwrap();
    let kept = with_app(|app| {
        app.slide_on = Some("another output".into());
        app.slide.is_some()
    });
    send(WM_MOUSEMOVE, from, 1);
    let after = audio::volume().unwrap();
    let let_go = with_app(|app| app.slide.is_none());
    send(WM_LBUTTONUP, from, 0);
    audio::set_level(was.level);
    audio::set_muted(was.muted);
    assert_eq!((kept, let_go), (Some(true), Some(true)));
    assert_eq!(after, held);
    assert!(near(held.level, was.level) || was.muted);

    // Back to what a new program has, and gone.
    audio::set_app_level(TWO, 1.0);
    let one = run(ONE);
    until("not come again", &|| row(ONE).is_some());
    audio::set_app_level(ONE, 1.0);
    quit(one);
    quit(two);
    until("left behind", &|| row(ONE).is_none() && row(TWO).is_none());
    assert_eq!(others(), mine);
    PRETEND.with(|cursor| cursor.set(None));
    with_app(super::App::finish);
    super::APP.with(|slot| slot.borrow_mut().take());
    run_for(600);
    for name in [ONE, TWO] {
        std::fs::remove_file(home.join(name)).unwrap();
    }
}

/// The notifications' page on made-up ones, at the top and at the side: empty, and long; scrolled, what is read
/// stays in its place as others come and go; each is put away alone, and the page stays open meanwhile.
#[test]
#[ignore = "opens the island on this computer"]
fn the_notifications_page_keeps_its_place() {
    for edge in ["top", "left", "right", "bottom"] {
        super::notifications::tests::the_page(edge, started);
    }
}

/// What comes while someone writes on the island, the pointer away: a notification, a task's and a timed
/// reminder, many new tasks. The page stays, every letter lands in the field, the field stays in sight; the rest waits.
#[test]
#[ignore = "opens the island on this computer"]
fn what_comes_does_not_stop_the_typing() {
    use super::PRETEND;
    use super::pages::{Action, Kind, reminders};
    use super::shelf::tests::{find, run_for};
    use crate::layout::State;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CHAR};

    for edge in ["top", "left", "right", "bottom"] {
        PRETEND.with(|cursor| cursor.set(Some((5, 700))));
        started(edge);
        let field = (Kind::Reminders, reminders::NEW);
        with_app(|app| {
            // (The edges share one home: the kettle of the one before is over.)
            app.island.alerts.clear();
            app.todo_add("Первая").unwrap();
            app.open_on(Kind::Reminders);
            app.type_by_messages(field);
            app.island.reminders.reveal_new();
            app.redraw();
        });
        run_for(900);
        let text = "Купить хлеб и молоко";
        let mut kettle = None;
        let in_sight =
            || find(|a| *a == Action::Reminders(reminders::Ask::Field(reminders::NEW))).is_some();
        let why = with_app(|app| {
            let by = super::island::CLOSED_BY.with(|by| by.get());
            (app.island.state, app.island.page(), app.typed(field), by)
        });
        assert!(in_sight(), "{edge}: not there to begin with: {why:?}");
        for (at, letter) in text.encode_utf16().enumerate() {
            with_app(|app| {
                match at {
                    3 => app.notices_for_test("Почта"),
                    6 => app.task_reminder("Позвонить", "нет-такой", None, None),
                    9 => {
                        for n in 0..20 {
                            app.todo_add(&format!("Пришла {n}")).unwrap();
                        }
                    }
                    10 => app.agents_post(
                        super::alert::Alert {
                            key: "agent-ask",
                            id: "спросил".into(),
                            title: "Claude Code".into(),
                            millis: 60_000,
                            ..Default::default()
                        },
                        true,
                    ),
                    12 => {
                        kettle = app.remind("Чайник", 0);
                    }
                    _ => {}
                }
                unsafe {
                    PostMessageW(
                        Some(app.island.hwnd),
                        WM_CHAR,
                        WPARAM(usize::from(letter)),
                        LPARAM(0),
                    )
                    .unwrap();
                }
            });
            run_for(60);
        }
        run_for(900);
        let (state, page, typed) =
            with_app(|app| (app.island.state, app.island.page(), app.typed(field))).unwrap();
        assert_eq!((state, page), (State::Open, Kind::Reminders), "{edge}");
        assert_eq!(typed.as_deref(), Some(text), "{edge}");
        // The assistant's question is not lost: it waits for the island to close.
        let asks = with_app(|app| app.island.alerts.of("agent-ask").count());
        assert_eq!(asks, Some(1), "{edge}");
        super::shelf::tests::picture(
            &format!("typing-{edge}"),
            with_app(|app| app.island.hwnd).unwrap(),
        );
        assert!(in_sight(), "{edge}: the field went out of sight");
        with_app(|app| {
            app.stop_typing(true);
            assert!(app.reminder_cancel(kettle.unwrap()), "{edge}");
        });
        run_for(200);
        PRETEND.with(|cursor| cursor.set(None));
        with_app(super::App::finish);
        super::APP.with(|slot| slot.borrow_mut().take());
        run_for(600);
    }
}

/// A task is renamed on the island while the list changes: those above it go, others come, its own name changes
/// elsewhere. The field stays in sight and keeps every letter; a name not touched does not undo the other one.
#[test]
#[ignore = "opens the island on this computer"]
fn a_task_is_renamed_while_the_list_changes() {
    use super::PRETEND;
    use super::pages::{Action, Kind, reminders};
    use super::shelf::tests::{find, run_for};
    use crate::layout::State;

    let field = (Kind::Reminders, reminders::RENAME);
    let in_sight =
        || find(|a| *a == Action::Reminders(reminders::Ask::Field(reminders::RENAME))).is_some();
    // Typed in, the island stays open with the pointer away; the one renamed may be past the list's edge.
    let start = |app: &mut super::App, id: u64| {
        assert!(app.island.reminders.start_rename(id));
        app.type_by_messages(field);
        app.redraw();
    };
    for edge in ["top", "left", "right", "bottom"] {
        PRETEND.with(|cursor| cursor.set(Some((5, 700))));
        started(edge);
        let (above, one) = with_app(|app| {
            app.island.alerts.clear();
            let above: Vec<u64> = (0..14)
                .map(|n| app.todo_add(&format!("Выше {n}")).unwrap())
                .collect();
            let one = app.todo_add("Старое имя").unwrap();
            app.open_on(Kind::Reminders);
            start(app, one);
            (above, one)
        })
        .unwrap();
        run_for(900);
        let why = with_app(|app| {
            let by = super::island::CLOSED_BY.with(|by| by.get());
            let page = &app.island.reminders;
            (
                app.island.state,
                app.island.page(),
                page.open_items().len(),
                app.typed(field),
                by,
            )
        });
        assert!(in_sight(), "{edge}: not there to begin with: {why:?}");
        with_app(|app| {
            let typing = app.island.reminders.field_mut(reminders::RENAME).unwrap();
            typing.edit.set_text("Новое имя");
            for id in &above[..12] {
                app.todo_remove(*id);
            }
            for n in 0..20 {
                app.todo_add(&format!("Ниже {n}")).unwrap();
            }
        });
        run_for(600);
        assert!(in_sight(), "{edge}: the field went out of sight");
        let (state, typed) = with_app(|app| (app.island.state, app.typed(field))).unwrap();
        assert_eq!(
            (state, typed.as_deref()),
            (State::Open, Some("Новое имя")),
            "{edge}"
        );
        let name = || {
            with_app(|app| {
                let all = app.island.reminders.open_items();
                all.iter().find(|i| i.id == one).unwrap().title.clone()
            })
            .unwrap()
        };
        // Left, then opened again and left as it is; meanwhile it got another name elsewhere.
        with_app(|app| {
            app.stop_typing(true);
            start(app, one);
        });
        assert_eq!(name(), "Новое имя", "{edge}");
        with_app(|app| {
            app.todo_rename(one, "Имя из окна задач");
            app.stop_typing(true);
        });
        assert_eq!(name(), "Имя из окна задач", "{edge}");
        with_app(|app| {
            let all: Vec<u64> = app
                .island
                .reminders
                .open_items()
                .iter()
                .map(|i| i.id)
                .collect();
            all.into_iter().for_each(|id| _ = app.todo_remove(id));
        });
        PRETEND.with(|cursor| cursor.set(None));
        with_app(super::App::finish);
        super::APP.with(|slot| slot.borrow_mut().take());
        run_for(600);
    }
}

/// What is pressed on the notifications page may make the island smaller, the pointer then beside it: it stays open
/// while the pointer rests, and closes once it goes away.
#[test]
#[ignore = "opens the island on this computer"]
fn the_notifications_page_stays_as_it_gets_smaller() {
    for edge in ["top", "left", "right", "bottom"] {
        super::notifications::tests::smaller(edge, started);
    }
}

/// From tab to tab and back as fast as a hand does it, at every edge: each press lands on the tab it was made on,
/// though they move meanwhile; the island stays open, and the Shelf's files and the volume are left as they were.
#[test]
#[ignore = "opens the island on this computer"]
fn the_tabs_can_be_pressed_one_after_another() {
    use super::pages::Action;
    use super::shelf::tests::{find, kept as files, put, run_for};
    use super::{PRETEND, with_app};
    use crate::layout::State;
    use crate::win::pages::Kind;
    use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };

    for edge in ["top", "left", "right", "bottom"] {
        let home = started(edge);
        let send = |message: u32, at: (i32, i32)| {
            PRETEND.with(|cursor| cursor.set(Some(at)));
            with_app(|app| unsafe {
                let mut to = POINT { x: at.0, y: at.1 };
                let _ = windows::Win32::Graphics::Gdi::ScreenToClient(app.island.hwnd, &mut to);
                let place = LPARAM((((to.y & 0xFFFF) << 16) | (to.x & 0xFFFF)) as isize);
                PostMessageW(Some(app.island.hwnd), message, WPARAM(0), place).unwrap();
            });
        };
        let kept = home.join("держится.txt");
        std::fs::write(&kept, "1").unwrap();
        put(&kept);
        with_app(|app| {
            app.island.animations = true;
            app.open_on(Kind::Home);
        });
        run_for(1200);
        let volume = super::audio::volume();
        let had = files();
        assert!(had.contains(&"держится.txt".to_owned()));
        let tabs = [
            Kind::Shelf,
            Kind::Mixer,
            Kind::Notifications,
            Kind::Shelf,
            Kind::Notifications,
            Kind::Mixer,
            Kind::Shelf,
            Kind::Home,
        ];
        // Between a press and the next, and how long each is held: as a quick hand and a slow one.
        for (wait, held) in [(60, 70), (20, 120), (150, 30), (400, 60)] {
            for kind in tabs {
                let at = find(|action| matches!(action, Action::Tab(one) if *one == kind));
                let Some(at) = at else {
                    let why = with_app(|app| {
                        (app.island.state, app.island.page(), app.island.available())
                    });
                    panic!("{edge}: no tab for {kind:?}: {why:?}");
                };
                let at = (at.x, at.y);
                send(WM_MOUSEMOVE, at);
                send(WM_LBUTTONDOWN, at);
                run_for(held);
                send(WM_LBUTTONUP, at);
                run_for(wait);
                let now = with_app(|app| (app.island.state, app.island.page())).unwrap();
                assert_eq!(now, (State::Open, kind), "{edge}, {wait} after {held}");
            }
        }
        run_for(600);
        assert_eq!(
            with_app(|app| app.island.state),
            Some(State::Open),
            "{edge}"
        );
        assert_eq!(files(), had, "{edge}");
        assert_eq!(super::audio::volume(), volume, "{edge}");
        PRETEND.with(|cursor| cursor.set(None));
        with_app(super::App::finish);
        super::APP.with(|slot| slot.borrow_mut().take());
        run_for(600);
    }
}

/// One frame of the island: when, how long it took to draw, its box on the screen, whether its springs still go.
struct Seen {
    at: Instant,
    cost: Duration,
    shape: [i32; 4],
}

/// The program's own loop (`run_loop`) for a while: a frame each time the screen is composed, while there is motion.
fn watch(length: Duration) -> Vec<Seen> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Dwm::DwmFlush;
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
    };
    let (until, mut seen) = (Instant::now() + length, Vec::new());
    while Instant::now() < until {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let frame = with_app(|app| {
            if !(app.island.moving() || app.island.animating()) {
                return None;
            }
            let at = Instant::now();
            app.frame_all();
            let cost = at.elapsed();
            let all = app.island.shape_box()?;
            let corner = |x, y| {
                let mut at = app.island.outer(POINT { x, y });
                unsafe {
                    let _ = windows::Win32::Graphics::Gdi::ClientToScreen(app.island.hwnd, &mut at);
                }
                at
            };
            let (a, b) = (corner(all.left, all.top), corner(all.right, all.bottom));
            Some(Seen {
                at,
                cost,
                shape: [a.x, a.y, b.x, b.y],
            })
        })
        .flatten();
        seen.extend(frame);
        unsafe {
            let _ = DwmFlush();
        }
    }
    seen
}

/// Opening, closing, turning its pages and back half way, at every edge: the island moves at once, keeps to its edge
/// and its middle, never leaps, comes to rest, and then draws nothing. Its frames are printed (`--nocapture`).
#[test]
#[ignore = "opens the island on this computer"]
fn the_island_moves_evenly() {
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    for edge in ["top", "left", "right", "bottom"] {
        started(edge);
        with_app(|app| {
            app.island.animations = true;
            fill(app);
        });
        run_for(1500);
        let open = |kind| {
            with_app(|app| app.open_on(kind));
        };
        let close = || {
            with_app(|app| {
                let settings = app.settings.clone();
                app.island.go(&app.graphics, State::Closed, &settings);
            });
        };
        let moved = |what: &str, asked: Instant, seen: &[Seen]| {
            let name = format!("{edge}, {what}");
            let sorted = |mut of: Vec<f64>| {
                of.sort_by(f64::total_cmp);
                of
            };
            let gaps = sorted(seen.windows(2).map(|w| ms(w[1].at - w[0].at)).collect());
            let costs = sorted(seen.iter().map(|s| ms(s.cost)).collect());
            let part = |of: &[f64], p: f64| of[((of.len() - 1) as f64 * p) as usize];
            let first = ms(seen[0].at - asked);
            let last = ms(seen[seen.len() - 1].at - asked);
            let upright = matches!(edge, "left" | "right");
            let (from, other) = if upright { (1, 3) } else { (0, 2) };
            let held = match edge {
                "top" => 1,
                "bottom" => 3,
                "left" => 0,
                _ => 2,
            };
            let spread = |of: Vec<i32>| of.iter().max().unwrap() - of.iter().min().unwrap();
            let off_edge = spread(seen.iter().map(|s| s.shape[held]).collect());
            let middles = seen
                .iter()
                .map(|s| i32::midpoint(s.shape[from], s.shape[other]));
            let off_middle = spread(middles.collect());
            // How far a side goes in a hundredth of a second, whatever the display's own pace.
            let leap = seen
                .windows(2)
                .map(|w| {
                    let most = (0..4).map(|i| (w[1].shape[i] - w[0].shape[i]).abs()).max();
                    f64::from(most.unwrap()) * 10.0 / ms(w[1].at - w[0].at).max(10.0)
                })
                .fold(0.0, f64::max);
            println!(
                "{name:32} frames {:3} first {first:5.1} last {last:5.0} | gap {:4.1} {:4.1} {:4.1} | cost {:4.1} {:4.1} {:4.1} | edge {off_edge} middle {off_middle} leap {leap:.0}",
                seen.len(),
                part(&gaps, 0.5),
                part(&gaps, 0.95),
                part(&gaps, 1.0),
                part(&costs, 0.5),
                part(&costs, 0.95),
                part(&costs, 1.0),
            );
            assert!(first < 100.0, "{name}: began after {first}");
            assert_eq!(off_edge, 0, "{name}: left its edge");
            // At the side a tall page grows down alone once the tabs are where they stay.
            assert!(
                upright || off_middle <= 1,
                "{name}: {off_middle} off its middle"
            );
            assert!(leap <= 40.0, "{name}: leapt {leap}");
        };
        let rests = |what: &str| {
            let drawn = watch(Duration::from_millis(500)).len();
            assert_eq!(drawn, 0, "{edge}, {what}: still drawn at rest");
        };
        let while_it_moves = Duration::from_millis(1300);
        let pages = [Kind::Home, Kind::Shelf, Kind::Mixer, Kind::Notifications];
        for kind in pages {
            let asked = Instant::now();
            open(kind);
            moved(&format!("open {kind:?}"), asked, &watch(while_it_moves));
            rests("open");
            let asked = Instant::now();
            close();
            moved(&format!("close {kind:?}"), asked, &watch(while_it_moves));
            rests("closed");
        }
        open(Kind::Home);
        watch(while_it_moves);
        for kind in [Kind::Shelf, Kind::Notifications, Kind::Mixer, Kind::Home] {
            let asked = Instant::now();
            open(kind);
            moved(&format!("turn to {kind:?}"), asked, &watch(while_it_moves));
            rests("turned");
        }
        close();
        watch(while_it_moves);
        // There and back before it has come to rest.
        let asked = Instant::now();
        let mut seen = Vec::new();
        for turn in 0..8 {
            if turn % 2 == 0 {
                open(Kind::Home);
            } else {
                close();
            }
            seen.extend(watch(Duration::from_millis(130)));
        }
        seen.extend(watch(while_it_moves));
        moved("there and back", asked, &seen);
        rests("there and back");
        with_app(super::App::finish);
        super::APP.with(|slot| slot.borrow_mut().take());
        run_for(600);
    }
}
