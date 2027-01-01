// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use ondaero_core::battery::{DeviceBatteries, low_level};

/// At or under this a battery is low: its level turns red (LOW_BATTERY in widgets.js).
pub const LOW_BATTERY: u8 = 20;
/// A device that connects is told of once it has held this long, its battery read by then (BATTERY_GRACE).
pub const BATTERY_GRACE_MS: i64 = 2500;
/// Plugged in and out again within this, as a charge limit can make a battery seem to, alerts once (FLAP_WINDOW).
pub const FLAP_WINDOW_MS: i64 = 30_000;
/// How long an alert shows: a change (STATUS_DURATION), and a low battery (REMINDER_DURATION) in alerts.js.
pub const STATUS_MS: u32 = 2600;
pub const REMINDER_MS: u32 = 8000;

/// BlueZ's icon name for a classic device's class of device (`class_to_icon` in BlueZ's dbus-common.c), which
/// GNOME shows: the class's major and minor parts rebuilt as one number.
pub fn class_icon(major: u32, minor: u32) -> Option<&'static str> {
    let class = (major & 0x1f) << 8 | (minor & 0x3f) << 2;
    match (class & 0x1f00) >> 8 {
        0x01 => Some("computer"),
        0x02 => match (class & 0xfc) >> 2 {
            0x01 | 0x02 | 0x03 | 0x05 => Some("phone"),
            0x04 => Some("modem"),
            _ => None,
        },
        0x03 => Some("network-wireless"),
        0x04 => match (class & 0xfc) >> 2 {
            0x01 | 0x02 => Some("audio-headset"),
            0x06 => Some("audio-headphones"),
            0x0b..=0x0d => Some("camera-video"),
            _ => Some("audio-card"),
        },
        0x05 => match (class & 0xc0) >> 6 {
            0x00 => matches!((class & 0x1e) >> 2, 0x01 | 0x02).then_some("input-gaming"),
            0x01 => Some("input-keyboard"),
            0x02 => Some(if (class & 0x1e) >> 2 == 0x05 {
                "input-tablet"
            } else {
                "input-mouse"
            }),
            _ => None,
        },
        0x06 if class & 0x80 != 0 => Some("printer"),
        0x06 if class & 0x20 != 0 => Some("camera-photo"),
        _ => None,
    }
}

/// BlueZ's icon name for a Bluetooth LE device's appearance (`gap_appearance_to_icon`), and the Bluetooth SIG's
/// audio categories newer BlueZ names the same way (a speaker, earbuds or a headset).
pub fn appearance_icon(appearance: u32) -> Option<&'static str> {
    match (appearance & 0xffc0) >> 6 {
        0x01 => Some("phone"),
        0x02 => Some("computer"),
        0x05 => Some("video-display"),
        0x0a => Some("multimedia-player"),
        0x0b => Some("scanner"),
        0x0f => match appearance & 0x3f {
            0x01 => Some("input-keyboard"),
            0x02 => Some("input-mouse"),
            0x03 | 0x04 => Some("input-gaming"),
            0x05 => Some("input-tablet"),
            0x08 => Some("scanner"),
            _ => None,
        },
        0x21 => Some("audio-speakers"),
        0x25 => Some("audio-headphones"),
        _ => None,
    }
}

/// Isle's own icon for a device by BlueZ's name for its kind (widgets.js's `deviceIcon` through OWN_ICONS): one
/// Isle has none for (a printer, a watch) gets Bluetooth's.
pub fn device_icon(name: &str) -> &'static str {
    // OWN_ICONS' keys a device's kind can have, longest first as `ownName` tries them; a "-symbolic" at the end, and
    // a part after a key (BlueZ's "camera-video"), go by the key.
    const OWN: [(&str, &str); 13] = [
        ("network-wireless", "isle-wifi-symbolic"),
        ("audio-headphones", "isle-headphones-symbolic"),
        ("audio-speakers", "isle-speaker-device-symbolic"),
        ("input-keyboard", "isle-keyboard-symbolic"),
        ("video-display", "isle-display-symbolic"),
        ("audio-headset", "isle-headphones-symbolic"),
        ("input-gaming", "isle-gamepad-symbolic"),
        ("input-tablet", "isle-tablet-symbolic"),
        ("input-mouse", "isle-mouse-symbolic"),
        ("audio-card", "isle-speaker-2-symbolic"),
        ("computer", "isle-laptop-symbolic"),
        ("camera", "isle-video-symbolic"),
        ("phone", "isle-smartphone-symbolic"),
    ];
    let base = name.strip_suffix("-symbolic").unwrap_or(name);
    OWN.iter()
        .find(|(key, _)| {
            base == *key
                || base
                    .strip_prefix(key)
                    .and_then(|rest| rest.strip_prefix('-'))
                    .is_some_and(|state| !other_state(state))
        })
        .map_or("isle-bluetooth-symbolic", |(_, icon)| icon)
}

