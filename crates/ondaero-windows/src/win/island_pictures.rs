// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! The island drawn to files, no window shown: every page, alert and closed form, black, on glass and in a contrast
//! theme, hanging from the top and as a tall tab. Pictures to be looked at.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::json;

use super::alert::{Alert, Lead, SongArt};
use super::decision::{Answered, Button, Decision, Glow, Glyph};
use super::graphics::{Graphics, pictures};
use super::island::{Island, now_ms};
use super::osd::Trail;
use super::pages::reminders::Listed;
use super::pages::{Action, Kind, calendar, shelf, timer};
use super::side_tests::{fill_island, from, song};
use crate::clock::{Hours, Moment};
use crate::layout::State;
use crate::settings::{Edge, Look, Settings, Shape, UsageLayout};

struct Easel {
    dir: PathBuf,
    g: Graphics,
    hwnd: windows::Win32::Foundation::HWND,
    /// Before every picture's name: its look, edge and scale.
    set: String,
    settings: Settings,
    /// The pages with something to click outside the island.
    off: std::cell::RefCell<Vec<String>>,
}

impl Easel {
    fn island(&self) -> Island {
        let now = Moment {
            hour: 14,
            minute: 32,
            second: 0,
            weekday: 5,
            day: 1,
            month: 1,
        };
        let hours = Hours {
            twelve: false,
            meridiem: false,
            seconds: false,
        };
        let mut island = Island::new(self.hwnd, &self.g, &self.settings, now, hours).unwrap();
        island.for_pictures(&self.g);
        island
    }

    fn draw(&self, name: &str, island: &mut Island) {
        let size = island.for_pictures(&self.g);
        let mut file = |name: String| {
            pictures::next(self.dir.join(format!("{}-{name}.bmp", self.set)), size);
            island.draw(&self.g).unwrap();
        };
        file(name.to_owned());
        // Again once what lights up or comes in by itself is there.
        let late = ["lyrics", "shelf", "voice"]
            .iter()
            .any(|page| name.contains(page));
        std::thread::sleep(Duration::from_millis(if late { 500 } else { 180 }));
        file(name.to_owned());
    }

    /// `kind`'s page, on made-up data and with `more` done to it.
    fn page(&self, name: &str, kind: Kind, more: impl Fn(&mut Island)) {
        let mut island = self.island();
        fill_island(&mut island);
        planned(&mut island);
        more(&mut island);
        island.show_page(kind);
        // Once to be laid out (what grows by what it shows), then as it rests.
        island.go(&self.g, State::Open, &self.settings);
        island.changed(&self.g, &self.settings);
        island.go(&self.g, State::Open, &self.settings);
        assert_eq!(island.page(), kind, "{name}");
        self.draw(name, &mut island);
        // Every one said at the end, not the first alone.
        let within = std::panic::AssertUnwindSafe(|| island.assert_targets_within(name));
        if std::panic::catch_unwind(within).is_err() {
            self.off.borrow_mut().push(format!("{} {name}", self.set));
        }
    }

    fn alert(&self, name: &str, mut alert: Alert) {
        let mut island = self.island();
        island.music.playing = Some(playing());
        let long = Instant::now().checked_sub(Duration::from_secs(9)).unwrap();
        if let Some(decision) = &mut alert.decision
            && let Some(answered) = &mut decision.answered
        {
            answered.at = long;
        }
        island.alerts.post(alert);
        if let Some(shown) = &mut island.alerts.shown {
            shown.showed = Some(long);
        }
        island.go(&self.g, State::Alert, &self.settings);
        self.draw(name, &mut island);
    }

    fn closed(&self, name: &str, more: impl Fn(&mut Island)) {
        let mut island = self.island();
        more(&mut island);
        island.go(&self.g, State::Closed, &self.settings);
        self.draw(name, &mut island);
    }

    fn voice(&self, name: &str, more: impl Fn(&mut Island)) {
        let mut island = self.island();
        more(&mut island);
        island.go(&self.g, State::Voice, &self.settings);
        island.voice.still();
        island.go(&self.g, State::Voice, &self.settings);
        self.draw(name, &mut island);
    }
}

