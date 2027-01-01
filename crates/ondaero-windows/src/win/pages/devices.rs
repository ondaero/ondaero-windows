// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::cell::Cell;

use super::apps::{PAGE_TOP, faded, scroll_by};
use super::{Action, Cx, Rect};
use crate::battery::Place;
use crate::devices::{Device, Tone, percent_text};
use crate::look;
use crate::win::battery;
use crate::win::desk::switches::Radio;
use crate::win::dongles::Radios;
use crate::win::paint;
use crate::win::text::Style;

/// The room between two columns of devices and between two rows, and a row: its height, its icon and the room after it;
/// three rows of them show at once.
const COLUMNS: f64 = 24.0;
const GAP: f64 = 8.0;
const ROW: f64 = 40.0;
const ROW_GAP: f64 = 4.0;
const ICON: f64 = 16.0;
const SPACING: f64 = 12.0;

#[derive(Default)]
pub struct DevicesPage {
    /// Settings → Pages → Devices.
    pub on: bool,
    /// The connected devices, in the order they came.
    pub devices: Vec<Device>,
    /// Wi-Fi's and Bluetooth's switches.
    pub radios: Radios,
    /// Windows has not yet said what is here.
    pub looking: bool,
    /// The switch the keyboard is on.
    chosen: Cell<Option<usize>>,
    /// How far the cards are scrolled, the most they can be, and how tall they show, in pixels (as last drawn).
    scrolled: Cell<f64>,
    most: Cell<f64>,
    view: Cell<f64>,
}

impl DevicesPage {
    /// Whether its tab shows: once turned on, and only while a device is connected.
    pub fn available(&self) -> bool {
        self.on
    }

    /// Whether its tab has the dot: never.
    pub fn news(&self) -> bool {
        false
    }

    /// It changes only as a device or its battery does.
    pub fn ticks(&self) -> bool {
        false
    }

    /// The wheel over the cards: up or down by a step. Whether they moved.
    pub fn scroll(&mut self, delta: i32) -> bool {
        scroll_by(&self.scrolled, self.most.get(), self.view.get(), delta)
    }

    /// A key while the island has the keyboard: Tab and the arrows go from switch to switch, Up and Down over the
    /// devices, Enter and Space press the switch chosen. None: no key of the page's.
    pub fn key(&mut self, key: Key) -> Option<Option<Ask>> {
        let there: Vec<usize> = (0..2).filter(|&at| self.radios[at].is_some()).collect();
        let at = self
            .chosen
            .get()
            .and_then(|chosen| there.iter().position(|&one| one == chosen));
        let last = there.len().checked_sub(1);
        match key {
            Key::Next | Key::Before => {
                let last = last?;
                let next = match (at, key) {
                    (None, Key::Next) => 0,
                    (None, _) => last,
                    (Some(at), Key::Next) => (at + 1) % (last + 1),
                    (Some(at), _) => at.checked_sub(1).unwrap_or(last),
                };
                self.chosen.set(Some(there[next]));
                Some(None)
            }
            Key::Press => {
                let radio = [Radio::WiFi, Radio::Bluetooth][there[at?]];
                Some(Some(Ask::Radio(radio)))
            }
            Key::Up | Key::Down => {
                self.scroll(if key == Key::Up { 120 } else { -120 });
                Some(None)
            }
        }
    }

    /// The keyboard is elsewhere: no switch is chosen.
    pub fn unchoose(&self) {
        self.chosen.set(None);
    }