/// A state a key's glyph does not show ("camera-disabled" is not "camera"): OTHER_STATE in widgets.js.
fn other_state(rest: &str) -> bool {
    const STATES: [&str; 10] = [
        "disabled",
        "muted",
        "off",
        "offline",
        "disconnected",
        "none",
        "no-route",
        "acquiring",
        "error",
        "blocked",
    ];
    STATES.iter().any(|state| {
        rest == *state
            || rest.starts_with(&format!("{state}-"))
            || rest.ends_with(&format!("-{state}"))
            || rest.contains(&format!("-{state}-"))
    })
}

/// A battery on its side; at or under LOW_BATTERY the low one (alerts.js's `batteryIcon`).
pub fn battery_icon(percent: f64) -> &'static str {
    if percent <= f64::from(LOW_BATTERY) {
        "isle-battery-low-symbolic"
    } else {
        "isle-battery-symbolic"
    }
}

/// "42%", rounded (alerts.js's `percentText`).
pub fn percent_text(value: f64) -> String {
    format!("{}%", value.round() as i64)
}

/// An answer about a device's battery is the level now for this long (three questions to a receiver); after that it
/// is told with its age, and after a day not at all.
pub const FRESH_SECS: u64 = 60;
const FORGOTTEN_SECS: u64 = 24 * 60 * 60;

/// How old an answer `elapsed` seconds ago is: none of it left to show after a day; `Some(None)` while it is the
/// level now, else its age in minutes, in steps, so what is shown changes only now and then.
pub fn age(elapsed: u64, fresh: u64) -> Option<Option<u32>> {
    let minutes = (elapsed / 60) as u32;
    match elapsed {
        _ if elapsed < fresh => Some(None),
        _ if elapsed >= FORGOTTEN_SECS => None,
        _ if minutes < 5 => Some(Some(minutes.max(1))),
        _ if minutes < 60 => Some(Some(minutes / 5 * 5)),
        _ => Some(Some(minutes / 60 * 60)),
    }
}

/// "5 min ago", "2 h ago".
fn ago(minutes: u32) -> String {
    if minutes < 60 {
        format!("{minutes} min ago")
    } else {
        format!("{} h ago", minutes / 60)
    }
}

/// What is known of a device's connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Link {
    #[default]
    Connected,
    /// Its receiver is plugged in; the device itself does not answer (asleep, off or on its cable).
    Receiver,
    /// Its receiver is plugged in, but Windows does not let it be asked (another program has it, say).
    Closed,
}

/// What a device is connected through, where that is known: its cable tells nothing of its radio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Via {
    #[default]
    Unknown,
    Bluetooth,
    /// A 2.4G receiver of its own.
    Receiver,
    /// It tells of itself over the network: a phone, another computer.
    Network,
}

/// How a device is, as its card says it: the words, and whether they are good, bad or neither.
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub text: String,
    /// The same without what it is connected through, where there is less room.
    pub short: String,
    pub tone: Tone,
}

/// A connected device as the page and its alerts show it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Device {
    /// What tells it from the others (its place in Windows' list of devices).
    pub id: String,
    pub name: String,
    /// Isle's icon for its kind.
    pub icon: &'static str,
    /// Its battery, 0 to 100, if it says: the last it said, `age` minutes ago if it is not the level now.
    pub battery: Option<u8>,
    pub age: Option<u32>,
    /// It says it is charging. A cable alone does not mean it.
    pub charging: bool,
    pub link: Link,
    pub via: Via,
}

/// Which of `devices` are one and the same, each group by their places in the list: a phone or a computer that is here
/// over Bluetooth and tells of itself over the network too. Two of one name that are here in the same way are two.
fn same(devices: &[Device]) -> Vec<Vec<usize>> {
    let key = |device: &Device| {
        let moves = [device_icon("phone"), device_icon("computer")].contains(&device.icon);
        moves.then(|| (device.name.trim().to_lowercase(), device.icon))
    };
    let keys: Vec<_> = devices.iter().map(key).collect();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for at in 0..devices.len() {
        let mates = keys[at].as_ref().map(|own| {
            (0..devices.len())
                .filter(|&other| keys[other].as_ref() == Some(own))
                .collect::<Vec<_>>()
        });
        let one = mates.filter(|mates| {
            let ways: Vec<Via> = mates.iter().map(|&at| devices[at].via).collect();
            ways.iter()
                .all(|way| ways.iter().filter(|other| *other == way).count() == 1)
        });
        match one {
            Some(mates) if mates[0] == at => groups.push(mates),
            Some(_) => {}
            None => groups.push(vec![at]),
        }
    }
    groups
}

/// One card for each device, where it came first: of one told of in several ways the one that knows its level now.
pub fn cards(devices: &[Device]) -> Vec<Device> {
    same(devices)
        .into_iter()
        .map(|group| {
            let exact = |device: &Device| match device.via {
                // Asked itself, by its cable; told by itself; as its headset profile rounds it.
                Via::Unknown | Via::Receiver => 2,
                Via::Network => 1,
                Via::Bluetooth => 0,
            };
            let best = group
                .iter()
                .map(|&at| &devices[at])
                .max_by_key(|device| {
                    let known = device.battery.is_some();
                    (known && device.age.is_none(), known, exact(device))
                })
                .expect("a group has one");
            Device {
                charging: group.iter().any(|&at| devices[at].charging),
                ..best.clone()
            }
        })
        .collect()
}

