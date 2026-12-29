// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::cell::Cell;

use super::apps::{Glass, PAGE_TOP, faded, scroll_by};
use super::{Action, HOVER};
use super::{Cx, Rect};
use crate::battery::Place;
use crate::devices::{Device, Tone, percent_text};
use crate::look;
use crate::win::desk::switches::Radio;
use crate::win::dongles::Radios;
use crate::win::text::Style;
use crate::win::{battery, paint};

/// The room between cards, and a card's height (GAP, CARD_HEIGHT); three rows of them show at once (ROWS_SHOWN).
const GAP: f64 = 8.0;
const CARD_HEIGHT: f64 = 52.0;
const ROWS_SHOWN: usize = 3;
/// A card: its corners, and its paddings, gap between parts, tile, tile's corners, icon, the room between its name and
/// status, as it is and denser with three rows.
const CARD_RADIUS: f64 = 12.0;
struct Card {
    left: f64,
    right: f64,
    spacing: f64,
    tile: f64,
    tile_radius: f64,
    icon: f64,
    texts: f64,
    name: Style,
    status: Style,
}
const CARD: Card = Card {
    left: 10.0,
    right: 14.0,
    spacing: 12.0,
    tile: 32.0,
    tile_radius: 8.0,
    icon: 16.0,
    texts: 2.0,
    name: Style::DeviceName,
    status: Style::DeviceStatus,
};
const DENSE: Card = Card {
    left: 7.0,
    right: 12.0,
    spacing: 10.0,
    tile: 28.0,
    tile_radius: 7.0,
    icon: 14.0,
    texts: 0.0,
    name: Style::DeviceNameDense,
    status: Style::DeviceStatusDense,
};
/// The status's dot (6 px, 6 before its word) (`.isle-device-dot`, `.isle-device-status`).
const DOT: f64 = 6.0;
const STATUS_SPACING: f64 = 6.0;
/// Green and red, and on glass their lighter tones (`#isleIsland.isle-translucent .isle-device-...`).
const GREEN_GLASS: [f64; 3] = [
    0x6f as f64 / 255.0,
    0xe0 as f64 / 255.0,
    0x8f as f64 / 255.0,
];
const RED_GLASS: [f64; 3] = [1.0, 0x96 as f64 / 255.0, 0x8d as f64 / 255.0];

#[derive(Default)]
pub struct DevicesPage {
    /// Settings → Pages → Devices.
    pub on: bool,
    /// The glass's tint (Settings): dark glass makes the cards' fill its own.
    pub tint: u8,
    /// The connected devices, in the order they came.
    pub devices: Vec<Device>,
    /// Wi-Fi's and Bluetooth's switches.
    pub radios: Radios,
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

    pub fn draw(&self, cx: &Cx, area: Rect) {
        let glass = Glass::of(cx, self.tint);
        // The radios' switches along the top, the cards under them.
        let switches = cx.px(SWITCH_HEIGHT);
        let top = area.y + cx.px(PAGE_TOP);
        draw_switches(
            cx,
            self.radios,
            Rect::new(area.x, top, area.w, switches),
            &glass,
        );
        let count = self.devices.len();
        let below = switches + cx.px(GAP);
        if count == 0 {
            let words = if self.radios[1] == Some(false) {
                "Bluetooth is off. Turn it on above to see your devices"
            } else {
                "No devices connected"
            };
            if let Some(text) = cx.lines(words, Style::DeviceStatus, area.w) {
                let _ = text.draw(
                    cx.context,
                    area.x + (area.w - text.width) / 2.0,
                    top + below + (area.bottom() - top - below - text.height) / 2.0,
                    cx.white(glass.quiet(0.55, 0.7)),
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
        // Up to three a row each, then two side by side; three rows to the page share its height, 52 px at most.
        let columns = if count <= 3 || cx.upright { 1 } else { 2 };
        let rows = count.div_ceil(columns);
        let gap = cx.px(GAP);
        let row = if rows < ROWS_SHOWN {
            cx.px(CARD_HEIGHT)
        } else {
            cx.px(CARD_HEIGHT)
                .min(((view.h - gap * (ROWS_SHOWN - 1) as f64) / ROWS_SHOWN as f64).floor())
        };
        let card = if rows >= ROWS_SHOWN { &DENSE } else { &CARD };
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
                let cell = (view.w - gap * (mates - 1) as f64) / mates as f64;
                let x = (view.x + (index % columns) as f64 * (cell + gap)).round();
                let y = view.y + (index / columns) as f64 * (row + gap) - scrolled;
                if y + row < view.y || y > view.bottom() {
                    continue;
                }
                let right = (view.x + (index % columns) as f64 * (cell + gap) + cell).round();
                draw_card(cx, device, Rect::new(x, y, right - x, row), card, &glass);
            }
        });
    }
}