    pub fn draw(&self, cx: &Cx, area: Rect) {
        // The radios' switches along the top, the cards under them.
        let switches = cx.px(SWITCH_HEIGHT);
        let top = area.y + cx.px(PAGE_TOP);
        let chosen = self.chosen.get();
        draw_switches(
            cx,
            self.radios,
            chosen,
            Rect::new(area.x, top, area.w, switches),
        );
        let count = self.devices.len();
        let below = switches + cx.px(GAP);
        if count == 0 {
            let words = match self.radios[1] {
                _ if self.looking => "Looking for devices\u{2026}",
                Some(false) => "Bluetooth is off. Turn it on above to see your devices",
                Some(true) => "No devices connected",
                None => {
                    "No devices. Bluetooth can\u{2019}t be used: this PC has none, or Windows has its service stopped"
                }
            };
            if let Some(text) = cx.lines(words, Style::DeviceStatus, area.w) {
                text.draw(
                    cx.context,
                    area.x + (area.w - text.width) / 2.0,
                    top + below + (area.bottom() - top - below - text.height) / 2.0,
                    cx.muted(),
                );
            }
            return;
        }
        let view = Rect::new(
            area.x,
            top + below,
            area.w,
            (area.h - cx.px(PAGE_TOP) - below).max(0.0),
        );
        let (gap, between) = (cx.px(ROW_GAP), cx.px(COLUMNS));
        let row = cx.px(ROW);
        // A row each while all are in sight so, else two side by side.
        let single = count as f64 * (row + gap) - gap <= view.h;
        let columns = if single || cx.upright { 1 } else { 2 };
        let rows = count.div_ceil(columns);
        let content = rows as f64 * row + (rows - 1) as f64 * gap;
        let most = (content - view.h).max(0.0);
        self.most.set(most);
        self.view.set(view.h);
        let scrolled = self.scrolled.get().clamp(0.0, most);
        self.scrolled.set(scrolled);
        let full = count / columns * columns;
        faded(cx, view, scrolled > 0.0, scrolled < most, || {
            for (index, device) in self.devices.iter().enumerate() {
                // An odd last one has the row to itself.
                let mates = if index < full { columns } else { count - full };
                let cell = (view.w - between * (mates - 1) as f64) / mates as f64;
                let x = (view.x + (index % columns) as f64 * (cell + between)).round();
                let y = view.y + (index / columns) as f64 * (row + gap) - scrolled;
                if y + row < view.y || y > view.bottom() {
                    continue;
                }
                let right = (view.x + (index % columns) as f64 * (cell + between) + cell).round();
                draw_device(cx, device, Rect::new(x, y, right - x, row));
            }
        });
    }
}

/// One device's row in `rect`: its icon, its name with how it is under it, its battery at the right.
fn draw_device(cx: &Cx, device: &Device, rect: Rect) {
    let middle = rect.y + rect.h / 2.0;
    let percent = device.battery;
    let icon = cx.px(ICON);
    cx.icon_in(
        device.icon,
        rect.x + cx.px(2.0),
        middle - icon / 2.0,
        icon,
        cx.muted(),
    );

    // The battery at the right end (or "No battery info" in its place); the name gives way.
    let end = rect.right();
    let quiet = cx.muted();
    // A level of a while ago is words, as faint as its age beside the name: a battery drawn is the level now.
    let words = match (percent, device.age) {
        (Some(level), Some(_)) => Some(percent_text(f64::from(level))),
        (Some(_), None) => None,
        (None, _) => Some("No battery info".to_owned()),
    };
    let power_left = match (words, percent) {
        (Some(words), _) => match cx.line(&words, Style::DeviceStatus) {
            Some(words) => {
                let _ = words.draw(
                    cx.context,
                    end - words.width,
                    middle - words.height / 2.0,
                    quiet,
                );
                end - words.width
            }
            None => end,
        },
        (None, level) => {
            let left = end - battery::width(cx, Place::Card);
            battery::draw(
                cx,
                Place::Card,
                f64::from(level.unwrap_or_default()),
                device.charging,
                left,
                middle,
            );
            left
        }
    };

    // Its name, and how it is ("Connected", "Low battery" in red, "Charge as of 2 h ago").
    let texts_x = rect.x + icon + cx.px(SPACING + 2.0);
    let texts_w = (power_left - cx.px(SPACING) - texts_x).max(0.0);
    let name = cx.fitted(&device.name, Style::DeviceName, texts_w);
    let said = device.status();
    let status = cx
        .line(&said.text, Style::DeviceStatus)
        .filter(|text| text.width <= texts_w)
        .or_else(|| cx.fitted(&said.short, Style::DeviceStatus, texts_w));
    let (Some(name), Some(status)) = (name, status) else {
        return;
    };
    let top = middle - (name.height + status.height) / 2.0;
    let _ = name.draw(cx.context, texts_x, top, cx.text());
    let ink = if said.tone == Tone::Bad {
        cx.tone(look::RED)
    } else {
        quiet
    };
    let _ = status.draw(cx.context, texts_x, top + name.height, ink);
}

/// The radios' switches' height.
const SWITCH_HEIGHT: f64 = 36.0;

/// Wi-Fi's and Bluetooth's switches side by side in `rect`: pressed to turn it the other way.
fn draw_switches(cx: &Cx, radios: Radios, chosen: Option<usize>, rect: Rect) {
    let gap = cx.px(GAP);
    let half = ((rect.w - gap) / 2.0).floor();
    let items = [
        (Radio::WiFi, "isle-wifi-symbolic", "Wi-Fi", radios[0]),
        (
            Radio::Bluetooth,
            "isle-bluetooth-symbolic",
            "Bluetooth",
            radios[1],
        ),
    ];
    for (index, (radio, icon, name, state)) in items.into_iter().enumerate() {
        let x = rect.x + index as f64 * (half + gap);
        let button = Rect::new(x, rect.y, half, rect.h);
        let label = match state {
            // The switch says which.
            Some(_) => name.to_owned(),
            None => format!("{name}: none"),
        };
        let ask = Action::Devices(Ask::Radio(radio));
        cx.switch_row(button, Some(icon), &label, state, ask);
        if chosen == Some(index) {
            let edge = [button.x, button.y, button.w, button.h];
            let _ = paint::outline_pill(cx.context, edge, button.h / 2.0, cx.text(), cx.px(1.5));
        }
    }
}