/// The numbers devices of one name are told apart by: "Mouse", "Mouse (2)". Each keeps its own while the program runs,
/// so what was the second stays it when the first is back.
#[derive(Debug, Default)]
pub struct Numbers(std::collections::HashMap<String, usize>);

impl Numbers {
    pub fn tell_apart(&mut self, devices: &mut [Device]) {
        let groups = same(devices);
        let named = |group: &[usize], devices: &[Device]| devices[group[0]].name.clone();
        let names: Vec<String> = groups.iter().map(|group| named(group, devices)).collect();
        for (at, group) in groups.iter().enumerate() {
            let twins = |other: &usize| names[*other] == names[at];
            let alone = (0..groups.len()).filter(twins).count() == 1;
            let key = |place: &usize| format!("{}\n{}", names[at], devices[*place].id);
            let had = group
                .iter()
                .find_map(|place| self.0.get(&key(place)).copied());
            let number = had.unwrap_or_else(|| {
                let own = format!("{}\n", names[at]);
                let taken: Vec<usize> = self
                    .0
                    .iter()
                    .filter(|(key, _)| key.starts_with(&own))
                    .map(|(_, number)| *number)
                    .collect();
                (1..).find(|number| !taken.contains(number)).unwrap_or(1)
            });
            for place in group {
                let key = key(place);
                self.0.insert(key, number);
            }
            if number > 1 && !alone {
                for &place in group {
                    devices[place].name = format!("{} ({number})", names[at]);
                }
            }
        }
    }
}

/// One receiver among others of its model, from its HID path: the same for all of its parts, another for each
/// receiver ("8&1a2b3c4d" of "\\\\?\\HID#VID_379A&PID_3907&MI_01&Col05#8&1a2b3c4d&0&0004#{…}").
pub fn receiver_instance(path: &str) -> String {
    let instance = path.split('#').nth(2).unwrap_or(path);
    let parts: Vec<&str> = instance.split('&').take(2).collect();
    parts.join("&").to_lowercase()
}

impl Device {
    /// Low now: not a level of hours ago, nor one on its way up.
    pub fn low(&self) -> bool {
        self.age.is_none()
            && !self.charging
            && self.battery.is_some_and(|level| level <= LOW_BATTERY)
    }

    pub fn status(&self) -> Status {
        let (text, tone): (String, Tone) = match self.age {
            Some(minutes) if self.battery.is_some() => {
                (format!("Charge as of {}", ago(minutes)), Tone::Neutral)
            }
            _ if self.charging => ("Charging".into(), Tone::Good),
            _ if self.low() => ("Low battery".into(), Tone::Bad),
            _ if let Some(words) = self.silent() => (words.into(), Tone::Neutral),
            _ => ("Connected".into(), Tone::Good),
        };
        let through = match self.via {
            Via::Bluetooth => " \u{b7} Bluetooth",
            Via::Receiver => " \u{b7} receiver",
            Via::Network => " \u{b7} network",
            Via::Unknown => "",
        };
        // An old level and a receiver alone say how it is with the connection already.
        let known = self.age.is_none() && (self.link == Link::Connected || self.battery.is_some());
        Status {
            text: if known {
                format!("{text}{through}")
            } else {
                text.clone()
            },
            short: text,
            tone,
        }
    }

    /// What is known of a device that says nothing of itself, its receiver alone being here.
    fn silent(&self) -> Option<&'static str> {
        match self.link {
            _ if self.battery.is_some() => None,
            Link::Connected => None,
            Link::Receiver => Some("Receiver only"),
            Link::Closed => Some("Receiver can\u{2019}t be read"),
        }
    }

    /// The same beside its level where there is little room: its level's age, or that it charges.
    pub fn short(&self) -> Option<String> {
        match self.age {
            Some(minutes) => Some(ago(minutes)),
            None => self.charging.then(|| "Charging".into()),
        }
    }
}

/// What is worth telling of a device.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Connected(Device),
    Disconnected(Device),
    /// Its battery went under a low level (20, 10 or 5%), its level now in `battery`.
    Low(Device),
}

/// The connected devices shown, in the order they came, and those still settling.
#[derive(Debug, Default)]
pub struct Bluetooth {
    shown: Vec<Device>,
    /// Connected, told of once BATTERY_GRACE_MS has passed (by their id, and since when).
    waiting: Vec<(String, i64)>,
    lows: DeviceBatteries,
    /// The last level each device shown told, to see it go down past a reading without one. Never shown itself: how old
    /// it is is not known.
    last: std::collections::HashMap<String, u8>,
    /// Windows has listed what was there as Isle started: those are shown without an alert.
    started: bool,
}

impl Bluetooth {
    /// The devices shown, in order.
    pub fn devices(&self) -> &[Device] {
        &self.shown
    }