/// A song with a cover: three flat colours.
fn playing() -> crate::media::Playing {
    let mut playing = song(true);
    let mut cover = b"BM\x36\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0".to_vec();
    let side = 96_i32;
    cover.extend_from_slice(&side.to_le_bytes());
    cover.extend_from_slice(&side.to_le_bytes());
    cover.extend_from_slice(&[1, 0, 24, 0]);
    cover.resize(54, 0);
    for y in 0..side {
        for x in 0..side {
            let round = (x - 60).pow(2) + (y - 56).pow(2) < 700;
            cover.extend_from_slice(match (round, y < 30) {
                (true, _) => &[0x6a, 0xb4, 0xf2],
                (_, true) => &[0x3c, 0x2a, 0x20],
                _ => &[0x7a, 0x4b, 0x2e],
            });
        }
    }
    playing.song.cover = Some(std::sync::Arc::new(cover));
    playing
}

/// A day with plans, the timer in the middle of a focus.
fn planned(island: &mut Island) {
    let now = super::calendar::now_wall();
    let minute = 60_000;
    let event = |id: &str, title: &str, from: i64, long: i64, color, link: Option<&str>| {
        crate::calendar::Appointment {
            id: id.into(),
            title: title.into(),
            start: now + from * minute,
            end: now + (from + long) * minute,
            color,
            link: link.map(str::to_owned),
            cancelled: false,
        }
    };
    island.calendar.access = calendar::Access::Read;
    island.calendar.set_week(1, &[0, 6]);
    island.calendar.system = vec![
        event(
            "1",
            "Планёрка с командой",
            25,
            30,
            [0x52, 0x8b, 0xff],
            Some("https://meet.google.com/abc-defg-hij"),
        ),
        event(
            "2",
            "Обед с Ольгой и обсуждение поездки на дачу",
            90,
            60,
            [0x45, 0xd1, 0x9f],
            None,
        ),
        event("3", "Созвон по договору", 200, 45, [0xf2, 0xb4, 0x6a], None),
    ];
    island.music.playing = Some(playing());
    island
        .timer
        .set(running(), ondaero_core::pomodoro::PomodoroConfig::default());
}

fn running() -> ondaero_core::pomodoro::PomodoroView {
    ondaero_core::pomodoro::PomodoroView {
        phase: ondaero_core::pomodoro::Phase::Focus,
        running: true,
        ends_at_ms: Some(now_ms() + 16 * 60_000 + 20_500),
        started_at_ms: Some(now_ms() - 520_000),
        remaining_ms: 980_000,
        duration_ms: 1_500_000,
        completed_sessions: 2,
        sessions_before_long_break: 4,
    }
}

