// SPDX-License-Identifier: GPL-3.0-or-later

//! Devices on a 2.4G receiver of their own, whose battery Windows never hears of: each maker's software asks the
//! receiver in its own protocol. Polled off the island's thread every POLL while the page or an alert wants
//! devices; a receiver plugged in shows its device, its last battery kept with its age while the device sleeps.

use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use hidapi::{HidApi, HidDevice};

use super::adb::{Phone as AdbPhone, Server};
use super::desk::switches::{self, Radio};
use super::island::now_ms;
use crate::devices::{Device, FRESH_SECS, Link, Via, age, device_icon, receiver_instance};
use windows::Devices::Radios::RadioKind;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW,
    CM_Get_Device_Interface_ListW, CR_SUCCESS,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::{GUID, PCWSTR};

/// As often as AJAZZ's own driver asks; asked more often its receiver answers "no reading".
const POLL: Duration = Duration::from_secs(15);
/// How long an answer is waited for.
const ANSWER: Duration = Duration::from_millis(600);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Protocol {
    /// HATOR's (RongYuan) receiver, as HATOR Web SyncHUB speaks to it.
    Hator,
    /// AJAZZ's (Sonix) receiver, as AJAZZ's AK980 driver speaks to it.
    Ajazz,
}

struct Receiver {
    protocol: Protocol,
    vendor: u16,
    product: u16,
    name: &'static str,
    kind: &'static str,
}

const RECEIVERS: [Receiver; 2] = [
    Receiver {
        protocol: Protocol::Hator,
        vendor: 0x379a,
        product: 0x3907,
        name: "HATOR Pulsar 3 Wireless",
        kind: "input-mouse",
    },
    Receiver {
        protocol: Protocol::Ajazz,
        vendor: 0x0c45,
        product: 0xfefe,
        name: "AJAZZ AK980 PRO",
        kind: "input-keyboard",
    },
];

/// The phone tells its battery itself, over the home network: `GET /battery?token=…&level=…&charging=…` on this
/// port (an automation on the phone sends it as the level changes). Its token is kept in `phone-token.txt`.
pub const PHONE_PORT: u16 = 47800;
/// A phone not heard from this long is no longer shown.
const PHONE_STALE: Duration = Duration::from_secs(3 * 60 * 60);
/// It speaks as its level changes, which can take a while: its level is the one now for this long.
const PHONE_FRESH_SECS: u64 = 30 * 60;

/// Another computer (the laptop) not heard from this long is no longer shown: asleep, off or away.
const REMOTE_STALE: Duration = Duration::from_secs(10 * 60);

/// Another device's battery, as the hub told it.
#[derive(Clone, PartialEq)]
pub struct Remote {
    pub id: String,
    pub name: String,
    pub phone: bool,
    pub level: u8,
    pub charging: bool,
    /// When it was last known to be so (epoch ms).
    pub heard: i64,
    /// Whether the device is on the hub's line now: it tells each change then, so its level is the one now. None from
    /// the first version's hub, which does not say.
    pub online: Option<bool>,
}

impl Remote {
    /// It as the Devices page shows it at `now`, its level with its age once the device is gone from the line; none
    /// once that is too long ago.
    fn device(&self, now: i64) -> Option<Device> {
        let elapsed = Duration::from_millis((now - self.heard).max(0) as u64);
        let kept = if self.phone {
            PHONE_STALE
        } else {
            REMOTE_STALE
        };
        let age = match self.online {
            Some(true) => None,
            _ if elapsed >= kept => return None,
            None => None,
            Some(false) => age(elapsed.as_secs(), FRESH_SECS)?,
        };
        Some(Device {
            id: format!("hub-{}", self.id),
            name: self.name.clone(),
            icon: device_icon(if self.phone { "phone" } else { "computer" }),
            battery: Some(self.level),
            age,
            charging: self.charging && age.is_none(),
            via: Via::Network,
            ..Default::default()
        })
    }
}

/// Other devices' batteries, as the hub told them.
static REMOTES: Mutex<Vec<Remote>> = Mutex::new(Vec::new());

/// The hub's protocol 2 line is up (sync.rs): the phone's notes, calls and batteries come by it, and the first
/// version's line (`hub.txt`, `/events`) is left alone, so nothing shows twice.
static PROTOCOL_2: AtomicBool = AtomicBool::new(false);

/// Where what the hub tells over protocol 2 goes: the phone's battery, whether it is shown, and the window's call.
type Feed = (
    Arc<Mutex<Option<Phone>>>,
    Arc<AtomicBool>,
    Arc<dyn Fn() + Send + Sync>,
);
static FEED: std::sync::OnceLock<Feed> = std::sync::OnceLock::new();

/// The protocol 2 line came up or went down.
pub fn set_protocol_2(up: bool) {
    PROTOCOL_2.store(up, Ordering::Relaxed);
    if !up {
        // Nothing more is heard of them: from now on their levels grow old.
        remotes(|remotes| {
            for remote in remotes.iter_mut().filter(|r| r.online == Some(true)) {
                (remote.online, remote.heard) = (Some(false), now_ms());
            }
        });
    }
}

/// `change` made to the batteries the hub told of; the Devices page told if it changed them.
fn remotes(change: impl FnOnce(&mut Vec<Remote>)) {
    let changed = REMOTES.lock().is_ok_and(|mut remotes| {
        let before = remotes.clone();
        change(&mut remotes);
        *remotes != before
    });
    if changed
        && let Some((_, on, tell)) = FEED.get()
        && on.load(Ordering::Relaxed)
    {
        tell();
    }
}

/// `remote` in its place among `all`.
fn put(all: &mut Vec<Remote>, remote: Remote) {
    match all.iter_mut().find(|r| r.id == remote.id) {
        Some(known) => *known = remote,
        None => all.push(remote),
    }
}