    /// The devices connected `now` (epoch ms) as Windows says; `complete` once it has listed all it knew at the
    /// start. What to tell of.
    pub fn update(&mut self, now: i64, connected: &[Device], complete: bool) -> Vec<Event> {
        if !self.started {
            if complete {
                self.started = true;
                self.shown = connected.to_vec();
                for device in connected {
                    self.keep(device);
                }
            }
            return Vec::new();
        }
        let mut events = Vec::new();
        let here = |id: &str| connected.iter().find(|device| device.id == id);
        // Gone: told of, if it had been shown; one that went before it was is no news.
        let mut kept = Vec::new();
        for device in std::mem::take(&mut self.shown) {
            match here(&device.id) {
                Some(now) => {
                    // Its first reading (or one before it is told of) is no way down.
                    // Nor is an old one, or one while it charges, anything to act on.
                    if let (Some(before), Some(level)) =
                        (self.last.get(&device.id).copied(), now.battery)
                        && now.age.is_none()
                        && !now.charging
                        && self.lows.reading(&device.id, before, level).is_some()
                    {
                        events.push(Event::Low(now.clone()));
                    }
                    self.keep(now);
                    kept.push(now.clone());
                }
                None => {
                    self.lows.forget(&device.id);
                    self.last.remove(&device.id);
                    events.push(Event::Disconnected(device));
                }
            }
        }
        self.shown = kept;
        self.waiting.retain(|(id, _)| here(id).is_some());
        for device in connected {
            let known = self.shown.iter().any(|d| d.id == device.id)
                || self.waiting.iter().any(|(id, _)| *id == device.id);
            if !known {
                self.waiting.push((device.id.clone(), now));
            }
        }
        // Held long enough: shown at the end, and told of with its battery as it is by now.
        let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|(_, since)| now - since >= BATTERY_GRACE_MS);
        self.waiting = waiting;
        for (id, _) in due {
            if let Some(device) = here(&id) {
                self.keep(device);
                self.shown.push(device.clone());
                events.push(Event::Connected(device.clone()));
            }
        }
        events
    }

    fn keep(&mut self, device: &Device) {
        if let Some(level) = device.battery {
            self.last.insert(device.id.clone(), level);
        }
    }

    /// When the next device waiting is due to be told of (epoch ms).
    pub fn next_due(&self) -> Option<i64> {
        self.waiting
            .iter()
            .map(|(_, since)| since + BATTERY_GRACE_MS)
            .min()
    }
}

/// The computer's battery as Windows reads it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Battery {
    pub percent: f64,
    /// On the charger, charging or not.
    pub plugged: bool,
    /// On the charger and full.
    pub full: bool,
}

/// What is worth telling of the computer's battery.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PowerEvent {
    Plugged { plugged: bool, percent: f64 },
    Low { percent: f64 },
    Full,
}

/// The battery's last reading and its alerts so far (power.rs's watch loop).
#[derive(Debug, Default)]
pub struct Power {
    previous: Option<Battery>,
    /// When the charger last was told of (epoch ms).
    told_plug: Option<i64>,
    /// The lowest level warned about since the charger was unplugged.
    warned: Option<f64>,
}

impl Power {
    /// A new reading at `now` (epoch ms), none without a battery; what to tell of.
    pub fn reading(&mut self, now: i64, current: Option<Battery>) -> Option<PowerEvent> {
        let event = match (self.previous, current) {
            (Some(before), Some(after)) if before.plugged != after.plugged => {
                let flapping = self.told_plug.is_some_and(|at| now - at < FLAP_WINDOW_MS);
                self.told_plug = Some(now);
                (!flapping).then_some(PowerEvent::Plugged {
                    plugged: after.plugged,
                    percent: after.percent,
                })
            }
            (Some(before), Some(after)) if !before.full && after.full && after.plugged => {
                Some(PowerEvent::Full)
            }
            (Some(before), Some(after)) if !after.plugged => {
                low_level(before.percent, after.percent, self.warned).map(|level| {
                    self.warned = Some(level);
                    PowerEvent::Low {
                        percent: after.percent,
                    }
                })
            }
            _ => None,
        };
        if current.is_some_and(|battery| battery.plugged) {
            self.warned = None;
        }
        self.previous = current;
        event
    }
}

/// How an alert looks: good (green), bad (red), or neutral (white on grey).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    Bad,
    Neutral,
}

/// What an alert says and shows (alerts.js's `system`).
#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    /// Its key: one with the same replaces it.
    pub key: String,
    pub icon: &'static str,
    /// The ring round the icon, 0 to 1, and the icon's size in it; none for the icon alone on its badge.
    pub ring: Option<(f64, f64)>,
    pub title: String,
    pub subtitle: &'static str,
    /// The figure at its right end.
    pub value: Option<String>,
    pub tone: Tone,
    pub millis: u32,
}