fn pages(e: &Easel) {
    e.page("page-home", Kind::Home, |_| {});
    e.page("page-music", Kind::Music, |_| {});
    e.page("page-music-empty", Kind::Music, |i| {
        i.music.playing = None;
    });
    e.page("page-audio", Kind::Music, |i| {
        if !i.music.audio_mode() {
            i.music.toggle_audio();
        }
    });
    e.page("page-lyrics", Kind::Music, |i| {
        if !i.music.wide() {
            i.music.toggle_lyrics();
        }
        let song = playing().song;
        let track = crate::lyrics::TrackQuery {
            title: song.title,
            artist: song.artist,
            album: song.album,
            length_s: 214.0,
        }
        .key();
        i.music
            .set_lyrics(Some(std::sync::Arc::new(crate::lyrics::Lyrics {
                track,
                status: crate::lyrics::Status::Synced,
                lines: (0..20)
                    .map(|at| from(json!({"time_ms": at * 9000, "text": format!("Строка песни номер {at}, довольно длинная")})))
                    .collect(),
            })));
    });
    e.page("page-mixer", Kind::Mixer, |_| {});
    e.page("page-mixer-empty", Kind::Mixer, |i| i.mixer.apps.clear());
    e.page("page-notifications", Kind::Notifications, |_| {});
    e.page("page-notifications-empty", Kind::Notifications, |i| {
        i.notifications.list.borrow_mut().update(Vec::new());
    });
    e.page("page-notifications-denied", Kind::Notifications, |i| {
        i.notifications.reach = super::pages::notifications::Reach::Denied;
    });
    e.page("page-notifications-offered", Kind::Notifications, |i| {
        i.notifications.reach = super::pages::notifications::Reach::Offered;
    });
    e.page("page-timer", Kind::Timer, |_| {});
    e.page("page-timer-idle", Kind::Timer, |i| {
        i.timer.view = None;
    });
    e.page("page-timer-break", Kind::Timer, |i| {
        if let Some(view) = &mut i.timer.view {
            view.phase = ondaero_core::pomodoro::Phase::ShortBreak;
            (view.running, view.ends_at_ms) = (false, None);
            (view.remaining_ms, view.duration_ms) = (200_000, 300_000);
        }
    });
    e.page("page-timer-more", Kind::Timer, |i| {
        i.timer.more = true;
        i.timer.view = None;
    });
    let timed = |i: &mut Island, state: &str| {
        let mut time = crate::my_time::MyTime::default();
        let number = time.read().unwrap().number;
        let said = json!({"now_ms": 0, "current": {"task_id": "a", "state": state, "since_ms": 0, "task_ms": 4_500_000,
            "title": "Ответить поставщику муки и согласовать цену на весь следующий квартал"}});
        time.heard(number, Ok(&said), 0);
        i.timer.set_work(&time, true, 0);
    };
    e.page("page-timer-work", Kind::Timer, |i| timed(i, "running"));
    e.page("page-timer-work-paused", Kind::Timer, |i| {
        timed(i, "paused")
    });
    e.page("page-reminders", Kind::Reminders, |_| {});
    let work = |i: &mut Island| {
        use crate::calendar::Day;
        use crate::planner::{AgentWork, Due, Holder, HotWork};
        let one = |title: &str, name: &str, waits, until_ms| AgentWork {
            task: title.into(),
            title: title.into(),
            holder: Holder {
                name: name.into(),
                until_ms,
            },
            waits,
        };
        i.reminders.set_work(vec![
            one("Выбрать тариф для сервера", "Claude", true, None),
            one(
                "Проверить страницу устройств в светлой и тёмной теме на разных экранах",
                "Codex",
                false,
                Some(i64::MAX),
            ),
            one("Обновить описание", "Помощник", false, None),
        ]);
        let hot = |title: &str, place: &str, due| HotWork {
            task: title.into(),
            title: title.into(),
            place: place.into(),
            due,
        };
        i.reminders.set_hot(
            vec![
                hot(
                    "Ответить поставщику муки",
                    "Поставки",
                    Day::new(2026, 12, 30).map(|day| Due { day, minute: None }),
                ),
                hot(
                    "Проверить форму заказа на сайте до открытия новой витрины на Садовой улице",
                    "Сайт",
                    Day::new(2040, 1, 4).map(|day| Due {
                        day,
                        minute: Some(600),
                    }),
                ),
                hot("Позвонить электрику", "Personal", None),
            ],
            false,
        );
    };
    e.page("page-reminders-work", Kind::Reminders, work);
    e.page("page-reminders-hot", Kind::Reminders, |i| {
        work(i);
        i.reminders.show(Listed::Hot);
    });
    e.page("page-reminders-agents", Kind::Reminders, |i| {
        work(i);
        i.reminders.show(Listed::Agents);
    });
    e.page("page-reminders-empty", Kind::Reminders, |i| {
        i.reminders.set_work(Vec::new());
        i.reminders.set_hot(Vec::new(), false);
        i.reminders.show(Listed::Mine);
        i.reminders
            .set_list(&ondaero_core::todo::TodoList::default());
    });
    for (name, tab) in [
        ("clipboard", shelf::Tab::Clipboard),
        ("files", shelf::Tab::Files),
        ("transfers", shelf::Tab::Transfers),
    ] {
        e.page(&format!("page-shelf-{name}"), Kind::Shelf, |i| {
            i.shelf.show_tab(tab);
        });
        e.page(&format!("page-shelf-{name}-empty"), Kind::Shelf, |i| {
            i.shelf.clips.set(Vec::new(), false);
            i.shelf.transfers.clear();
            i.shelf.set_items(Vec::new(), "C:\\made-up-shelf");
            i.shelf.show_tab(tab);
        });
    }
    e.page("page-shelf-phone", Kind::Shelf, |i| {
        i.shelf.set_phone(Some(shelf::Sharing {
            qr: vec!["1011001110001011010111001".to_owned(); 25],
            url: "http://192.0.2.1/x".into(),
            trust: crate::share::Trust::Home,
            firewall: true,
            asking: Vec::new(),
            phones: Vec::new(),
        }));
        i.shelf.show_tab(shelf::Tab::Phone);
    });
    e.page("page-calendar", Kind::Calendar, |_| {});
    e.page("page-calendar-empty", Kind::Calendar, |i| {
        i.calendar.system.clear();
    });
    e.page("page-calendar-denied", Kind::Calendar, |i| {
        i.calendar.system.clear();
        i.calendar.access = calendar::Access::Denied;
    });
    e.page("page-calendar-time", Kind::Calendar, |i| {
        i.calendar.time_open = true;
    });
    e.page("page-calendar-world", Kind::Calendar, |i| {
        i.calendar.world = true;
    });
    e.page("page-apps", Kind::Apps, |_| {});
    e.page("page-apps-empty", Kind::Apps, |i| {
        i.apps.stats.today.clear();
    });
    e.page("page-devices", Kind::Devices, |_| {});
    // What is not known of a charge: a receiver that could not be asked, a phone gone a while ago, a speaker without one.
    let unsure = |i: &mut Island| {
        use crate::devices::{Device, Link, Via, device_icon};
        let device = |id: &str, name: &str, kind, battery, via| Device {
            id: id.into(),
            name: name.into(),
            icon: device_icon(kind),
            battery,
            via,
            ..Default::default()
        };
        i.devices.devices = vec![
            Device {
                link: Link::Closed,
                ..device(
                    "a",
                    "AJAZZ AK980 PRO",
                    "input-keyboard",
                    None,
                    Via::Receiver,
                )
            },
            Device {
                age: Some(5),
                ..device("b", "S23 Ultra", "phone", Some(12), Via::Network)
            },
            device("c", "JBL Flip 6", "audio-speakers", None, Via::Bluetooth),
        ];
    };
    e.page("page-devices-unsure", Kind::Devices, unsure);
    e.page("page-devices-empty", Kind::Devices, |i| {
        i.devices.devices.clear();
    });
    e.page("page-devices-looking", Kind::Devices, |i| {
        i.devices.devices.clear();
        i.devices.looking = true;
    });
    e.page("page-devices-none", Kind::Devices, |i| {
        i.devices.devices.clear();
        i.devices.radios = [Some(true), None];
    });
    e.page("page-devices-keys", Kind::Devices, |i| {
        i.devices.radios = [Some(true), Some(false)];
        i.devices.key(super::pages::devices::Key::Next);
        i.devices.key(super::pages::devices::Key::Next);
    });
    e.page("page-usage", Kind::Usage, |_| {});
    for (name, look) in [
        ("rows", UsageLayout::Rows),
        ("columns", UsageLayout::Columns),
    ] {
        e.page(&format!("page-usage-{name}"), Kind::Usage, |i| {
            i.usage.set_look(&[], look, 80, 95);
        });
    }
    e.page("page-reply", Kind::Reply, |_| {});
    e.page("page-call", Kind::Call, |_| {});
}