/// One device's card in `rect`: its tile and icon, its name and status, its battery at the right.
fn draw_card(cx: &Cx, device: &Device, rect: Rect, card: &Card, glass: &Glass) {
    let flat = cx.white(match (glass.on, glass.dark) {
        (true, true) => 0.1,
        (true, false) => 0.08,
        (false, _) => 0.07,
    });
    cx.pill(rect, cx.px(CARD_RADIUS), flat);
    let middle = rect.y + rect.h / 2.0;
    let percent = device.battery;
    let tone = |black: [f64; 3], glass_tone: [f64; 3]| if glass.on { glass_tone } else { black };
    let green = tone(look::GREEN, GREEN_GLASS);
    let red = tone(look::RED, RED_GLASS);

    // The tile and the device's icon on it.
    let tile = cx.px(card.tile);
    let tile_rect = Rect::new(rect.x + cx.px(card.left), middle - tile / 2.0, tile, tile);
    let flat = cx.white(if glass.dark { 0.1 } else { 0.14 });
    cx.pill(tile_rect, cx.px(card.tile_radius), flat);
    let icon = cx.px(card.icon);
    let (tx, ty) = tile_rect.middle();
    cx.icon(device.icon, tx - icon / 2.0, ty - icon / 2.0, icon, 1.0);

    // The battery at the right end (or "No battery info" in its place); the name gives way.
    let end = rect.right() - cx.px(card.right);
    let quiet = cx.white(glass.quiet(0.55, 0.7));
    // A level of a while ago is words, as faint as its age beside the name: a battery drawn is the level now.
    let words = match (percent, device.age) {
        (Some(level), Some(_)) => Some(percent_text(f64::from(level))),
        (Some(_), None) => None,
        (None, _) => Some("No battery info".to_owned()),
    };
    let power_left = match (words, percent) {
        (Some(words), _) => match cx.line(&words, card.status) {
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

    // Its name, and how it is ("Connected", "Low battery" in red, "Charge as of 2 h ago") after a dot.
    let texts_x = tile_rect.right() + cx.px(card.spacing);
    let texts_w = (power_left - cx.px(card.spacing) - texts_x).max(0.0);
    let name = cx.fitted(&device.name, card.name, texts_w);
    let said = device.status();
    let status_w = (texts_w - cx.px(DOT + STATUS_SPACING)).max(0.0);
    let status = cx
        .line(&said.text, card.status)
        .filter(|text| text.width <= status_w)
        .or_else(|| cx.fitted(&said.short, card.status, status_w));
    let (Some(name), Some(status)) = (name, status) else {
        return;
    };
    let status_h = status.height.max(cx.px(DOT));
    let top = middle - (name.height + cx.px(card.texts) + status_h) / 2.0;
    let _ = name.draw(cx.context, texts_x, top, cx.white(1.0));
    let status_middle = top + name.height + cx.px(card.texts) + status_h / 2.0;
    let dot = cx.px(DOT);
    let _ = paint::circle(
        cx.context,
        texts_x + dot / 2.0,
        status_middle,
        dot / 2.0,
        match said.tone {
            Tone::Good => cx.rgba(green, 1.0),
            Tone::Bad => cx.rgba(red, 1.0),
            Tone::Neutral => cx.white(0.45),
        },
    );
    let status_x = texts_x + dot + cx.px(STATUS_SPACING);
    let _ = status.draw(
        cx.context,
        status_x,
        status_middle - status.height / 2.0,
        if said.tone == Tone::Bad {
            cx.rgba(red, 1.0)
        } else {
            quiet
        },
    );
}

/// The radios' switches' height.
const SWITCH_HEIGHT: f64 = 34.0;

/// Wi-Fi's and Bluetooth's switches side by side in `rect`: each lit while on, pressed to turn it the other way.
fn draw_switches(cx: &Cx, radios: Radios, rect: Rect, glass: &Glass) {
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
        let on = state == Some(true);
        let lit = cx.hover(button, HOVER);
        let fill = if on {
            cx.rgba(
                if glass.on { GREEN_GLASS } else { look::GREEN },
                0.35 + 0.1 * lit,
            )
        } else {
            cx.white(0.07 + 0.05 * lit)
        };
        cx.pill(button, button.h / 2.0, fill);
        let size = cx.px(16.0);
        let icon_x = button.x + cx.px(14.0);
        let middle = button.y + button.h / 2.0;
        cx.icon(
            icon,
            icon_x,
            middle - size / 2.0,
            size,
            if state.is_some() { 1.0 } else { 0.4 },
        );
        let label = match state {
            Some(true) => format!("{name}: on"),
            Some(false) => format!("{name}: off"),
            None => format!("{name}: none"),
        };
        if let Some(text) = cx.fitted(&label, Style::DeviceName, button.w - cx.px(44.0)) {
            let _ = text.draw(
                cx.context,
                icon_x + size + cx.px(10.0),
                middle - text.height / 2.0,
                cx.white(if state.is_some() { 1.0 } else { 0.5 }),
            );
        }
        if state.is_some() {
            cx.target(button, Action::Devices(Ask::Radio(radio)));
        }
    }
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