/// What the hub says of a device's battery now.
pub fn hub_told(remote: Remote) {
    remotes(|all| put(all, remote));
}

/// Only the devices `here` names are still the hub's: the others' batteries are let go.
pub fn hub_keeps(here: impl Fn(&str) -> bool) {
    remotes(|all| all.retain(|remote| here(&remote.id)));
}

pub fn protocol_2() -> bool {
    PROTOCOL_2.load(Ordering::Relaxed)
}

/// What the hub told over protocol 2 (a note, a call, a battery), where the first version's line would put it.
pub fn told(pushed: super::phonecall::Pushed) {
    if let Some((phone, on, tell)) = FEED.get() {
        deliver(pushed, phone, on, &**tell);
    }
}

#[derive(Clone, Copy)]
struct Phone {
    level: u8,
    heard: Instant,
}

impl Phone {
    /// How old its level is, in minutes, once it is not the one now.
    fn age(&self) -> Option<u32> {
        age(self.heard.elapsed().as_secs(), PHONE_FRESH_SECS).flatten()
    }
}

/// What a device said of its battery.
#[derive(Clone, Copy)]
struct Level {
    percent: u8,
    charging: bool,
}

/// What a receiver answered: whether its device is there, and its battery if it said.
struct Answer {
    link: Link,
    level: Option<Level>,
}

const SILENT: Answer = Answer {
    link: Link::Receiver,
    level: None,
};

/// The receiver is here and could not be opened.
const CLOSED: Answer = Answer {
    link: Link::Closed,
    level: None,
};

/// Wi-Fi's and Bluetooth's state (none: this PC has no such radio).
pub type Radios = [Option<bool>; 2];

pub struct Dongles {
    on: Arc<AtomicBool>,
    devices: Arc<Mutex<Vec<Device>>>,
    phone: Arc<Mutex<Option<Phone>>>,
    radios: Arc<Mutex<Radios>>,
    /// What is here has been looked at once since it is polled.
    looked: Arc<AtomicBool>,
    /// The thread that looks, asleep while nobody does.
    poller: Option<thread::Thread>,
    tell: Arc<dyn Fn() + Send + Sync>,
    /// The hub's addresses (`hub.txt`) and Isle's token: what asks the phone to decline a call.
    hub_file: PathBuf,
    token: String,
}

impl Dongles {
    /// Starts its thread; `tell` is called (from it) whenever what it shows changed.
    pub fn start(dir: &Path, tell: impl Fn() + Send + Sync + 'static) -> Self {
        let tell = Arc::new(tell);
        let on = Arc::new(AtomicBool::new(false));
        let devices = Arc::new(Mutex::new(Vec::new()));
        let phone: Arc<Mutex<Option<Phone>>> = Arc::new(Mutex::new(None));
        let radios: Arc<Mutex<Radios>> = Arc::default();
        let looked: Arc<AtomicBool> = Arc::default();
        let thread_looked = looked.clone();
        let (thread_on, thread_devices, thread_radios, poll_tell) =
            (on.clone(), devices.clone(), radios.clone(), tell.clone());
        let thread_phone = phone.clone();
        let poller = thread::Builder::new()
            .name("isle-dongles".into())
            .spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                poll(
                    &thread_on,
                    &thread_devices,
                    &thread_radios,
                    &thread_phone,
                    &thread_looked,
                    &*poll_tell,
                )
            })
            .ok()
            .map(|thread| thread.thread().clone());
        let token = phone_token(dir);
        let own_token = token.clone();
        let (listen_phone, listen_on, listen_tell, listen_token) =
            (phone.clone(), on.clone(), tell.clone(), token.clone());
        let _ = thread::Builder::new()
            .name("isle-phone".into())
            .spawn(move || {
                let Ok(listener) = TcpListener::bind(("0.0.0.0", PHONE_PORT)) else {
                    return;
                };
                for stream in listener.incoming().flatten() {
                    if let Some(pushed) = phone_request(stream, &listen_token) {
                        deliver(pushed, &listen_phone, &listen_on, &*listen_tell);
                    }
                }
            });
        // The hub (an Isle hub on the home server, `hub.txt`): the phone tells it, it tells every Isle.
        let (hub_file, hub_phone, hub_on, hub_tell) =
            (dir.join("hub.txt"), phone.clone(), on.clone(), tell.clone());
        let _ = thread::Builder::new()
            .name("isle-hub".into())
            .spawn(move || {
                listen_to_hub(&hub_file, &token, &hub_phone, &hub_on, &*hub_tell);
            });
        let tell: Arc<dyn Fn() + Send + Sync> = tell;
        let _ = FEED.set((phone.clone(), on.clone(), tell.clone()));
        Self {
            on,
            devices,
            phone,
            radios,
            looked,
            poller,
            tell,
            hub_file: dir.join("hub.txt"),
            token: own_token,
        }
    }

    /// Asks the hub to have the phone decline the call ringing (`/reject`), off the window's thread. Once the phone
    /// has, the hub tells every Isle the call ended; until then its alert stays.
    pub fn reject_call(&self) {
        if protocol_2() {
            super::sync::send(
                &serde_json::json!({"t": "command", "to": "phones", "name": "reject"}),
            );
            return;
        }
        let (file, token) = (self.hub_file.clone(), self.token.clone());
        let _ = thread::Builder::new()
            .name("isle-reject".into())
            .spawn(move || {
                for address in hub_addresses(&file) {
                    if hub_ask(&address, &format!("/reject?token={token}")) {
                        return;
                    }
                }
            });
    }

    /// Wi-Fi's and Bluetooth's state, as last read.
    pub fn radios(&self) -> Radios {
        self.radios.lock().map(|r| *r).unwrap_or_default()
    }

    pub fn looked(&self) -> bool {
        self.looked.load(Ordering::Relaxed)
    }

    /// Turns `which` the other way, off the island's thread; the page is told once it is read again.
    pub fn toggle(&self, which: Radio) {
        let index = radio_index(which);
        let Some(now) = self.radios()[index] else {
            return;
        };
        let (radios, tell) = (self.radios.clone(), self.tell.clone());
        let _ = thread::Builder::new()
            .name("isle-radio".into())
            .spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                let _ = switches::radio(which, !now);
                if let Ok(mut radios) = radios.lock() {
                    *radios = read_radios();
                }
                tell();
            });
    }

    /// Polled only while `on`; off, it shows nothing.
    pub fn set_on(&self, on: bool) {
        let was = self.on.swap(on, Ordering::Relaxed);
        if on
            && !was
            && let Some(poller) = &self.poller
        {
            poller.unpark();
        }
        // Other computers the hub told of before anyone looked: shown now.
        if on && !was && REMOTES.lock().is_ok_and(|remotes| !remotes.is_empty()) {
            (self.tell)();
        }
        if !on && let Ok(mut devices) = self.devices.lock() {
            devices.clear();
        }
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    /// The receivers' devices now.
    pub fn devices(&self) -> Vec<Device> {
        let mut devices = self.devices.lock().map(|d| d.clone()).unwrap_or_default();
        devices.extend(told_devices(&self.phone));
        devices
    }
}