fn alerts(e: &Easel) {
    let long = Instant::now().checked_sub(Duration::from_secs(9)).unwrap();
    let level = |to: f64, text: &str| {
        Trail::Level(
            crate::osd::Fill {
                to,
                from: to,
                since: long,
                fresh: false,
            },
            text.into(),
        )
    };
    let speaker = |waves, muted| {
        let now = crate::osd::Speaker { waves, muted };
        Lead::Volume(crate::osd::Glyph {
            now,
            was: now,
            since: long,
            fresh: false,
        })
    };
    let phone = |battery| {
        crate::devices::Event::Low(crate::devices::Device {
            id: "hub-phone".into(),
            name: "S23 Ultra".into(),
            icon: crate::devices::device_icon("phone"),
            battery: Some(battery),
            ..Default::default()
        })
    };
    let told = super::devices::alert;
    e.alert(
        "alert-phone-low",
        told(crate::devices::device_told(&phone(20))),
    );
    e.alert(
        "alert-phone-charged",
        told(crate::devices::charged_told("S23 Ultra", 80)),
    );
    let osd = |lead, title: &str, subtitle: &str, trail| Alert {
        key: "osd",
        lead,
        title: title.into(),
        subtitle: subtitle.into(),
        trail,
        ..Alert::default()
    };
    e.alert(
        "alert-volume",
        osd(speaker(2, false), "Volume", "Динамики", level(0.6, "60%")),
    );
    e.alert(
        "alert-muted",
        osd(speaker(0, true), "Volume", "Динамики", level(0.0, "0%")),
    );
    e.alert(
        "alert-brightness",
        osd(
            Lead::Icon("isle-sun-symbolic"),
            "Brightness",
            "",
            level(0.8, "80%"),
        ),
    );
    e.alert(
        "alert-capslock",
        osd(
            Lead::Icon("isle-capslock-symbolic"),
            "Caps Lock",
            "",
            Trail::Status("On"),
        ),
    );
    let song = playing().song;
    e.alert(
        "alert-song",
        Alert {
            key: "track",
            lead: Lead::Song {
                app: String::new(),
                art: SongArt::Cover,
            },
            title: song.title,
            subtitle: song.artist,
            ..Alert::default()
        },
    );
    for (name, tone, share) in [
        ("good", Some(crate::look::GREEN), 0.86),
        ("low", Some(crate::look::RED), 0.12),
    ] {
        e.alert(
            &format!("alert-battery-{name}"),
            Alert {
                lead: Lead::Ring {
                    icon: "isle-bolt",
                    size: 12.0,
                    level: share,
                    value: Some(format!("{:.0}%", share * 100.0)),
                },
                title: if share > 0.5 {
                    "Charging"
                } else {
                    "Low battery"
                }
                .into(),
                tone,
                ..Alert::default()
            },
        );
    }
    e.alert(
        "alert-limit",
        Alert {
            lead: Lead::Gauge {
                icon: "isle-claude",
                share: 0.86,
                value: "86%".into(),
            },
            title: "Claude".into(),
            subtitle: "Session".into(),
            tone: Some(crate::look::ORANGE),
            ..Alert::default()
        },
    );
    e.alert(
        "alert-timer",
        Alert {
            lead: Lead::Icon("isle-timer-symbolic"),
            title: "Focus session done".into(),
            subtitle: "Take a break when you\u{2019}re ready".into(),
            tone: Some(crate::look::GREEN),
            action: Some(("Start break", Action::Timer(timer::Ask::Begin))),
            ..Alert::default()
        },
    );
    e.alert(
        "alert-meeting",
        Alert {
            lead: Lead::Icon("isle-video-symbolic"),
            title: "Планёрка с командой".into(),
            subtitle: "14:45 – 15:15".into(),
            tone: Some(crate::look::accent()),
            action: Some((
                "Join",
                Action::Calendar(calendar::Ask::Join("https://example.com".into())),
            )),
            ..Alert::default()
        },
    );
    e.alert(
        "alert-notification",
        Alert {
            lead: Lead::Icon("isle-bell"),
            title: "Ольга".into(),
            subtitle: "Пришлите, пожалуйста, договор до пятницы, чтобы мы успели".into(),
            ..Alert::default()
        },
    );
    e.alert(
        "alert-urgent",
        Alert {
            lead: Lead::Icon("isle-warning-symbolic"),
            title: "Сервер не отвечает уже пять минут, проверьте, пожалуйста, питание".into(),
            title_lines: 2,
            subtitle: "Мониторинг".into(),
            tone: Some(crate::look::RED),
            ..Alert::default()
        },
    );
    let button = |label: &str, primary, answer| Button {
        primary,
        answer,
        ..Button::new(label, Action::PhoneAnswer)
    };
    e.alert(
        "alert-phone",
        Alert {
            lead: Lead::Icon("isle-phone-symbolic"),
            title: "Ольга".into(),
            subtitle: "Телефон: входящий звонок".into(),
            tone: Some([0.2, 0.78, 0.35]),
            decision: Some(Box::new(Decision {
                buttons: vec![
                    button("Answer", true, None),
                    button("Silence", false, None),
                    button("Decline", false, None),
                ],
                ..Decision::default()
            })),
            ..Alert::default()
        },
    );
    e.alert(
        "alert-task",
        Alert {
            lead: Lead::Icon("isle-bell"),
            title: "Отправить договор поставщику и дождаться ответа по срокам".into(),
            title_lines: 2,
            subtitle: "Reminder".into(),
            decision: Some(Box::new(Decision {
                buttons: vec![
                    button("Open", true, None),
                    button("Done", false, None),
                    button("In 10 minutes", false, None),
                ],
                ..Decision::default()
            })),
            ..Alert::default()
        },
    );
    let ask = |bot, code: Option<&str>, glow, answered: Option<bool>| Alert {
        id: "ask".into(),
        title: "Claude".into(),
        subtitle: "ondaero-windows".into(),
        decision: Some(Box::new(Decision {
            bot: Some(bot),
            code: code.map(str::to_owned),
            buttons: vec![
                button("Allow", true, Some(true)),
                button("Deny", false, Some(false)),
            ],
            glow: Some(glow),
            waits: answered.is_none(),
            shown_at: Some(long),
            answered: answered.map(|allowed| Answered {
                allowed,
                word: if allowed { "Allowed" } else { "Denied" }.into(),
                at: long,
            }),
        })),
        ..Alert::default()
    };
    let command = Some("cargo test --locked -p ondaero-windows -- --test-threads=1 island");
    e.alert("alert-ask", ask(Glyph::Ask, command, Glow::Asking, None));
    e.alert(
        "alert-allowed",
        ask(Glyph::Check, command, Glow::Done, Some(true)),
    );
    e.alert(
        "alert-denied",
        ask(Glyph::Cross, command, Glow::Asking, Some(false)),
    );
}