/// The battery's alert for `event` (`power`, `battery_low`, `battery_full`).
pub fn power_told(event: PowerEvent) -> Told {
    match event {
        PowerEvent::Plugged { plugged, percent } => Told {
            key: "power".into(),
            icon: if plugged {
                "isle-bolt"
            } else {
                battery_icon(percent)
            },
            // The bolt at the ring's own size (12), the battery a little larger (ringIconSize 14).
            ring: Some((percent / 100.0, if plugged { 12.0 } else { 14.0 })),
            title: if plugged { "Charging" } else { "On battery" }.into(),
            subtitle: if plugged {
                "Charger connected"
            } else {
                "Charger disconnected"
            },
            value: Some(percent_text(percent)),
            tone: if plugged {
                Tone::Good
            } else if percent <= f64::from(LOW_BATTERY) {
                Tone::Bad
            } else {
                Tone::Neutral
            },
            millis: STATUS_MS,
        },
        PowerEvent::Low { percent } => Told {
            key: "power".into(),
            icon: battery_icon(percent),
            ring: Some((percent / 100.0, 14.0)),
            title: "Low battery".into(),
            subtitle: "Plug in your charger soon",
            value: Some(percent_text(percent)),
            tone: Tone::Bad,
            millis: REMINDER_MS,
        },
        PowerEvent::Full => Told {
            key: "power".into(),
            icon: "isle-bolt",
            ring: Some((1.0, 12.0)),
            title: "Fully charged".into(),
            subtitle: "You can unplug your charger",
            value: Some("100%".into()),
            tone: Tone::Good,
            millis: STATUS_MS,
        },
    }
}

/// The alert of another device charged as far as the shared settings say (80%, as they come).
pub fn charged_told(name: &str, level: u8) -> Told {
    let percent = f64::from(level);
    Told {
        key: format!("charged:{name}"),
        icon: "isle-bolt",
        ring: Some((percent / 100.0, 12.0)),
        title: name.to_owned(),
        subtitle: "You can unplug your charger",
        value: Some(percent_text(percent)),
        tone: Tone::Good,
        millis: STATUS_MS,
    }
}