/// The devices that tell of themselves over the network, as they are shown now.
fn told_devices(phone: &Mutex<Option<Phone>>) -> Vec<Device> {
    let remotes = REMOTES.lock().map(|r| r.clone()).unwrap_or_default();
    let phone = phone.lock().ok().and_then(|phone| *phone);
    told_shown(&remotes, phone, now_ms())
}

fn told_shown(remotes: &[Remote], phone: Option<Phone>, now: i64) -> Vec<Device> {
    let mut devices: Vec<Device> = remotes.iter().filter_map(|r| r.device(now)).collect();
    // A phone the hub tells of is known by its name: the same one telling this computer itself is not shown twice.
    if let Some(phone) = phone
        && phone.heard.elapsed() < PHONE_STALE
        && !remotes.iter().any(|r| r.phone && r.device(now).is_some())
    {
        devices.insert(
            0,
            Device {
                id: "phone-network".into(),
                name: "Phone".into(),
                icon: device_icon("phone"),
                battery: Some(phone.level),
                age: phone.age(),
                via: Via::Network,
                ..Default::default()
            },
        );
    }
    devices
}

fn radio_index(which: Radio) -> usize {
    match which {
        Radio::WiFi => 0,
        Radio::Bluetooth => 1,
    }
}

fn read_radios() -> Radios {
    let mut radios = [None, None];
    for (kind, _, on) in switches::radios() {
        let index = if kind == RadioKind::WiFi {
            0
        } else if kind == RadioKind::Bluetooth {
            1
        } else {
            continue;
        };
        radios[index] = Some(radios[index].unwrap_or(false) || on);
    }
    radios
}

fn poll(
    on: &AtomicBool,
    shown: &Mutex<Vec<Device>>,
    radios: &Mutex<Radios>,
    phone: &Mutex<Option<Phone>>,
    looked: &AtomicBool,
    tell: &dyn Fn(),
) {
    let mut api: Option<HidApi> = None;
    let mut last: HashMap<String, (Level, Instant)> = HashMap::new();
    let mut told = Vec::new();
    let mut named = Named::new();
    let mut listed: Option<Vec<u16>> = None;
    loop {
        // Nobody looks: no work at all, until set_on() says so.
        if !on.load(Ordering::Relaxed) {
            thread::park();
            continue;
        }
        let started = Instant::now();
        {
            // To list them hidapi opens every keyboard, mouse and headset here: only when one came or went, and only
            // for a receiver it can ask.
            let here = hid_list();
            if here.as_deref().is_some_and(|list| !has_receiver(list)) {
                api = None;
                last.clear();
            } else if let Some(api) = api.as_mut() {
                if here.is_none() || here != listed {
                    listed = api.refresh_devices().ok().and(here);
                }
            } else {
                api = HidApi::new().ok();
                listed = here;
            }
            let mut now = Vec::new();
            if let Some(api) = api.as_ref() {
                let mut here = Vec::new();
                for receiver in &RECEIVERS {
                    for (instance, answer) in read(api, receiver) {
                        let id = format!(
                            "dongle-{:04x}-{:04x}-{instance}",
                            receiver.vendor, receiver.product
                        );
                        if let Some(level) = answer.level {
                            last.insert(id.clone(), (level, Instant::now()));
                        }
                        let known = last.get(&id).and_then(|(level, at)| {
                            age(at.elapsed().as_secs(), FRESH_SECS).map(|age| (*level, age))
                        });
                        here.push(id.clone());
                        now.push(Device {
                            id,
                            name: receiver.name.to_owned(),
                            icon: device_icon(receiver.kind),
                            battery: known.map(|(level, _)| level.percent),
                            age: known.and_then(|(_, age)| age),
                            charging: known
                                .is_some_and(|(level, age)| level.charging && age.is_none()),
                            link: answer.link,
                            via: Via::Receiver,
                        });
                    }
                }
                // Unplugged: plugged in again, it starts afresh.
                last.retain(|id, _| here.contains(id));
            }
            if let Some(server) = Server::here() {
                now.extend(phones(server, &mut named));
            }
            if let Some(phone) = phone_link()
                && !now.iter().any(|d| d.id.starts_with("adb-"))
            {
                now.push(phone);
            }
            let read = read_radios();
            let radios_changed = radios.lock().is_ok_and(|mut radios| {
                *radios != read && {
                    *radios = read;
                    true
                }
            });
            // Their levels grow old with nobody telling of it.
            let telling = told_devices(phone);
            let told_changed = telling != told;
            told = telling;
            let changed = radios_changed
                | told_changed
                | !looked.swap(true, Ordering::Relaxed)
                | shown.lock().is_ok_and(|mut shown| {
                    on.load(Ordering::Relaxed) && *shown != now && {
                        *shown = now;
                        true
                    }
                });
            if changed {
                tell();
            }
        }
        // Turned on again meanwhile, it looks at once.
        thread::park_timeout(
            POLL.saturating_sub(started.elapsed())
                .max(Duration::from_secs(1)),
        );
    }
}