fn closed(e: &Easel) {
    e.closed("closed-clock", |_| {});
    e.closed("closed-song", |i| i.music.playing = Some(playing()));
    let focus = |i: &mut Island| {
        i.timer
            .set(running(), ondaero_core::pomodoro::PomodoroConfig::default());
    };
    e.closed("closed-timer", focus);
    e.closed("closed-song-timer", |i| {
        i.music.playing = Some(playing());
        focus(i);
    });
    e.closed("closed-call", |i| {
        fill_island(i);
        i.music.playing = None;
    });
    e.closed("closed-dots", |i| {
        i.dots = crate::privacy::Dots {
            camera: true,
            microphone: true,
        };
    });
}

fn voice(e: &Easel) {
    use crate::voice::{Item, Phase, Report, Role};
    let report = |phase| Report {
        phase,
        heard: "Какие у меня встречи сегодня?".into(),
        provider: "claude".into(),
        turn: 1,
        ..Report::default()
    };
    e.voice("voice-listening", |i| {
        i.voice.set_report(Report::default());
    });
    e.voice("voice-typing", |i| i.voice.start_typing("Напомни завтра"));
    e.voice("voice-typing-empty", |i| i.voice.start_typing(""));
    e.voice("voice-thinking", |i| {
        i.voice.set_report(report(Phase::Thinking))
    });
    e.voice("voice-acting", |i| {
        i.voice.set_report(Report {
            activity: "Reading your calendar".into(),
            ..report(Phase::Acting)
        });
    });
    e.voice("voice-reply", |i| {
        i.voice.set_report(Report {
            reply: "Сегодня две встречи: **планёрка** в 14:45 и созвон по договору в 17:50. \
                    Между ними свободно."
                .into(),
            ..report(Phase::Reply)
        });
    });
    e.voice("voice-error", |i| {
        i.voice.set_report(Report {
            error: "Claude isn't signed in".into(),
            hint: "Sign in to use the assistant".into(),
            sign_in: true,
            ..report(Phase::Error)
        });
    });
    e.voice("voice-chat", |i| {
        let item = |role, text: &str, command: &str, status: &str, ago: i64| Item {
            role,
            text: text.into(),
            spoken: false,
            command: command.into(),
            status: status.into(),
            at: now_ms() - ago * 60_000,
        };
        i.voice.set_history(vec![
            item(Role::User, "Какие у меня встречи сегодня?", "", "", 12),
            item(
                Role::Assistant,
                "Сегодня две встречи: **планёрка** в 14:45 и созвон по договору в 17:50.",
                "",
                "",
                12,
            ),
            item(Role::User, "Открой папку с договором", "", "", 3),
            item(Role::Command, "", "explorer C:\\Docs\\Contract", "done", 3),
            item(Role::Assistant, "Готово, папка открыта.", "", "", 2),
        ]);
        i.voice.open_chat();
        i.voice.start_typing("");
    });
}