/// What a key says to the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Next,
    Before,
    Press,
    Up,
    Down,
}

/// What a click on the page asks for: Wi-Fi or Bluetooth turned the other way.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Radio(Radio),
}

#[cfg(test)]
mod tests {
    use crate::devices::{Device, Link, Via, device_icon};
    use crate::win::pages::Kind;
    use crate::win::shelf::tests::{picture, run_for};
    use crate::win::with_app;

    #[test]
    fn the_keyboard_goes_over_the_switches_there_are() {
        use super::{Ask, DevicesPage, Key, Radio};
        let mut page = DevicesPage {
            radios: [Some(true), Some(false)],
            ..Default::default()
        };
        // Nothing chosen, nothing pressed.
        assert_eq!(page.key(Key::Press), None);
        assert_eq!(page.key(Key::Next), Some(None));
        assert_eq!(page.key(Key::Press), Some(Some(Ask::Radio(Radio::WiFi))));
        page.key(Key::Next);
        assert_eq!(
            page.key(Key::Press),
            Some(Some(Ask::Radio(Radio::Bluetooth)))
        );
        page.key(Key::Next);
        assert_eq!(page.chosen.get(), Some(0));
        // No Wi-Fi here: only the other one is there to choose.
        page.radios[0] = None;
        assert_eq!(page.key(Key::Press), None);
        page.key(Key::Before);
        assert_eq!(page.chosen.get(), Some(1));
        page.radios[1] = None;
        assert_eq!(page.key(Key::Next), None);
    }

    /// The page and Home's card as they show made-up devices, for `ONDAERO_TEST_SHOTS`: a level now, an old one, one
    /// charging, a receiver alone, none known.
    #[test]
    #[ignore = "needs a desktop: ONDAERO_TEST_HOME"]
    fn how_the_devices_look() {
        let home = std::path::PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap());
        let dir = crate::win::paths::roaming();
        assert!(dir.starts_with(&home));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            r#"{"language": "russian", "check_updates": false, "voice_assistant": false, "clipboard_history": false,
                "devices_page": false, "alert_bluetooth": false, "alert_bluetooth_battery": false,
                "home_cards": ["devices", "calendar"]}"#,
        )
        .unwrap();
        unsafe {
            crate::win::RoInitialize(crate::win::RO_INIT_SINGLETHREADED).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let app = crate::win::start().unwrap();
            crate::win::APP.with(|slot| *slot.borrow_mut() = Some(app));
        }
        let device = |id: &str, name: &str, kind: &str, battery| Device {
            id: id.into(),
            name: name.into(),
            icon: device_icon(kind),
            battery,
            ..Default::default()
        };
        let mouse = Device {
            age: Some(120),
            link: Link::Receiver,
            via: Via::Receiver,
            ..device("a", "HATOR Pulsar 3 Wireless", "input-mouse", Some(47))
        };
        let keyboard = Device {
            link: Link::Receiver,
            ..device("b", "AJAZZ AK980 PRO", "input-keyboard", None)
        };
        let laptop = Device {
            charging: true,
            via: Via::Network,
            ..device("c", "Ноутбук", "computer", Some(12))
        };
        let buds = Device {
            via: Via::Bluetooth,
            ..device("d", "Наушники", "audio-headphones", Some(9))
        };
        let speaker = Device {
            via: Via::Bluetooth,
            ..device("e", "Колонка на кухне", "audio-speakers", None)
        };
        let phone = device("f", "Телефон", "phone", Some(100));
        let sets = [
            ("d0", vec![]),
            ("d1", vec![mouse.clone(), laptop.clone()]),
            ("d2", vec![keyboard.clone(), buds.clone(), speaker.clone()]),
            ("d3", vec![mouse, laptop, keyboard, buds, speaker, phone]),
        ];
        let island = with_app(|app| app.island.hwnd).unwrap();
        for (name, devices) in sets {
            for (page, kind) in [("page", Kind::Devices), ("home", Kind::Home)] {
                with_app(|app| {
                    app.island.devices.on = true;
                    app.island.devices.devices = devices.clone();
                    app.island.devices.radios = [Some(true), Some(!devices.is_empty())];
                    app.island.show_page(kind);
                    app.island
                        .go(&app.graphics, crate::layout::State::Open, &app.settings);
                    app.island.changed(&app.graphics, &app.settings);
                });
                run_for(1100);
                picture(&format!("{name}-{page}"), island);
            }
        }
    }
}