/// The HID devices here, by their paths, as Windows lists them: none of them is opened. None when it cannot say.
fn hid_list() -> Option<Vec<u16>> {
    const HID: GUID = GUID::from_u128(0x4d1e55b2_f16f_11cf_88cb_001111000030);
    let mut length = 0;
    let size = unsafe {
        CM_Get_Device_Interface_List_SizeW(
            &mut length,
            &HID,
            PCWSTR::null(),
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if size != CR_SUCCESS {
        return None;
    }
    let mut list = vec![0u16; length as usize];
    // One that comes between the two makes the list too long for it: None, and looked at anew.
    let read = unsafe {
        CM_Get_Device_Interface_ListW(
            &HID,
            PCWSTR::null(),
            &mut list,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    (read == CR_SUCCESS).then_some(list)
}

/// Whether a receiver that can be asked is in `list`.
fn has_receiver(list: &[u16]) -> bool {
    let list = String::from_utf16_lossy(list).to_lowercase();
    RECEIVERS.iter().any(|receiver| {
        list.contains(&format!(
            "vid_{:04x}&pid_{:04x}",
            receiver.vendor, receiver.product
        ))
    })
}

/// What each receiver of this model plugged in answers, with what tells it from the others.
fn read(api: &HidApi, receiver: &Receiver) -> Vec<(String, Answer)> {
    let mut answers: Vec<(String, Answer)> = Vec::new();
    for info in api.device_list().filter(|info| {
        info.vendor_id() == receiver.vendor
            && info.product_id() == receiver.product
            && match receiver.protocol {
                Protocol::Hator => info.usage_page() == 0xff02,
                Protocol::Ajazz => info.interface_number() == 3,
            }
    }) {
        let instance = receiver_instance(&info.path().to_string_lossy());
        // Its first part that fits is the one asked.
        if answers.iter().any(|(known, _)| *known == instance) {
            continue;
        }
        let answer = match (info.open_device(api), receiver.protocol) {
            (Ok(device), Protocol::Hator) => hator(&device),
            (Ok(device), Protocol::Ajazz) => ajazz(&device),
            (Err(_), _) => CLOSED,
        };
        answers.push((instance, answer));
    }
    answers
}

/// Report 8, 16 bytes: the command first, the last byte 85 less the sum of the others, less the report's id.
/// 3: whether the mouse is connected (answer[5] 1); 4: its battery (answer[5] %, [6] charging, [7..8] mV).
fn hator(device: &HidDevice) -> Answer {
    const REPORT: u8 = 8;
    let ask = |command: u8| -> Option<[u8; 16]> {
        let mut packet = [0u8; 17];
        packet[0] = REPORT;
        packet[1] = command;
        let sum = packet[1..16]
            .iter()
            .fold(0u8, |sum, b| sum.wrapping_add(*b));
        packet[16] = 85u8.wrapping_sub(sum).wrapping_sub(REPORT);
        device.write(&packet).ok()?;
        answer(device, |r| {
            r.len() >= 17 && r[0] == REPORT && r[1] == command
        })
        .map(|r| {
            let mut out = [0u8; 16];
            out.copy_from_slice(&r[1..17]);
            out
        })
    };
    if ask(3).is_none_or(|online| online[5] != 1) {
        return SILENT;
    }
    Answer {
        link: Link::Connected,
        level: ask(4).filter(|r| r[5] <= 100).map(|r| Level {
            percent: r[5],
            charging: r[6] == 1,
        }),
    }
}

/// Report 0, 32 bytes, the last the sum of the others. 20 01: the keyboard's battery (answer[3] %, 0xff none).
fn ajazz(device: &HidDevice) -> Answer {
    let mut packet = [0u8; 33];
    packet[1] = 0x20;
    packet[2] = 0x01;
    packet[32] = packet[1..32]
        .iter()
        .fold(0u8, |sum, b| sum.wrapping_add(*b));
    let level = device
        .write(&packet)
        .ok()
        .and_then(|_| answer(device, |r| r.len() >= 4 && r[0] == 0x20 && r[1] == 0x01))
        .map(|r| r[3])
        .filter(|level| *level <= 100);
    // The receiver answers for a keyboard that is off as well: only a level says it is there.
    match level {
        Some(percent) => Answer {
            link: Link::Connected,
            level: Some(Level {
                percent,
                charging: false,
            }),
        },
        None => SILENT,
    }
}

fn answer(device: &HidDevice, matches: impl Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
    let until = Instant::now() + ANSWER;
    let mut buffer = [0u8; 65];
    while Instant::now() < until {
        let read = device.read_timeout(&mut buffer, 50).ok()?;
        if read > 0 && matches(&buffer[..read]) {
            return Some(buffer[..read].to_vec());
        }
    }
    None
}

/// The phone's secret, made once and kept beside Settings.
fn phone_token(dir: &Path) -> String {
    let path = dir.join("phone-token.txt");
    if let Ok(token) = std::fs::read_to_string(&path) {
        let token = token.trim().to_owned();
        if token.len() >= 16 {
            return token;
        }
    }
    let part = || {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u128(Instant::now().elapsed().as_nanos() ^ u128::from(std::process::id()));
        hasher.finish()
    };
    let token = format!("{:016x}{:016x}", part(), part());
    let _ = std::fs::write(&path, &token);
    token
}

/// `%D0%90+b` read as "А b": a query's value as the phone sent it.
fn decoded(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'+' => out.push(b' '),
            b'%' if at + 2 < bytes.len() => {
                match std::str::from_utf8(&bytes[at + 1..at + 3])
                    .ok()
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                {
                    Some(byte) => {
                        out.push(byte);
                        at += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            byte => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// One request from the phone with the right token: its battery, a notification or a call.
fn phone_request(mut stream: TcpStream, token: &str) -> Option<super::phonecall::Pushed> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let mut buffer = [0u8; 4096];
    let mut read = 0;
    let answer = |stream: &mut TcpStream, status: &str| {
        let _ = stream.write_all(
            format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        );
    };
    let target = loop {
        let n = stream.read(&mut buffer[read..]).ok()?;
        if n == 0 {
            return None;
        }
        read += n;
        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut request = httparse::Request::new(&mut headers);
        match request.parse(&buffer[..read]) {
            Ok(httparse::Status::Complete(_)) => break request.path?.to_owned(),
            Ok(httparse::Status::Partial) if read < buffer.len() => continue,
            _ => {
                answer(&mut stream, "400 Bad Request");
                return None;
            }
        }
    };
    match pushed_of(&target, Some(token)) {
        Ok(pushed) => {
            answer(&mut stream, "204 No Content");
            Some(pushed)
        }
        Err(status) => {
            answer(&mut stream, status);
            None
        }
    }
}

/// What a request from the phone (`/note?…`, `/call?…`, `/battery?…`) tells; with `token`, only when it carries
/// it (the hub's lines come without). Else the status to answer.
fn pushed_of(target: &str, token: Option<&str>) -> Result<super::phonecall::Pushed, &'static str> {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let value = |key: &str| {
        query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| decoded(v))
    };
    let right = token.is_none_or(|token| {
        let given = value("token").unwrap_or_default();
        given.len() == token.len()
            && bool::from(subtle::ConstantTimeEq::ct_eq(
                given.as_bytes(),
                token.as_bytes(),
            ))
    });
    if !right || !["/battery", "/note", "/call", "/device"].contains(&path) {
        return Err("403 Forbidden");
    }
    // MacroDroid's magic text left as it was where it has no value ("[notification]"): nothing.
    let text = |key: &str| {
        value(key)
            .map(|v| v.trim().to_owned())
            .filter(|v| {
                !(v.starts_with('[') && v.ends_with(']'))
                    && !(v.starts_with('{') && v.ends_with('}'))
                    && v != "null"
            })
            .unwrap_or_default()
    };
    if path == "/note" {
        return Ok(super::phonecall::Pushed::Note {
            app: text("app"),
            title: text("title"),
            text: text("text"),
            key: text("key"),
            reply: text("reply") == "1",
        });
    }
    if path == "/device" {
        let id = text("id");
        let level = value("level")
            .and_then(|v| v.trim().parse::<u8>().ok())
            .filter(|l| *l <= 100);
        return match level {
            Some(level) if !id.is_empty() => Ok(super::phonecall::Pushed::Device {
                name: Some(text("name"))
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| id.clone()),
                id,
                level,
                charging: matches!(text("charging").as_str(), "1" | "true" | "yes"),
            }),
            _ => Err("400 Bad Request"),
        };
    }
    if path == "/call" {
        return Ok(super::phonecall::Pushed::Call {
            state: text("state"),
            app: text("app"),
            name: text("name"),
            number: text("number"),
        });
    }
    value("level")
        .and_then(|v| v.trim().trim_end_matches('%').parse::<u8>().ok())
        .filter(|level| *level <= 100)
        .map(super::phonecall::Pushed::Battery)
        .ok_or("400 Bad Request")
}

/// What the phone told, where it goes: its battery to the Devices page, the rest to the island.
fn deliver(
    pushed: super::phonecall::Pushed,
    phone: &Mutex<Option<Phone>>,
    on: &AtomicBool,
    tell: &(dyn Fn() + Send + Sync),
) {
    if let super::phonecall::Pushed::Device {
        id,
        name,
        level,
        charging,
    } = pushed
    {
        hub_told(Remote {
            id,
            name,
            phone: false,
            level,
            charging,
            heard: now_ms(),
            online: None,
        });
        return;
    }
    let super::phonecall::Pushed::Battery(level) = pushed else {
        super::phonecall::push(pushed);
        return;
    };
    let changed = phone.lock().is_ok_and(|mut phone| {
        let was = phone.map(|p| p.level);
        *phone = Some(Phone {
            level,
            heard: Instant::now(),
        });
        was != Some(level)
    });
    if changed && on.load(Ordering::Relaxed) {
        tell();
    }
}

/// The hubs' addresses in `file` ("http://192.168.1.20:47800" or "host:port", a line each, `#` for notes), tried
/// in turn; none while the file is missing.
fn hub_addresses(file: &Path) -> Vec<String> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let line = line.trim_start_matches("http://").trim_end_matches('/');
            line.split('/').next().unwrap_or(line).to_owned()
        })
        .collect()
}