/// `ONDAERO_PICTURES` a folder; `ONDAERO_ONLY` words its sets' names begin with ("black-top"), all without it.
#[test]
#[ignore = "draws pictures: ONDAERO_PICTURES"]
fn the_island_is_drawn_to_files() {
    let dir = PathBuf::from(std::env::var_os("ONDAERO_PICTURES").unwrap());
    let only = std::env::var("ONDAERO_ONLY").unwrap_or_default();
    let mut off = Vec::new();
    let (mut g, hwnd, _root, _queue) = Some(super::settings_window::tests::hidden())
        .map(|(g, hwnd, root, queue)| (Some(g), hwnd, root, queue))
        .unwrap();
    if let Some(g) = &g {
        // Figures hold still as they change.
        let texts = super::text::Texts::new(1.0);
        let wide = |words: &str| {
            let style = super::text::Style::TimerTime;
            texts.line(g, words, style).unwrap().width
        };
        assert!((wide("11:11") - wide("00:00")).abs() < 0.01);
    }
    for (name, look, edge, shape, scale, contrast) in [
        (
            "black-top",
            Look::Black,
            Edge::Top,
            Shape::Notch,
            1.5,
            false,
        ),
        ("glass-top", Look::Glass, Edge::Top, Shape::Pill, 1.5, false),
        (
            "black-side",
            Look::Black,
            Edge::Left,
            Shape::Pill,
            1.5,
            false,
        ),
        (
            "glass-side",
            Look::Glass,
            Edge::Right,
            Shape::Pill,
            1.5,
            false,
        ),
        (
            "black-bottom",
            Look::Black,
            Edge::Bottom,
            Shape::Pill,
            1.0,
            false,
        ),
        (
            "black2-top",
            Look::Black,
            Edge::Top,
            Shape::Pill,
            2.0,
            false,
        ),
        (
            "contrast-top",
            Look::Black,
            Edge::Top,
            Shape::Notch,
            1.5,
            true,
        ),
    ] {
        if !only.is_empty() && !only.split(',').any(|only| name.starts_with(only)) {
            continue;
        }
        pictures::display(Some(scale), contrast);
        // Glass over the worst a desktop gives it: white, as its brush lets it through.
        let glass = crate::look::paint(look, Settings::default().glass_tint).glass;
        pictures::ground(if let Some(tone) = glass {
            let grey = tone.top - tone.lo;
            super::paint::color(grey, grey, grey, 1.0)
        } else {
            super::paint::color(0.45, 0.47, 0.5, 1.0)
        });
        crate::look::set_contrast(contrast.then_some(([0.0; 3], [1.0; 3])));
        let easel = Easel {
            dir: dir.clone(),
            g: g.take().unwrap(),
            hwnd,
            set: name.into(),
            settings: Settings {
                look,
                island_edge: edge,
                shape,
                voice_assistant: true,
                devices_page: true,
                onboarding_done: true,
                ..Settings::default()
            },
            off: std::cell::RefCell::default(),
        };
        pages(&easel);
        alerts(&easel);
        closed(&easel);
        voice(&easel);
        off.extend(easel.off.into_inner());
        g = Some(easel.g);
    }
    crate::look::set_contrast(None);
    assert!(off.is_empty(), "off the island: {off:?}");
}