/// A device's alert for `event` (`bluetooth`, `bluetooth_low`).
pub fn device_told(event: &Event) -> Told {
    let (device, connected, low) = match event {
        Event::Connected(device) => (device, true, false),
        Event::Disconnected(device) => (device, false, false),
        Event::Low(device) => (device, true, true),
    };
    // A level of a while ago is no news.
    let battery = device.battery.filter(|_| connected && device.age.is_none());
    let percent = battery.map(f64::from);
    Told {
        key: format!("bluetooth:{}", device.id),
        icon: device.icon,
        ring: percent.map(|percent| (percent / 100.0, 12.0)),
        title: device.name.clone(),
        subtitle: if low {
            "Low battery"
        } else if connected && let Some(words) = device.silent() {
            words
        } else if connected {
            "Connected"
        } else {
            "Disconnected"
        },
        value: percent.map(percent_text),
        tone: if low {
            Tone::Bad
        } else if !connected || device.silent().is_some() {
            Tone::Neutral
        } else if device.low() {
            Tone::Bad
        } else {
            Tone::Good
        },
        millis: if low { REMINDER_MS } else { STATUS_MS },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, battery: Option<u8>) -> Device {
        Device {
            id: id.into(),
            name: format!("Device {id}"),
            icon: "isle-headphones-symbolic",
            battery,
            ..Default::default()
        }
    }

    #[test]
    fn many_devices_coming_and_going_leave_nothing_behind() {
        let all: Vec<Device> = (0..60)
            .map(|n| Device {
                id: format!("device-{n}"),
                // Three of each name.
                name: format!("Mouse {}", n / 3),
                battery: Some(50),
                ..Default::default()
            })
            .collect();
        let (mut bluetooth, mut numbers) = (Bluetooth::default(), Numbers::default());
        bluetooth.update(0, &[], true);
        let mut now = 0;
        for _ in 0..200 {
            let mut here = all.clone();
            numbers.tell_apart(&mut here);
            bluetooth.update(now, &here, true);
            now += BATTERY_GRACE_MS;
            assert_eq!(bluetooth.update(now, &here, true).len(), all.len());
            assert_eq!(bluetooth.update(now, &[], true).len(), all.len());
            now += 1;
        }
        assert!(bluetooth.shown.is_empty() && bluetooth.waiting.is_empty());
        assert!(bluetooth.last.is_empty() && bluetooth.next_due().is_none());
        // Each keeps its number for when it is back, and no more.
        assert_eq!(numbers.0.len(), all.len());
    }

    #[test]
    fn a_level_ages_in_steps_and_is_let_go_after_a_day() {
        assert_eq!(age(0, FRESH_SECS), Some(None));
        assert_eq!(age(59, FRESH_SECS), Some(None));
        assert_eq!(age(60, FRESH_SECS), Some(Some(1)));
        assert_eq!(age(5 * 60 - 1, FRESH_SECS), Some(Some(4)));
        assert_eq!(age(9 * 60, FRESH_SECS), Some(Some(5)));
        assert_eq!(age(59 * 60, FRESH_SECS), Some(Some(55)));
        assert_eq!(age(119 * 60, FRESH_SECS), Some(Some(60)));
        assert_eq!(age(24 * 3600 - 1, FRESH_SECS), Some(Some(23 * 60)));
        assert_eq!(age(24 * 3600, FRESH_SECS), None);
    }

    #[test]
    fn a_card_says_what_is_known_and_no_more() {
        let status = |device: Device| {
            let status = device.status();
            (status.text, status.tone)
        };
        let of = |battery, age, charging, link| Device {
            age,
            charging,
            link,
            ..device("a", battery)
        };
        let (on, dongle) = (Link::Connected, Link::Receiver);
        let is = |text: &str, tone| (text.to_owned(), tone);
        assert_eq!(
            status(of(Some(80), None, false, on)),
            is("Connected", Tone::Good)
        );
        assert_eq!(
            status(of(None, None, false, on)),
            is("Connected", Tone::Good)
        );
        // Nought is a level as any other.
        assert_eq!(
            status(of(Some(0), None, false, on)),
            is("Low battery", Tone::Bad)
        );
        assert_eq!(
            status(of(Some(5), None, true, on)),
            is("Charging", Tone::Good)
        );
        // Old: neither low nor charging is known any more.
        assert_eq!(
            status(of(Some(5), Some(120), true, dongle)),
            is("Charge as of 2 h ago", Tone::Neutral)
        );
        assert_eq!(
            status(of(Some(47), Some(5), false, on)),
            is("Charge as of 5 min ago", Tone::Neutral)
        );
        assert_eq!(
            status(of(None, None, false, dongle)),
            is("Receiver only", Tone::Neutral)
        );
        assert_eq!(
            status(of(None, None, false, Link::Closed)),
            is("Receiver can\u{2019}t be read", Tone::Neutral)
        );
    }

    #[test]
    fn a_card_says_what_the_device_is_connected_through() {
        let of = |battery, via| Device {
            via,
            ..device("a", battery)
        };
        assert_eq!(
            of(Some(80), Via::Bluetooth).status().text,
            "Connected \u{b7} Bluetooth"
        );
        assert_eq!(of(Some(80), Via::Bluetooth).status().short, "Connected");
        assert_eq!(
            of(None, Via::Receiver).status().text,
            "Connected \u{b7} receiver"
        );
        assert_eq!(
            of(Some(5), Via::Network).status().text,
            "Low battery \u{b7} network"
        );
        assert_eq!(of(Some(80), Via::Unknown).status().text, "Connected");
        let alone = Device {
            link: Link::Receiver,
            ..of(None, Via::Receiver)
        };
        assert_eq!(alone.status().text, "Receiver only");
    }

    #[test]
    fn two_of_one_name_keep_their_numbers() {
        let mut devices = [device("a", None), device("b", None), device("c", None)];
        devices[2].name = devices[0].name.clone();
        let fresh = devices.clone();
        let mut numbers = Numbers::default();
        let mut named = |devices: &[Device]| {
            let mut devices = devices.to_vec();
            numbers.tell_apart(&mut devices);
            devices.into_iter().map(|d| d.name).collect::<Vec<_>>()
        };
        assert_eq!(named(&devices), ["Device a", "Device b", "Device a (2)"]);
        // Alone it needs no number; the first back, in whatever order, each has its own again.
        assert_eq!(named(&fresh[2..]), ["Device a"]);
        devices.reverse();
        assert_eq!(named(&devices), ["Device a (2)", "Device b", "Device a"]);
    }

    #[test]
    fn a_phone_here_in_two_ways_has_one_card() {
        let phone = |id: &str, via, battery| Device {
            id: id.into(),
            name: "S23 Ultra".into(),
            icon: device_icon("phone"),
            battery,
            via,
            ..Default::default()
        };
        let air = phone("bt", Via::Bluetooth, Some(40));
        let net = Device {
            charging: true,
            ..phone("hub", Via::Network, Some(43))
        };
        let one = cards(&[air.clone(), device("m", Some(5)), net.clone()]);
        assert_eq!(one.len(), 2);
        assert_eq!((one[0].id.as_str(), one[0].battery), ("hub", Some(43)));
        assert!(one[0].charging);
        // The level now is better than an old one, whoever knows it.
        let old = Device {
            age: Some(60),
            charging: false,
            ..net.clone()
        };
        assert_eq!(cards(&[air.clone(), old])[0].id, "bt");
        // Two phones of one name on the network are two, and then nobody knows which is the one over Bluetooth.
        let other = phone("hub2", Via::Network, None);
        let mut three = vec![air, net, other];
        assert_eq!(cards(&three).len(), 3);
        Numbers::default().tell_apart(&mut three);
        assert_eq!(three[2].name, "S23 Ultra (3)");
        // Two mice of one name are two, by whatever they are connected.
        let mouse = |id: &str, via| Device {
            icon: device_icon("input-mouse"),
            ..phone(id, via, None)
        };
        let mice = [mouse("x", Via::Bluetooth), mouse("y", Via::Receiver)];
        assert_eq!(cards(&mice).len(), 2);
    }

    #[test]
    fn a_receiver_s_parts_are_one_and_two_receivers_two() {
        let of = |part: &str, instance: &str| {
            receiver_instance(&format!(
                "\\\\?\\HID#VID_379A&PID_3907&{part}#{instance}#{{4d1e55b2}}"
            ))
        };
        assert_eq!(
            of("MI_01&Col05", "8&1A2B3C4D&0&0004"),
            of("MI_01&Col06", "8&1a2b3c4d&0&0005")
        );
        assert_ne!(
            of("MI_01&Col05", "8&1a2b3c4d&0&0004"),
            of("MI_01&Col05", "8&2b2b3c4d&0&0004")
        );
        assert_eq!(receiver_instance("odd"), "odd");
    }

    #[test]
    fn an_old_level_or_one_charging_warns_of_nothing() {
        let mut bluetooth = Bluetooth::default();
        bluetooth.update(0, &[device("a", Some(25))], true);
        let old = Device {
            age: Some(5),
            ..device("a", Some(20))
        };
        assert!(bluetooth.update(1, &[old], true).is_empty());
        let mut bluetooth = Bluetooth::default();
        bluetooth.update(0, &[device("a", Some(25))], true);
        let charging = |level| Device {
            charging: true,
            ..device("a", Some(level))
        };
        assert!(bluetooth.update(1, &[charging(20)], true).is_empty());
        // Off the charger, the next level down is said.
        assert!(
            bluetooth
                .update(2, &[device("a", Some(12))], true)
                .is_empty()
        );
        assert_eq!(
            bluetooth.update(3, &[device("a", Some(10))], true),
            [Event::Low(device("a", Some(10)))]
        );
    }

    #[test]
    fn a_receiver_s_level_let_go_does_not_come_back() {
        let mut bluetooth = Bluetooth::default();
        bluetooth.update(0, &[device("dongle-1-2", Some(40))], true);
        bluetooth.update(1, &[device("dongle-1-2", None)], true);
        assert_eq!(bluetooth.devices()[0].battery, None);
    }

    #[test]
    fn a_receiver_alone_is_not_told_of_as_the_device() {
        let told = device_told(&Event::Connected(Device {
            link: Link::Receiver,
            ..device("dongle-1-2", None)
        }));
        assert_eq!(
            (told.subtitle, told.tone, told.value),
            ("Receiver only", Tone::Neutral, None)
        );
    }

    #[test]
    fn classes_read_as_bluez_names_them() {
        // Headphones: audio/video, minor 6; a headset, minor 1; a mouse; a keyboard; a gamepad; a phone; a laptop.
        assert_eq!(class_icon(0x04, 0x06), Some("audio-headphones"));
        assert_eq!(class_icon(0x04, 0x01), Some("audio-headset"));
        assert_eq!(class_icon(0x04, 0x05), Some("audio-card"));
        assert_eq!(class_icon(0x05, 0x20), Some("input-mouse"));
        assert_eq!(class_icon(0x05, 0x10), Some("input-keyboard"));
        assert_eq!(class_icon(0x05, 0x02), Some("input-gaming"));
        assert_eq!(class_icon(0x02, 0x03), Some("phone"));
        assert_eq!(class_icon(0x01, 0x03), Some("computer"));
        assert_eq!(class_icon(0x07, 0x01), None);
        assert_eq!(appearance_icon(0x03c2), Some("input-mouse"));
        assert_eq!(appearance_icon(0x03c1), Some("input-keyboard"));
        assert_eq!(appearance_icon(0x0941), Some("audio-headphones"));
        assert_eq!(appearance_icon(0x00c1), None);
    }

    #[test]
    fn icons_are_isles_own_or_bluetooths() {
        assert_eq!(device_icon("audio-headphones"), "isle-headphones-symbolic");
        assert_eq!(device_icon("audio-headset"), "isle-headphones-symbolic");
        assert_eq!(device_icon("input-mouse"), "isle-mouse-symbolic");
        assert_eq!(device_icon("phone"), "isle-smartphone-symbolic");
        assert_eq!(device_icon("computer"), "isle-laptop-symbolic");
        assert_eq!(device_icon("camera-video"), "isle-video-symbolic");
        assert_eq!(device_icon("video-display"), "isle-display-symbolic");
        assert_eq!(device_icon("network-wireless"), "isle-wifi-symbolic");
        assert_eq!(
            device_icon("audio-speakers"),
            "isle-speaker-device-symbolic"
        );
        assert_eq!(device_icon("camera-disabled"), "isle-bluetooth-symbolic");
        assert_eq!(device_icon("printer"), "isle-bluetooth-symbolic");
        assert_eq!(device_icon("modem"), "isle-bluetooth-symbolic");
    }

    #[test]
    fn what_was_there_at_the_start_is_shown_without_a_word() {
        let mut bluetooth = Bluetooth::default();
        assert!(
            bluetooth
                .update(0, &[device("a", Some(50))], false)
                .is_empty()
        );
        assert!(bluetooth.devices().is_empty());
        assert!(
            bluetooth
                .update(10, &[device("a", Some(50))], true)
                .is_empty()
        );
        assert_eq!(bluetooth.devices().len(), 1);
    }

    #[test]
    fn a_device_is_told_of_once_it_has_held() {
        let mut bluetooth = Bluetooth::default();
        bluetooth.update(0, &[], true);
        assert!(
            bluetooth
                .update(1_000, &[device("a", None)], true)
                .is_empty()
        );
        assert_eq!(bluetooth.next_due(), Some(3_500));
        // Its battery came meanwhile: told of with it.
        let events = bluetooth.update(3_500, &[device("a", Some(80))], true);
        assert_eq!(events, [Event::Connected(device("a", Some(80)))]);
        assert_eq!(bluetooth.next_due(), None);
        let events = bluetooth.update(9_000, &[], true);
        assert_eq!(events, [Event::Disconnected(device("a", Some(80)))]);
        assert!(bluetooth.devices().is_empty());
    }

    #[test]
    fn a_device_that_bounces_is_never_told_of() {
        let mut bluetooth = Bluetooth::default();
        bluetooth.update(0, &[], true);
        bluetooth.update(1_000, &[device("a", None)], true);
        assert!(bluetooth.update(2_000, &[], true).is_empty());
        assert!(bluetooth.update(5_000, &[], true).is_empty());
        assert_eq!(bluetooth.next_due(), None);
    }

    #[test]
    fn a_battery_going_low_is_told_once_per_level() {
        let mut bluetooth = Bluetooth::default();
        bluetooth.update(0, &[device("a", Some(25))], true);
        assert!(
            bluetooth
                .update(1, &[device("a", Some(21))], true)
                .is_empty()
        );
        assert_eq!(
            bluetooth.update(2, &[device("a", Some(20))], true),
            [Event::Low(device("a", Some(20)))]
        );
        assert!(
            bluetooth
                .update(3, &[device("a", Some(19))], true)
                .is_empty()
        );
        // A reading without a level: none is shown, and the next one is still seen to have gone down.
        assert!(bluetooth.update(4, &[device("a", None)], true).is_empty());
        assert_eq!(bluetooth.devices()[0].battery, None);
        assert_eq!(
            bluetooth.update(5, &[device("a", Some(10))], true),
            [Event::Low(device("a", Some(10)))]
        );
    }

    fn battery(percent: f64, plugged: bool) -> Option<Battery> {
        Some(Battery {
            percent,
            plugged,
            full: plugged && percent >= 100.0,
        })
    }

    #[test]
    fn the_charger_is_told_of_once_in_a_while() {
        let mut power = Power::default();
        assert_eq!(power.reading(0, battery(50.0, false)), None);
        assert_eq!(
            power.reading(1_000, battery(50.0, true)),
            Some(PowerEvent::Plugged {
                plugged: true,
                percent: 50.0
            })
        );
        // Out and in again at once: said already.
        assert_eq!(power.reading(5_000, battery(50.0, false)), None);
        assert_eq!(
            power.reading(60_000, battery(50.0, true)),
            Some(PowerEvent::Plugged {
                plugged: true,
                percent: 50.0
            })
        );
        assert_eq!(
            power.reading(70_000, battery(100.0, true)),
            Some(PowerEvent::Full)
        );
        assert_eq!(power.reading(80_000, battery(100.0, true)), None);
    }

    #[test]
    fn a_low_battery_is_told_at_each_level_until_plugged_in() {
        let mut power = Power::default();
        power.reading(0, battery(21.0, false));
        assert_eq!(
            power.reading(1, battery(20.0, false)),
            Some(PowerEvent::Low { percent: 20.0 })
        );
        assert_eq!(power.reading(2, battery(19.0, false)), None);
        assert_eq!(
            power.reading(3, battery(10.0, false)),
            Some(PowerEvent::Low { percent: 10.0 })
        );
        // Plugged in and out: each level again.
        power.reading(100_000, battery(10.0, true));
        power.reading(200_000, battery(11.0, false));
        assert_eq!(
            power.reading(200_001, battery(10.0, false)),
            Some(PowerEvent::Low { percent: 10.0 })
        );
        // No battery: nothing.
        assert_eq!(power.reading(300_000, None), None);
    }

    #[test]
    fn alerts_say_what_gnome_says() {
        let told = power_told(PowerEvent::Plugged {
            plugged: true,
            percent: 42.4,
        });
        assert_eq!(
            (
                told.title.as_str(),
                told.subtitle,
                told.value.as_deref(),
                told.tone
            ),
            ("Charging", "Charger connected", Some("42%"), Tone::Good)
        );
        let told = power_told(PowerEvent::Plugged {
            plugged: false,
            percent: 15.0,
        });
        assert_eq!(
            (told.icon, told.subtitle, told.tone),
            (
                "isle-battery-low-symbolic",
                "Charger disconnected",
                Tone::Bad
            )
        );
        let told = power_told(PowerEvent::Low { percent: 10.0 });
        assert_eq!(
            (told.title.as_str(), told.millis),
            ("Low battery", REMINDER_MS)
        );
        let told = device_told(&Event::Connected(device("a", Some(15))));
        assert_eq!(
            (told.subtitle, told.tone, told.value.as_deref()),
            ("Connected", Tone::Bad, Some("15%"))
        );
        let told = device_told(&Event::Disconnected(device("a", Some(15))));
        assert_eq!(
            (told.subtitle, told.tone, told.ring),
            ("Disconnected", Tone::Neutral, None)
        );
        let told = device_told(&Event::Low(device("a", Some(5))));
        assert_eq!((told.subtitle, told.millis), ("Low battery", REMINDER_MS));
        assert_eq!(told.key, "bluetooth:a");
    }
}