/// Listens to the hub for as long as Isle runs: one open request (`/events`), a line for each thing the phone told;
/// another address, or the same again in a moment, when the line drops.
fn listen_to_hub(
    file: &Path,
    token: &str,
    phone: &Mutex<Option<Phone>>,
    on: &AtomicBool,
    tell: &(dyn Fn() + Send + Sync),
) {
    let client: String = std::env::var("COMPUTERNAME")
        .unwrap_or_else(|_| "isle".into())
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(30)
        .collect();
    loop {
        if protocol_2() {
            thread::sleep(Duration::from_secs(10));
            continue;
        }
        let addresses = hub_addresses(file);
        if addresses.is_empty() {
            thread::sleep(Duration::from_secs(30));
            continue;
        }
        for address in &addresses {
            let _ = hub_session(address, token, &client, phone, on, tell);
        }
        thread::sleep(Duration::from_secs(5));
    }
}

/// One request to the hub at `address`; whether it answered 2xx.
fn hub_ask(address: &str, target: &str) -> bool {
    use std::net::ToSocketAddrs;
    let Some(at) = address
        .to_socket_addrs()
        .ok()
        .and_then(|mut all| all.next())
    else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&at, Duration::from_secs(3)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let request = format!("GET {target} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut status = [0u8; 12];
    stream.read_exact(&mut status).is_ok() && status.starts_with(b"HTTP/1.1 2")
}

/// One stay on the hub at `address`, until its line drops.
fn hub_session(
    address: &str,
    token: &str,
    client: &str,
    phone: &Mutex<Option<Phone>>,
    on: &AtomicBool,
    tell: &(dyn Fn() + Send + Sync),
) -> Option<()> {
    use std::io::BufRead;
    use std::net::ToSocketAddrs;
    let at = address.to_socket_addrs().ok()?.next()?;
    let mut stream = TcpStream::connect_timeout(&at, Duration::from_secs(3)).ok()?;
    // The hub says something every 25 s: a minute's silence is a line gone.
    stream
        .set_read_timeout(Some(Duration::from_secs(70)))
        .ok()?;
    stream
        .write_all(
            format!(
                "GET /events?token={token}&client={client} HTTP/1.1\r\nHost: {address}\r\nConnection: keep-alive\r\n\r\n"
            )
            .as_bytes(),
        )
        .ok()?;
    let mut lines = std::io::BufReader::new(stream).lines();
    let status = lines.next()?.ok()?;
    if !status.contains(" 200 ") {
        return None;
    }
    // Its headers, up to the empty line.
    for line in lines.by_ref() {
        if line.ok()?.trim().is_empty() {
            break;
        }
    }
    for line in lines {
        let line = line.ok()?;
        // Protocol 2 came up meanwhile: this line is let go.
        if protocol_2() {
            return Some(());
        }
        if line.starts_with('/')
            && let Ok(pushed) = pushed_of(line.trim(), None)
        {
            deliver(pushed, phone, on, tell);
        }
    }
    Some(())
}

/// A console program's window kept hidden.
/// What a phone says of itself that does not change while it is connected: its own name, and its own serial number.
type Named = HashMap<String, (String, String)>;

/// The phones adb sees, each with its battery. `named` keeps what was asked of each once.
fn phones(server: Server, named: &mut Named) -> Vec<Device> {
    let Some(list) = server.phones() else {
        return Vec::new();
    };
    named.retain(|serial, _| list.iter().any(|phone| phone.serial == *serial));
    let mut found: Vec<Device> = Vec::new();
    for AdbPhone { serial, model } in list {
        let Some(battery) = server.run(&serial, "dumpsys battery") else {
            continue;
        };
        if !named.contains_key(&serial)
            // The phone's own name ("S23 Ultra пользователя IVAN"), its owner left out.
            && let Some(name) = server.run(&serial, "settings get global device_name")
            // Two phones of one name are two; one seen both by cable and by Wi-Fi is one.
            && let Some(own) = server.run(&serial, "getprop ro.serialno")
        {
            let name = short_name(name.trim());
            let name = if name.is_empty() || name == "null" {
                model.clone()
            } else {
                name
            };
            named.insert(serial.clone(), (name, own.trim().to_owned()));
        }
        // Not said yet: told of once it is, not under another name first.
        let Some((name, own)) = named.get(&serial) else {
            continue;
        };
        let phone = adb_phone(name, own, &battery);
        // Wireless debugging shows a phone twice (by address and by its mDNS name): once is enough.
        if found.iter().any(|device| device.id == phone.id) {
            continue;
        }
        found.push(phone);
    }
    found
}

/// The phone named `model`, with what `dumpsys battery` says. Its id is the same on the charger and off it: another
/// id would be another device, told of as one gone and one come.
fn adb_phone(model: &str, serial: &str, battery: &str) -> Device {
    let value = |key: &str| {
        battery
            .lines()
            .find_map(|l| l.trim().strip_prefix(key).map(|v| v.trim().to_owned()))
    };
    let level = value("level:")
        .and_then(|v| v.parse::<u8>().ok())
        .filter(|l| *l <= 100);
    let charging = value("status:").is_some_and(|s| s == "2");
    Device {
        id: format!(
            "adb-{}",
            if serial.is_empty() { model } else { serial }
                .to_lowercase()
                .replace(' ', "-")
        ),
        name: model.to_owned(),
        charging,
        icon: device_icon("phone"),
        battery: level,
        ..Default::default()
    }
}

/// How old Phone Link's card may be and still count: it is written again as the phone's state changes.
const PHONE_LINK_STALE: Duration = Duration::from_secs(6 * 60 * 60);

/// The phone Phone Link (Связь с телефоном) is connected to, with its battery, as Phone Link's Start menu card
/// says ("Battery 59% remaining").
fn phone_link() -> Option<Device> {
    let path = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(
        r"Packages\Microsoft.YourPhone_8wekyb3d8bbwe\LocalState\StartMenu\StartMenuCompanion.json",
    );
    let age = std::fs::metadata(&path)
        .ok()?
        .modified()
        .ok()?
        .elapsed()
        .unwrap_or_default();
    if age > PHONE_LINK_STALE {
        return None;
    }
    let card: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
    let speak = card.get("speak")?.as_str()?;
    let (name, state) = speak.rsplit_once(" - ")?;
    if !state.contains("Connected") {
        return None;
    }
    let text = card.to_string();
    let at = text.find("Battery ")? + "Battery ".len();
    let level = text[at..]
        .split('%')
        .next()?
        .parse::<u8>()
        .ok()
        .filter(|l| *l <= 100)?;
    let charging = text.contains("harging")
        && !["ischarging", "ot charging", "ot Charging"]
            .iter()
            .any(|not| text.contains(not));
    let model = short_name(name);
    // The card is as old as its file: what it says is the level of then.
    let age = crate::devices::age(age.as_secs(), PHONE_FRESH_SECS)?;
    Some(Device {
        id: "phone-link".into(),
        name: model,
        charging: charging && age.is_none(),
        age,
        icon: device_icon("phone"),
        battery: Some(level),
        ..Default::default()
    })
}

/// "S23 Ultra пользователя IVAN": the phone's own part.
fn short_name(name: &str) -> String {
    let model = name
        .split(' ')
        .take_while(|word| !matches!(*word, "пользователя" | "користувача"))
        .collect::<Vec<_>>()
        .join(" ");
    if model.is_empty() {
        name.to_owned()
    } else {
        model
    }
}

#[cfg(test)]
mod hub_tests {
    use super::super::phonecall::Pushed;
    use super::pushed_of;

    #[test]
    fn reads_another_computers_battery() {
        let Ok(Pushed::Device {
            id,
            name,
            level,
            charging,
        }) = pushed_of(
            "/device?id=fedora&name=%D0%9D%D0%BE%D1%83%D1%82%D0%B1%D1%83%D0%BA&level=81&charging=1",
            None,
        )
        else {
            panic!("not a device");
        };
        assert_eq!(
            (id.as_str(), name.as_str(), level, charging),
            ("fedora", "Ноутбук", 81, true)
        );
        assert!(pushed_of("/device?id=fedora&level=101", None).is_err());
        assert!(pushed_of("/device?level=50", None).is_err());
        assert!(pushed_of("/device?id=x&level=5", Some("secret")).is_err());
    }

    #[test]
    fn a_level_is_the_one_now_only_while_its_device_is_on_the_line() {
        use super::{Phone, Remote, put, told_shown};
        const MINUTE: i64 = 60_000;
        let now = 1_000 * MINUTE;
        let remote = |id: &str, phone, minutes: i64, online| Remote {
            id: id.into(),
            name: id.into(),
            phone,
            level: 42,
            charging: true,
            heard: now - minutes * MINUTE,
            online,
        };
        let shown = |remote: Remote| {
            told_shown(&[remote], None, now)
                .pop()
                .map(|device| (device.battery, device.age, device.charging))
        };
        // On the line it tells each change: an hour without one is an hour at that level.
        assert_eq!(
            shown(remote("pc", false, 60, Some(true))),
            Some((Some(42), None, true))
        );
        // Gone: its level is of then, whether it charges is not known, and after a while it is not here at all.
        assert_eq!(
            shown(remote("pc", false, 7, Some(false))),
            Some((Some(42), Some(5), false))
        );
        assert_eq!(shown(remote("pc", false, 10, Some(false))), None);
        assert_eq!(
            shown(remote("phone", true, 125, Some(false))),
            Some((Some(42), Some(120), false))
        );
        assert_eq!(shown(remote("phone", true, 180, Some(false))), None);

        // Two phones are two, each with its own level; a new reading takes the old one's place.
        let mut all = vec![remote("one", true, 7, Some(false))];
        put(&mut all, remote("two", true, 0, Some(true)));
        put(
            &mut all,
            Remote {
                level: 80,
                ..remote("one", true, 0, Some(true))
            },
        );
        let own = Some(Phone {
            level: 3,
            heard: std::time::Instant::now(),
        });
        let devices = told_shown(&all, own, now);
        let said: Vec<_> = devices
            .iter()
            .map(|d| (d.name.as_str(), d.battery, d.age))
            .collect();
        assert_eq!(said, [("one", Some(80), None), ("two", Some(42), None)]);
        // The phone that tells this computer itself shows where the hub knows of none.
        assert_eq!(told_shown(&[], own, now)[0].battery, Some(3));
    }

    #[test]
    fn two_phones_of_one_name_are_two() {
        use super::adb_phone;
        let of = |serial| adb_phone("S23 Ultra", serial, "  level: 41\n");
        assert_ne!(of("R5").id, of("R6").id);
        assert_eq!(of("R5").id, of("r5").id);
        // None told: its name has to do. A level it did not say is none.
        assert_eq!(of("").id, "adb-s23-ultra");
        assert_eq!(adb_phone("A", "", "  level: -1\n").battery, None);
        assert_eq!(adb_phone("A", "", "  level: 0\n").battery, Some(0));
    }

    #[test]
    fn a_phone_put_on_the_charger_is_the_same_phone() {
        use super::adb_phone;
        let off = adb_phone("S23 Ultra", "R5", "  status: 3\n  level: 41\n");
        let on = adb_phone("S23 Ultra", "R5", "  status: 2\n  level: 42\n");
        assert_eq!((off.name.as_str(), off.battery), ("S23 Ultra", Some(41)));
        assert_eq!((on.name.as_str(), on.battery), ("S23 Ultra", Some(42)));
        assert!(on.charging);
        // Nothing gone, nothing come.
        let mut seen = crate::devices::Bluetooth::default();
        seen.update(0, &[off], true);
        assert!(seen.update(1, std::slice::from_ref(&on), true).is_empty());
        assert!(seen.update(10_000, &[on], true).is_empty());
    }
}

#[cfg(test)]
mod cost_tests {
    use super::*;
    use crate::win::adb::tests::told;

    fn phone_server() -> (Server, Arc<Mutex<Vec<String>>>) {
        told(|question| {
            Some(
                match question {
                    "host:devices-l" => "R5CT device model:SM_S908B\n10.0.0.5:4000 device\n",
                    "shell:dumpsys battery" => "  status: 2\r\n  level: 64\r\n",
                    "shell:settings get global device_name" => "S23 Ultra пользователя X\r\n",
                    "shell:getprop ro.serialno" => "R5CT\r\n",
                    _ => "",
                }
                .to_owned(),
            )
        })
    }

    #[test]
    fn a_phone_is_asked_its_name_once_and_its_battery_each_time() {
        let (server, asked) = phone_server();
        let mut named = Named::new();
        for _ in 0..3 {
            let found = phones(server, &mut named);
            // By cable and by Wi-Fi: one phone.
            assert_eq!(found.len(), 1);
            assert_eq!(
                (found[0].name.as_str(), found[0].battery, found[0].charging),
                ("S23 Ultra", Some(64), true)
            );
            assert_eq!(found[0].id, "adb-r5ct");
        }
        let count = |what: &str| {
            let asked = asked.lock().unwrap();
            asked.iter().filter(|q| q.contains(what)).count()
        };
        assert_eq!(count("device_name"), 2);
        assert_eq!(count("dumpsys battery"), 6);
    }

    #[test]
    fn only_a_receiver_known_here_has_the_devices_opened() {
        let list = |ids: &[&str]| -> Vec<u16> {
            ids.iter()
                .flat_map(|id| {
                    format!("\\\\?\\HID#{id}#8&1&0&0000#{{x}}\0")
                        .encode_utf16()
                        .collect::<Vec<_>>()
                })
                .chain([0])
                .collect()
        };
        assert!(!has_receiver(&list(&[])));
        assert!(!has_receiver(&list(&[
            "VID_046D&PID_C52B&MI_00",
            "VID_379A&PID_0001"
        ])));
        assert!(has_receiver(&list(&[
            "VID_046D&PID_C52B",
            "VID_379A&PID_3907&MI_01&Col05"
        ])));
        assert!(has_receiver(&list(&["vid_0c45&pid_fefe&mi_03"])));
    }

    /// The thread's own processor time, in microseconds.
    fn spent() -> u64 {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
        let mut times = [FILETIME::default(); 4];
        let [made, ended, kernel, user] = &mut times;
        unsafe { GetThreadTimes(GetCurrentThread(), made, ended, kernel, user) }.unwrap();
        let of =
            |t: &FILETIME| (u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)) / 10;
        of(&times[2]) + of(&times[3])
    }

    /// Handles and private bytes of the whole process.
    fn held() -> [u64; 2] {
        use windows::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
        let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
        let mut handles = 0;
        unsafe {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                std::ptr::from_mut(&mut memory).cast::<PROCESS_MEMORY_COUNTERS>(),
                size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            )
            .unwrap();
            GetProcessHandleCount(GetCurrentProcess(), &mut handles).unwrap();
        }
        [u64::from(handles), memory.PrivateUsage as u64]
    }

    /// Alone in its process. What one look costs by parts, and that looking again and again keeps nothing. No receiver
    /// is asked anything: its program in use would get no answer.
    #[test]
    #[ignore = "measures this computer"]
    fn looking_at_the_devices_costs_little_and_keeps_nothing() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let each = |what: &str, times: u32, work: &mut dyn FnMut()| {
            let (cpu, clock) = (spent(), Instant::now());
            (0..times).for_each(|_| work());
            let cpu = (spent() - cpu) / u64::from(times);
            println!(
                "{what}: {cpu} us of the processor, {} us in all",
                clock.elapsed().as_micros() / u128::from(times)
            );
            cpu
        };
        let mut api = HidApi::new().unwrap();
        each("every HID device opened (before)", 40, &mut || {
            let _ = api.refresh_devices();
        });
        drop(api);
        let list = each("the HID list read (now)", 400, &mut || {
            assert!(hid_list().is_some());
        });
        each("the radios", 40, &mut || {
            read_radios();
        });
        let (server, _) = phone_server();
        let mut named = Named::new();
        each("two phones asked", 100, &mut || {
            assert_eq!(phones(server, &mut named).len(), 1);
        });
        assert!(list < 2_000, "{list} us");

        let apart: [(&str, &dyn Fn()); 3] = [
            ("list", &|| {
                hid_list();
            }),
            ("radios", &|| {
                read_radios();
            }),
            // The phone away and back: asked anew.
            ("phones", &|| {
                phones(server, &mut Named::new());
            }),
        ];
        for (what, work) in apart {
            (0..200).for_each(|_| work());
            let held: Vec<_> = (0..3)
                .map(|_| {
                    (0..200).for_each(|_| work());
                    held()
                })
                .collect();
            println!("{what}, handles and bytes held: {held:?}");
            let (before, after) = (held[0], held[2]);
            assert!(after[0] <= before[0] + 8);
            assert!(after[1] <= before[1] + (1 << 19));
        }
    }

    /// Asks a receiver plugged in once, as the program does.
    #[test]
    #[ignore = "looks at this computer's own devices"]
    fn nothing_is_looked_at_until_wanted_and_then_at_once() {
        let on = Arc::new(AtomicBool::new(false));
        let (shown, looked) = (
            Arc::new(Mutex::new(Vec::new())),
            Arc::<AtomicBool>::default(),
        );
        let poller = {
            let (on, shown, looked) = (on.clone(), shown.clone(), looked.clone());
            thread::spawn(move || {
                let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                let (radios, phone) = (Mutex::default(), Mutex::new(None));
                poll(&on, &shown, &radios, &phone, &looked, &|| ());
            })
        };
        thread::sleep(Duration::from_millis(500));
        assert!(!looked.load(Ordering::Relaxed));
        let asked = Instant::now();
        on.store(true, Ordering::Relaxed);
        poller.thread().unpark();
        while !looked.load(Ordering::Relaxed) {
            assert!(asked.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(10));
        }
        on.store(false, Ordering::Relaxed);
        println!(
            "looked after {} ms; a receiver here: {}; devices: {:?}",
            asked.elapsed().as_millis(),
            hid_list().is_some_and(|list| has_receiver(&list)),
            shown
                .lock()
                .unwrap()
                .iter()
                .map(|d| (&d.name, d.battery, d.link))
                .collect::<Vec<_>>()
        );
    }
}
