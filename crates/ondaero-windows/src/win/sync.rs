// SPDX-License-Identifier: GPL-3.0-or-later

//! Ondaero Hub (docs/protocol.md in ondaero-hub) on Windows: one WebSocket over TLS to the hub this computer joined
//! (`hub.json`, its certificate pinned: src/line.rs), over which the timer and the to-do list are shared with the
//! other devices, the song playing here is told and theirs shown when nothing plays here, and the phone's remote is
//! obeyed (music, volume, lock). Moving from the first version, `hub.txt`'s hosts are reached over TLS and the
//! certificate the hub names on the first line this computer's own token opens is pinned from then on.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use super::App;
use super::secret;
use crate::line::{self, Hub, Line, Pin};
use crate::sync::{self as sums, Remote};

/// Something came from the server.
pub const MESSAGE: u32 = WM_APP + 81;

/// What came, waiting for the island; what goes, waiting for the line.
static INBOX: Mutex<Vec<Value>> = Mutex::new(Vec::new());
static OUTBOX: Mutex<Option<Sender<String>>> = Mutex::new(None);
/// Isle's folder and the island's window, for the threads that fetch a file and say when it is saved.
static DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
static WINDOW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Where this computer keeps what it knows of the hub, once the line started.
pub(super) fn dir() -> Option<std::path::PathBuf> {
    DIR.get().cloned()
}

/// What the island knows of the other devices.
#[derive(Default)]
pub struct Service {
    /// This computer's id at the server, once welcomed.
    pub me: String,
    pub names: BTreeMap<String, String>,
    /// What plays on each device, by its id.
    pub media: BTreeMap<String, Remote>,
    /// The timer as last told or heard.
    timer_key: String,
    /// It was changed here while the hub was out of reach.
    timer_waits: bool,
    /// The to-do list here is another person's and could not be put aside: nothing of it is told or taken.
    list_apart: bool,
    /// Changes of the to-do list sent and not answered.
    pub(super) sent_tasks: sums::SentTasks,
    /// The song last told, so it is told once.
    told_song: String,
    /// Taking the server's word (a timer or tasks): not to be told back.
    taking: bool,
    /// The device whose song the island shows, while it shows another's.
    pub shown: Option<String>,
    /// The shared settings turned quiet-while-focusing off (on unless they say so).
    loud_focus: bool,
    /// The devices a file can go to (the server's own, not the old hub's): name, kind, online, by id.
    pub peers: BTreeMap<String, (String, String, bool)>,
    /// Each device's role at the hub ("owner" or "member"), by id.
    pub roles: BTreeMap<String, String>,
    /// When the hub last heard from each (ms).
    pub seen: BTreeMap<String, i64>,
    /// Commands already run, by id, the newest last: one delivered twice runs once.
    done: std::collections::VecDeque<String>,
    /// Files sent and received, the last kept in transfers.json.
    pub transfers: crate::transfers::Transfers,
}

impl Service {
    pub fn start(hwnd: HWND, dir: &Path) -> Self {
        let (sender, receiver) = channel();
        if let Ok(mut outbox) = OUTBOX.lock() {
            *outbox = Some(sender);
        }
        let dir_for_transfers = dir;
        let (window, dir) = (hwnd.0 as usize, dir.to_path_buf());
        let _ = DIR.set(dir.clone());
        WINDOW.store(window, std::sync::atomic::Ordering::Relaxed);
        let _ = thread::Builder::new()
            .name("isle-sync".into())
            .spawn(move || run(window, &dir, &receiver));
        Self {
            transfers: crate::transfers::Transfers::load(dir_for_transfers),
            ..Self::default()
        }
    }

    pub fn online(&self) -> bool {
        !self.me.is_empty()
    }
}

/// The Devices page drawn anew from what is known (from a thread that joined, invited or removed).
pub(super) fn refresh() {
    tell_island(json!({"t": "devices"}));
}

/// The next transfer's number: from the clock, so it never meets one kept from before.
static NEXT_TRANSFER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// A transfer going on a thread of its own, telling the island how far it is: at most every TICK, and its end.
pub(super) struct Reporter {
    key: u64,
    way: &'static str,
    name: String,
    peer: String,
    at: u64,
    started: std::time::Instant,
    told: std::cell::Cell<Option<std::time::Instant>>,
}

const TICK: std::time::Duration = std::time::Duration::from_millis(150);

impl Reporter {
    pub(super) fn new(way: &'static str, name: &str, peer: &str) -> Self {
        let _ = NEXT_TRANSFER.compare_exchange(
            0,
            now_ms().max(1) as u64,
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
        );
        Self {
            key: NEXT_TRANSFER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            way,
            name: name.to_owned(),
            peer: peer.to_owned(),
            at: unix_now(),
            started: std::time::Instant::now(),
            told: std::cell::Cell::new(None),
        }
    }

    pub(super) fn tell(&self, state: &str, done: u64, size: u64, path: &str) {
        let seconds = self.started.elapsed().as_secs_f64();
        let rate = if seconds > 0.3 {
            done as f64 / seconds
        } else {
            0.0
        };
        tell_island(
            json!({"t": "transfer", "key": self.key, "way": self.way, "name": self.name,
            "peer": self.peer, "size": size, "done": done, "state": state, "path": path, "at": self.at,
            "rate": rate}),
        );
    }

    pub(super) fn progress(&self, done: u64, size: u64) {
        let now = std::time::Instant::now();
        if self.told.get().is_some_and(|told| now - told < TICK) && done < size {
            return;
        }
        self.told.set(Some(now));
        self.tell("going", done, size, "");
    }
}

/// A message for the island from a thread of its own (a file saved).
fn tell_island(message: Value) {
    if let Ok(mut inbox) = INBOX.lock() {
        inbox.push(message);
    }
    let window = WINDOW.load(std::sync::atomic::Ordering::Relaxed);
    unsafe {
        let _ = PostMessageW(Some(HWND(window as *mut _)), MESSAGE, WPARAM(0), LPARAM(0));
    }
}

/// A message for the app from a thread of its own, taken as if from the hub.
pub(super) fn tell(message: Value) {
    tell_island(message);
}

/// To the server, once the line is up (kept until then).
pub(super) fn send(message: &Value) {
    if let Ok(outbox) = OUTBOX.lock()
        && let Some(sender) = outbox.as_ref()
    {
        let _ = sender.send(message.to_string());
    }
}

/// The clipboard's words for the phone, and whether they are a link to open there; or why they are not sent.
fn clipboard_for_phone() -> Result<(bool, String), &'static str> {
    let words = super::shelf::clipboard::words_to_send()?;
    // As much as a paste takes: the hub drops the line of a message past 256 KiB.
    let units: Vec<u16> = words.encode_utf16().take(super::field::PASTE_MAX).collect();
    let words = String::from_utf16_lossy(&units).trim().to_owned();
    let link = (words.starts_with("https://") || words.starts_with("http://"))
        && !words.chars().any(char::is_whitespace);
    Ok((link, words))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

/// The hub's clock, as it last said.
static HUB_CLOCK: Mutex<sums::HubClock> = Mutex::new(sums::HubClock::new());

/// The hub's time now: it keeps the newer of two changes, and says when it took one.
pub(super) fn hub_now_ms() -> i64 {
    HUB_CLOCK
        .lock()
        .map_or_else(|_| now_ms(), |clock| clock.now(now_ms(), Instant::now()))
}

fn random() -> u128 {
    let mut bytes = [0u8; 16];
    // The system's own random source (as ring takes it), not a hash of the time.
    if ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes).is_err() {
        bytes = (now_ms() as u128 ^ u128::from(std::process::id()) << 64).to_be_bytes();
    }
    u128::from_be_bytes(bytes)
}

/// The commands this computer runs for the other devices (told to the hub: others are never sent here).
pub(super) const ACCEPTS: [&str; 9] = [
    "media", "volume", "lock", "open", "clip", "file", "key", "power", "mixer",
];
/// Commands that hand this computer something or act on it: only from the person's own devices (owners).
const OWNERS_ONLY: [&str; 5] = ["open", "clip", "file", "key", "power"];

// The line

fn run(window: usize, dir: &Path, outbox: &Receiver<String>) {
    let tell = |message: Value| {
        if let Ok(mut inbox) = INBOX.lock() {
            inbox.push(message);
        }
        unsafe {
            let _ = PostMessageW(Some(HWND(window as *mut _)), MESSAGE, WPARAM(0), LPARAM(0));
        }
    };
    let mut failures = 0u32;
    let mut times = times_left();
    loop {
        if times != times_left() {
            times = times_left();
            while outbox.try_recv().is_ok() {}
        }
        tell(json!({"t": "devices"}));
        // Nothing to reach until this computer joins (the Devices page writes hub.json); nor a hub this version
        // can't trust (a plain line to another computer, a kind of TLS it doesn't know).
        let Some(mut hub) = Hub::load(dir).filter(|hub| match hub.trust() {
            Some(line::Trust::Pinned) => true,
            Some(_) => hub.trusted(),
            None => false,
        }) else {
            thread::sleep(Duration::from_secs(2));
            continue;
        };
        let mut token = secret::token(dir);
        let mut up = false;
        for host in hub.hosts.clone() {
            if times != times_left() {
                break;
            }
            let pin = hub.pin();
            if token.is_empty() && !hub.cloud() {
                // Only while moving from the first version: its setup token, over TLS.
                match register(&host, hub.port, &pin, dir) {
                    Some(own) => {
                        secret::keep(dir, &own);
                        token = own;
                    }
                    None => continue,
                }
            }
            match session(&host, &mut hub, &pin, &token, dir, (outbox, times), &tell) {
                Ended::Refused => {
                    // The hub no longer knows this computer: it was removed there (or left). One the first version
                    // set up registers again with its setup token; a joined one joins again with a new code.
                    secret::forget(dir);
                    if hub.trusted() {
                        Hub::forget(dir);
                    }
                    tell(json!({"t": "removed"}));
                    while outbox.try_recv().is_ok() {}
                    break;
                }
                Ended::Left => break,
                Ended::Dropped => {
                    up = true;
                    tell(json!({"t": "offline"}));
                    break;
                }
                Ended::Unreached => {}
            }
        }
        // Soon again after a line that was up; else 2, 4, 8… seconds, up to a minute.
        failures = if up { 0 } else { (failures + 1).min(6) };
        thread::sleep(Duration::from_secs((1u64 << failures).min(60)));
    }
}

/// This computer made a device of the hub with the first version's setup token (Isle's phone token); its own token.
fn register(host: &str, port: u16, pin: &std::sync::Arc<Pin>, dir: &Path) -> Option<String> {
    let setup = std::fs::read_to_string(dir.join("phone-token.txt"))
        .ok()?
        .trim()
        .to_owned();
    if setup.len() < 16 {
        return None;
    }
    let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".into());
    let body = json!({"name": name, "kind": "windows"});
    let (status, answer) = line::request(
        host,
        port,
        pin,
        "POST",
        "/v1/register",
        Some(&setup),
        Some(&body),
        Duration::from_secs(10),
    )
    .ok()?;
    (status == 200).then(|| answer["token"].as_str().map(str::to_owned))?
}

/// How many times this computer left its hub: a line opened before the last time is not the one to keep.
static LEFT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn times_left() -> u32 {
    LEFT.load(std::sync::atomic::Ordering::SeqCst)
}

/// This computer left its hub, whether or not the hub could be told: its line ends, what waited to go to it goes
/// nowhere, and only this computer's own tasks stay.
pub(super) fn left() {
    LEFT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    tell(json!({"t": "removed"}));
}

enum Ended {
    /// This computer left the hub meanwhile (`left`, which has told of it).
    Left,
    Unreached,
    Refused,
    Dropped,
}

/// What this computer is, for the hub's list of devices.
fn hello() -> Value {
    json!({
        "t": "hello",
        "platform": windows_name(),
        "app_version": env!("CARGO_PKG_VERSION"),
        "accepts": ACCEPTS,
    })
}

fn windows_name() -> String {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::w;
    let mut buffer = [0u16; 64];
    let mut size = (buffer.len() * 2) as u32;
    let build = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            w!("CurrentBuild"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let build: u32 = if build.is_ok() {
        String::from_utf16_lossy(&buffer[..(size as usize / 2).saturating_sub(1)])
            .parse()
            .unwrap_or(0)
    } else {
        0
    };
    if build >= 22000 {
        "Windows 11".into()
    } else {
        "Windows 10".into()
    }
}

/// One stay on the hub at `host`, until its line drops.
fn session(
    host: &str,
    hub: &mut Hub,
    pin: &std::sync::Arc<Pin>,
    token: &str,
    dir: &Path,
    (outbox, times): (&Receiver<String>, u32),
    tell: &dyn Fn(Value),
) -> Ended {
    let Ok(mut stream) = line::open(host, hub.port, pin, Duration::from_secs(3)) else {
        return Ended::Unreached;
    };
    let key = sums::base64(&random().to_be_bytes());
    let request = format!(
        "GET /v1/ws HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nAuthorization: Bearer {token}\r\n\r\n",
        line::authority(host, hub.port)
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return Ended::Unreached;
    }
    // The answer's head, and what came after it.
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Ended::Unreached,
            Ok(read) => buffer.extend_from_slice(&chunk[..read]),
        }
        if let Some(at) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if buffer.len() > 16 * 1024 {
            return Ended::Unreached;
        }
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
    if head.starts_with("HTTP/1.1 401") || head.starts_with("HTTP/1.1 403") {
        return Ended::Refused;
    }
    if !head.starts_with("HTTP/1.1 101") {
        return Ended::Unreached;
    }
    buffer.drain(..head_end);
    let _ = stream
        .sock()
        .set_read_timeout(Some(Duration::from_millis(200)));
    let mut heard = Instant::now();
    let write = |stream: &mut Line, opcode: u8, payload: &[u8]| {
        let mask = (random() as u32).to_be_bytes();
        stream
            .write_all(&sums::frame(opcode, payload, mask))
            .is_ok()
            && stream.flush().is_ok()
    };
    if !write(&mut stream, sums::TEXT, hello().to_string().as_bytes()) {
        return Ended::Dropped;
    }
    loop {
        while let Some((frame, used)) = sums::parse(&buffer) {
            if times != times_left() {
                return Ended::Left;
            }
            buffer.drain(..used);
            match frame.opcode {
                sums::TEXT => {
                    if let Ok(message) = serde_json::from_slice::<Value>(&frame.payload) {
                        if message["t"] == "welcome" && !hub.trusted() {
                            // Moved from the first version: pinned only if the hub names the certificate seen.
                            let named = message["tls"]["fingerprint"].as_str().unwrap_or_default();
                            match pin.seen() {
                                Some(seen) if seen == named => {
                                    hub.fingerprint = seen;
                                    hub.port = message["tls"]["port"]
                                        .as_u64()
                                        .and_then(|port| u16::try_from(port).ok())
                                        .unwrap_or(line::PORT);
                                    hub.name = message["server"]["name"]
                                        .as_str()
                                        .unwrap_or("Ondaero Hub")
                                        .into();
                                    let _ = hub.save(dir);
                                }
                                _ => return Ended::Unreached,
                            }
                        }
                        if message["t"] == "welcome" {
                            let role = message["you"]["role"].as_str().unwrap_or("owner");
                            if hub.role != role {
                                hub.role = role.to_owned();
                                let _ = hub.save(dir);
                            }
                        }
                        tell(message);
                    }
                }
                sums::PING => {
                    if !write(&mut stream, sums::PONG, &frame.payload) {
                        return Ended::Dropped;
                    }
                }
                sums::CLOSE => {
                    let code = frame
                        .payload
                        .get(..2)
                        .map(|c| u16::from_be_bytes([c[0], c[1]]));
                    // 4001 removed; 4003 an account deleted or disabled (a cloud hub): its token is no more.
                    return if matches!(code, Some(4001 | 4003)) {
                        Ended::Refused
                    } else {
                        Ended::Dropped
                    };
                }
                _ => {}
            }
        }
        if times != times_left() {
            return Ended::Left;
        }
        // What waits to go.
        loop {
            match outbox.try_recv() {
                Ok(text) => {
                    if !write(&mut stream, sums::TEXT, text.as_bytes()) {
                        return Ended::Dropped;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ended::Dropped,
            }
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Ended::Dropped,
            Ok(read) => {
                heard = Instant::now();
                buffer.extend_from_slice(&chunk[..read]);
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                // The hub pings every 25 s: a minute's silence is a line gone.
                if heard.elapsed() > Duration::from_secs(70) {
                    return Ended::Dropped;
                }
            }
            Err(_) => return Ended::Dropped,
        }
    }
}

/// A file to or from the hub, at the first of its hosts that answers.
pub(super) fn with_hub<T>(
    dir: &Path,
    work: impl Fn(&str, u16, &std::sync::Arc<Pin>, &str) -> Option<T>,
) -> Option<T> {
    let hub = Hub::load(dir).filter(Hub::trusted)?;
    let token = secret::token(dir);
    let pin = hub.pin();
    hub.hosts
        .iter()
        .find_map(|host| work(host, hub.port, &pin, &token))
}

// The island

/// Words onto the clipboard of this person's own device `to`.
pub(super) fn send_text(to: &str, text: &str) {
    send(&json!({"t": "command", "to": to, "name": "clip", "args": {"text": text}}));
}

impl App {
    /// What came from the server.
    pub(super) fn sync_message(&mut self) {
        let messages = INBOX
            .lock()
            .map(|mut inbox| std::mem::take(&mut *inbox))
            .unwrap_or_default();
        for message in messages {
            self.sync_one(&message);
        }
    }

    /// The Devices page's note brought up to date with the line; drawn again if it changed.
    pub(super) fn sync_note(&mut self) {
        let hub = DIR
            .get()
            .and_then(|dir| Hub::load(dir))
            .filter(Hub::trusted);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let devices: Vec<crate::panel::HubDevice> = self
            .sync
            .peers
            .iter()
            .map(|(id, (name, kind, online))| crate::panel::HubDevice {
                id: id.clone(),
                name: name.clone(),
                kind: kind.clone(),
                role: self
                    .sync
                    .roles
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| "owner".into()),
                online: *online,
                me: *id == self.sync.me,
                seen: self.sync.seen.get(id).copied().unwrap_or_default(),
                last: self
                    .sync
                    .seen
                    .get(id)
                    .filter(|at| **at > 0 && !online)
                    .map(|at| {
                        let ahead = super::calendar::now_wall() - now_ms();
                        crate::updating::checked_when(
                            *at as u64 / 1000,
                            now,
                            ahead.div_euclid(1000),
                        )
                    })
                    .unwrap_or_default(),
            })
            .collect();
        let online = self.sync.online();
        let stale = hub.is_none()
            && DIR
                .get()
                .is_some_and(|dir| super::joining::installed_pairing_exists(dir));
        // This computer's own tasks, and the workspaces this person owns (not their own): a person can be invited to
        // one.
        let (local_tasks, spaces) = self.planner_now().map_or((0, Vec::new()), |board| {
            let own = board.own_space();
            let spaces = board
                .spaces
                .iter()
                .filter(|space| {
                    space.role == "owner"
                        && Some(&space.id) != own.as_ref()
                        && space.id != crate::planner::LOCAL_SPACE
                })
                .map(|space| (space.id.clone(), space.name.clone()))
                .collect();
            (board.local_count(), spaces)
        });
        let changed = crate::panel::note_hub(|note| {
            note.local_tasks = local_tasks;
            note.spaces = spaces;
            note.hub = hub.as_ref().map(|hub| hub.name.clone());
            note.stale = stale;
            note.role = hub.as_ref().map(|hub| hub.role.clone()).unwrap_or_default();
            let said = note.said_account;
            note.cloud = hub.as_ref().is_some_and(|hub| hub.cloud() || said);
            note.account = hub
                .as_ref()
                .map(|hub| hub.email.clone())
                .unwrap_or_default();
            note.online = online;
            // Asked for again once the account is back, or another one is here.
            if !online || !note.cloud {
                note.keys = None;
                note.keys_asked = false;
            }
            if note.hub.is_some() {
                note.devices = devices;
                note.account_deleted = false;
            } else {
                note.devices.clear();
                note.invite = None;
                note.approvals.clear();
                note.notice = None;
                note.person_invite = None;
                note.person_form = false;
                note.profile = false;
                note.person_invites = false;
                note.me_name.clear();
                note.me_email.clear();
                note.texts.remove(&crate::onboarding::Entry::ProfileName);
                note.texts.remove(&crate::onboarding::Entry::ProfileEmail);
                note.said_account = false;
                note.email_pending = false;
                note.delete_sent = false;
                note.delete_status = None;
                note.key_made = None;
                note.key_status = None;
            }
            if note
                .invite
                .as_ref()
                .is_some_and(|(_, _, until)| *until <= now)
            {
                note.invite = None;
            }
        });
        if changed {
            self.draw_settings();
        }
    }

    fn sync_one(&mut self, message: &Value) {
        self.sync_one_message(message);
        self.sync_note();
    }

    fn sync_one_message(&mut self, message: &Value) {
        if message["t"] == "welcome"
            && let Ok(mut clock) = HUB_CLOCK.lock()
        {
            clock.hear(message["server_ms"].as_i64(), Instant::now());
        }
        // The Tasks window's planner hears all of it first (spaces, lists, tasks, comments).
        self.tasks_heard(message);
        if message["t"] == "welcome" || message["t"] == "routine" {
            self.routine_tell();
        }
        // Onboarding, the profile, approvals and person invites (win/onboarding.rs).
        if self.onboarding_heard(message) {
            return;
        }
        let text = |key: &str| {
            message
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        match message.get("t").and_then(Value::as_str).unwrap_or_default() {
            "welcome" => {
                super::dongles::set_protocol_2(true);
                self.sync.me = message["you"]["id"].as_str().unwrap_or_default().to_owned();
                self.sync.names.clear();
                self.sync.roles.clear();
                self.sync.seen.clear();
                self.sync.peers.clear();
                for device in message["devices"].as_array().into_iter().flatten() {
                    self.sync_device(device);
                }
                let names = &self.sync.names;
                super::dongles::hub_keeps(|id| names.contains_key(id));
                self.sync.media = message["media"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(device, data)| Some((device.clone(), sums::media_of(data)?)))
                    .collect();
                self.sync_timer_came(&message["timer"]);
                self.sync_settings(&message["settings"]);
                let tasks: Vec<_> = message["tasks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(sums::task_of)
                    .collect();
                // The list is the person's: another's from before is put aside, and goes nowhere.
                let person = message["me"]["person_id"].as_str().unwrap_or_default();
                let turned = self.reminders.turn_to(person);
                self.sync.list_apart = turned.is_none();
                if turned == Some(true) {
                    self.sync.sent_tasks.clear();
                    self.sync_tasks_saved();
                }
                // Not this person's to change (any more): as the hub has them, whatever was done to them here.
                let refused: Vec<String> = self.planner_now().map_or_else(Vec::new, |board| {
                    let known = self.reminders.shared.value.keys();
                    known
                        .filter(|id| {
                            board
                                .task_by_hub(id)
                                .is_some_and(|task| !board.task_writable(task))
                        })
                        .cloned()
                        .collect()
                });
                for id in &refused {
                    self.reminders.shared.value.remove(id);
                }
                self.sync_tasks_came(&tasks, true);
                // What is here, told.
                self.sync.told_song.clear();
                self.sync_song();
                self.sync_tasks();
                self.playing_changed();
            }
            // The phone's notification or call, and the hub's own notes (a low battery), over protocol 2.
            "event"
                if (message["kind"] == "note"
                    && !message["data"]["code"]
                        .as_str()
                        // Those are told of in this program's own words (`tasks_heard`).
                        .is_some_and(|code| {
                            code == "reminder"
                                || code.starts_with("rule")
                                || code.starts_with("owner_")
                                || code.starts_with("battery_")
                        }))
                    || message["kind"] == "call" =>
            {
                let data = &message["data"];
                let field = |key: &str| data[key].as_str().unwrap_or_default().to_owned();
                let pushed = if message["kind"] == "call" {
                    super::phonecall::Pushed::Call {
                        state: field("state"),
                        app: field("app"),
                        name: field("name"),
                        number: field("number"),
                    }
                } else {
                    super::phonecall::Pushed::Note {
                        app: field("app"),
                        title: field("title"),
                        text: field("text"),
                        key: field("key"),
                        reply: matches!(data["reply"].as_str(), Some("1" | "true"))
                            || data["reply"].as_bool() == Some(true),
                    }
                };
                super::dongles::told(pushed);
            }
            // A device low is told of from its own level (`devices_bluetooth`), at each step down: told here as well, it
            // would come twice. Charged is the hub's alone to say.
            "event" if message["kind"] == "note" && message["data"]["code"] == "battery_low" => {}
            "event" if message["kind"] == "note" && message["data"]["code"] == "battery_full" => {
                let args = &message["data"]["args"];
                if let (Some(name), Some(level)) = (args["device"].as_str(), args["level"].as_u64())
                    && self.settings.alert_bluetooth_battery
                    && !self.quiet()
                {
                    let told = crate::devices::charged_told(name, level.min(100) as u8);
                    self.post(super::devices::alert(told));
                }
            }
            // A task's reminder, from the hub (its clock; one that came due while no device was there comes with when it was).
            "event" if message["kind"] == "note" && message["data"]["code"] == "reminder" => {
                let data = &message["data"];
                let title = data["args"]["title"]
                    .as_str()
                    .or(data["text"].as_str())
                    .unwrap_or_default();
                let task = data["args"]["task_id"].as_str().unwrap_or_default();
                let (at, more) = (
                    data["args"]["at_ms"].as_i64(),
                    data["args"]["more"].as_u64(),
                );
                self.task_reminder(title, task, at, more);
            }
            // What an automation of this person's had to say, or why one of them was stopped.
            "event"
                if message["kind"] == "note"
                    && matches!(
                        message["data"]["code"].as_str(),
                        Some("rule" | "rule_paused")
                    ) =>
            {
                self.rule_said(&message["data"]);
            }
            "offline" => {
                super::dongles::set_protocol_2(false);
                self.sync.me.clear();
                self.sync.sent_tasks.clear();
                self.sync.media.clear();
                self.playing_changed();
            }
            "device" => self.sync_device(&message["device"]),
            "device_removed" => {
                let id = text("id");
                self.sync.names.remove(&id);
                self.sync.roles.remove(&id);
                self.sync.seen.remove(&id);
                self.sync.peers.remove(&id);
                super::dongles::hub_keeps(|one| one != id);
                if self.sync.media.remove(&id).is_some() {
                    self.playing_changed();
                }
            }
            "media" => {
                let device = text("device");
                match sums::media_of(&message["data"]) {
                    Some(remote) => self.sync.media.insert(device, remote),
                    None => self.sync.media.remove(&device),
                };
                self.playing_changed();
            }
            "timer" => self.sync_timer_came(&message["state"]),
            "task" => {
                if text("op") == "delete" && self.sync.list_apart {
                } else if text("op") == "delete" {
                    let list = &mut self.reminders.todo.value;
                    let known = &mut self.reminders.shared.value;
                    if sums::drop_task(list, &text("id"), known, &mut self.sync.sent_tasks) {
                        self.sync_tasks_saved();
                    }
                    self.reminders.save_shared();
                } else if let Some(task) = sums::task_of(&message["task"]) {
                    self.sync_tasks_came(&[task], false);
                }
            }
            "command" => {
                let id = text("id");
                if !id.is_empty() {
                    if self.sync.done.contains(&id) {
                        return;
                    }
                    self.sync.done.push_back(id);
                    if self.sync.done.len() > 200 {
                        self.sync.done.pop_front();
                    }
                }
                let name = text("name");
                let sender = text("from");
                // A member's device (someone else's) may not hand this computer links, text, files or keys.
                if self
                    .sync
                    .roles
                    .get(&sender)
                    .is_some_and(|role| role != "owner")
                    && OWNERS_ONLY.contains(&name.as_str())
                {
                    return;
                }
                let from = self
                    .sync
                    .names
                    .get(&sender)
                    .cloned()
                    .unwrap_or_else(|| super::ru::tr("another device").into_owned());
                self.sync_command(&name, &message["args"], &from);
            }
            "removed" => {
                self.sync.me.clear();
                self.sync.timer_key.clear();
                self.sync.timer_waits = false;
                self.sync.sent_tasks.clear();
                self.sync.media.clear();
                self.playing_changed();
            }
            "devices" => self.draw_settings(),
            "settings" => self.sync_settings(&message["data"]),
            // A file from the shelf, put on the server by its thread (or not).
            "transfer" => self.transfer_update(message),
            _ => {}
        }
    }

    fn sync_device(&mut self, device: &Value) {
        // Another device's battery: the phone's, or a computer's.
        if let (Some(id), Some(level)) = (device["id"].as_str(), device["battery"].as_u64())
            && id != self.sync.me
            && device["legacy"].as_bool() != Some(true)
            && level <= 100
        {
            let online = device["online"].as_bool().unwrap_or(false);
            let seen = device["last_seen_ms"].as_i64().unwrap_or_default();
            super::dongles::hub_told(super::dongles::Remote {
                id: id.to_owned(),
                name: device["name"].as_str().unwrap_or(id).to_owned(),
                phone: device["kind"] == "phone",
                level: level as u8,
                charging: device["charging"].as_bool().unwrap_or(false),
                // What the hub kept of a device that is away is of when it was last there.
                heard: if online { now_ms() } else { seen },
                online: Some(online),
            });
        }
        if let (Some(id), Some(name)) = (device["id"].as_str(), device["name"].as_str()) {
            self.sync.names.insert(id.to_owned(), name.to_owned());
            let role = device["role"].as_str().unwrap_or("owner");
            self.sync.roles.insert(id.to_owned(), role.to_owned());
            let seen = device["last_seen_ms"].as_i64().unwrap_or_default();
            self.sync.seen.insert(id.to_owned(), seen);
            if device["legacy"].as_bool() != Some(true) {
                let kind = device["kind"].as_str().unwrap_or_default().to_owned();
                let online = device["online"].as_bool().unwrap_or(false);
                self.sync
                    .peers
                    .insert(id.to_owned(), (name.to_owned(), kind, online));
            }
        }
    }

    /// The devices online a file can be sent to, this one left out: id, name and icon.
    pub(super) fn sync_peers(&self) -> Vec<(String, String, &'static str)> {
        self.sync
            .peers
            .iter()
            .filter(|(id, (_, _, online))| *online && **id != self.sync.me)
            .map(|(id, (name, kind, _))| {
                let icon = match kind.as_str() {
                    "phone" => "isle-smartphone-symbolic",
                    "tablet" => "isle-tablet-symbolic",
                    "laptop" | "computer" | "linux" | "windows" => "isle-laptop-symbolic",
                    _ => "isle-display-symbolic",
                };
                (id.clone(), name.clone(), icon)
            })
            .collect()
    }

    /// The shelf's file `uri` sent to the device `to`: put on the server by a thread of its own, then the device
    /// told to fetch it; the island says how it went.
    pub(super) fn sync_send_file(&mut self, uri: &str, to: &str) {
        let (Some(path), Some(dir)) = (crate::shelf::path_from_uri(uri), DIR.get().cloned()) else {
            return;
        };
        let to = to.to_owned();
        let device = self
            .sync
            .names
            .get(&to)
            .cloned()
            .unwrap_or_else(|| "device".to_owned());
        let name = crate::shelf::file_name(&path).to_owned();
        let size = std::fs::metadata(&path).map_or(0, |m| m.len());
        let reporter = Reporter::new("out", &name, &device);
        reporter.tell("going", 0, size, "");
        let _ = thread::Builder::new()
            .name("isle-send".into())
            .spawn(move || {
                let put = with_hub(&dir, |host, port, pin, token| {
                    super::remote::upload(
                        host,
                        port,
                        pin,
                        token,
                        Path::new(&path),
                        &|done, size| reporter.progress(done, size),
                    )
                });
                if let Some((id, name, size)) = &put {
                    send(&json!({"t": "command", "to": to, "name": "file",
                    "args": {"id": id, "name": name, "size": size}}));
                }
                reporter.tell(
                    if put.is_some() { "done" } else { "failed" },
                    size,
                    size,
                    "",
                );
            });
    }

    /// A transfer's news from its thread: kept, on the Transfers tab, and said on the island.
    fn transfer_update(&mut self, message: &Value) {
        use super::alert::{Alert, Lead};
        use super::osd::Trail;
        use crate::osd::Fill;
        use crate::transfers::{State, Transfer, Way};
        let text = |key: &str| message[key].as_str().unwrap_or_default().to_owned();
        let number = |key: &str| message[key].as_u64().unwrap_or(0);
        let transfer = Transfer {
            key: number("key"),
            way: if text("way") == "in" {
                Way::In
            } else {
                Way::Out
            },
            name: text("name"),
            peer: text("peer"),
            size: number("size"),
            done: number("done"),
            state: match text("state").as_str() {
                "done" => State::Done,
                "failed" => State::Failed,
                _ => State::Going,
            },
            path: text("path"),
            at: number("at"),
            rate: message["rate"].as_f64().unwrap_or(0.0),
        };
        let finished = self.sync.transfers.update(transfer.clone());
        if finished && let Some(dir) = DIR.get() {
            self.sync.transfers.save(dir);
        }
        self.island.shelf.transfers = self.sync.transfers.list.clone();
        let id = format!("transfer-{}", transfer.key);
        let out = transfer.way == Way::Out;
        let peer = &transfer.peer;
        let lead = Lead::Icon(if out {
            "isle-send-symbolic"
        } else {
            "isle-save-symbolic"
        });
        let alert = match transfer.state {
            State::Going => {
                let now = std::time::Instant::now();
                let before = self
                    .island
                    .alerts
                    .shown
                    .as_ref()
                    .filter(|shown| shown.key == "transfer" && shown.id == id)
                    .and_then(|shown| match &shown.trail {
                        Trail::Level(fill, _) => Some(fill.at(now)),
                        _ => None,
                    });
                Alert {
                    key: "transfer",
                    id,
                    lead,
                    title: if out {
                        format!("Sending to {peer}")
                    } else {
                        format!("Receiving from {peer}")
                    },
                    subtitle: format!(
                        "{} \u{b7} {}",
                        transfer.name,
                        crate::transfers::progress_text(&transfer)
                    ),
                    trail: Trail::Level(
                        Fill {
                            to: transfer.fraction(),
                            from: before.unwrap_or(0.0),
                            since: now,
                            fresh: before.is_none(),
                        },
                        transfer.percent(),
                    ),
                    millis: 60_000,
                    page: Some(super::pages::Kind::Shelf),
                    ..Default::default()
                }
            }
            State::Done => Alert {
                key: "transfer",
                id,
                lead,
                title: if out {
                    format!("Sent to {peer}")
                } else {
                    format!("Received from {peer}")
                },
                subtitle: format!(
                    "{} \u{b7} {}",
                    transfer.name,
                    crate::transfers::size_text(transfer.size)
                ),
                tone: Some(crate::look::GREEN),
                action: (!out && !transfer.path.is_empty()).then(|| {
                    (
                        "Show",
                        super::pages::Action::Shelf(super::pages::shelf::Ask::Show(
                            transfer.path.clone(),
                        )),
                    )
                }),
                millis: if out { 5000 } else { 8000 },
                page: Some(super::pages::Kind::Shelf),
                ..Default::default()
            },
            State::Failed => Alert {
                key: "transfer",
                id,
                lead: Lead::Icon("isle-warning-symbolic"),
                title: if out {
                    format!("Not sent to {peer}")
                } else {
                    format!("Not received from {peer}")
                },
                subtitle: transfer.name.clone(),
                tone: Some(crate::look::RED),
                millis: 6000,
                page: Some(super::pages::Kind::Shelf),
                ..Default::default()
            },
        };
        self.post(alert);
        self.shelf_redraw();
    }

    /// The finished transfers off the Transfers tab, and out of transfers.json.
    pub(super) fn clear_transfers(&mut self) {
        self.sync.transfers.clear();
        if let Some(dir) = DIR.get() {
            self.sync.transfers.save(dir);
        }
        self.island.shelf.transfers = self.sync.transfers.list.clone();
        self.shelf_redraw();
    }

    fn sync_settings(&mut self, settings: &Value) {
        if let Some(quiet) = settings["focus_quiet"].as_bool() {
            self.sync.loud_focus = !quiet;
        }
    }

    /// Whether the island keeps quiet: the shared timer on a focus, and the person wants quiet then.
    pub(super) fn focus_quiet(&self) -> bool {
        if self.sync.loud_focus || !self.sync.online() {
            return false;
        }
        let (_, state) = self.timer.shared();
        state.running && state.phase == ondaero_core::pomodoro::Phase::Focus
    }

    /// Something asked of the phone (answer or quieten its call, a reply to a message).
    pub(super) fn ask_phone(name: &str, args: Value) {
        send(&json!({"t": "command", "to": "phones", "name": name, "args": args}));
    }

    /// The clipboard's words sent to the phone: a link to open there, other text onto its clipboard. What can't go (a
    /// password manager's copy) stays here, and why is said, as when the hub is out of reach.
    pub(super) fn send_clipboard_to_phone(&mut self) {
        let found = if self.sync.online() {
            clipboard_for_phone()
        } else {
            Err("The hub could not be reached. Try again when it is back.")
        };
        let (link, words) = match found {
            Ok(found) => found,
            Err(why) => {
                self.post(super::alert::Alert {
                    key: "phone-file",
                    id: "sent".into(),
                    lead: super::alert::Lead::Icon("isle-warning-symbolic"),
                    title: why.into(),
                    // The whole reason, in Russian too.
                    title_lines: 3,
                    tone: Some(crate::look::ORANGE),
                    millis: 6000,
                    ..Default::default()
                });
                return;
            }
        };
        if link {
            Self::ask_phone("open", json!({"url": words}));
        } else {
            Self::ask_phone("clip", json!({"text": words}));
        }
        self.post(super::alert::Alert {
            key: "phone-file",
            id: "sent".into(),
            lead: super::alert::Lead::Icon("isle-phone-symbolic"),
            title: if link {
                "Link sent to the phone"
            } else {
                "Text sent to the phone"
            }
            .into(),
            subtitle: words.chars().take(80).collect(),
            millis: 3000,
            ..Default::default()
        });
    }

    // The timer

    fn sync_timer_came(&mut self, state: &Value) {
        let Some((config, state)) = sums::timer_of(state) else {
            // The hub has none: one changed here meanwhile is told.
            if std::mem::take(&mut self.sync.timer_waits) {
                self.sync_timer();
            }
            return;
        };
        let key = sums::timer_key(&config, &state);
        // Changed here while the line was down: told now, unless another device changed it in that time.
        if std::mem::take(&mut self.sync.timer_waits) && self.sync.timer_key == key {
            self.sync_timer();
            return;
        }
        let (here_config, here_state) = self.timer.shared();
        if key == sums::timer_key(&here_config, &here_state) {
            self.sync.timer_key = key;
            return;
        }
        self.sync.timer_key = key;
        self.timer.adopt(config, state);
        self.sync.taking = true;
        self.timer_changed();
        self.sync.taking = false;
    }

    /// The timer as this computer starts is what the hub last had of it: one changed before the line is up is then
    /// known for a change.
    pub(super) fn sync_timer_begins(&mut self) {
        let (config, state) = self.timer.shared();
        self.sync.timer_key = sums::timer_key(&config, &state);
    }

    /// The timer changed here: the other devices told.
    pub(super) fn sync_timer(&mut self) {
        if self.sync.taking {
            return;
        }
        let (config, state) = self.timer.shared();
        let key = sums::timer_key(&config, &state);
        if key != self.sync.timer_key {
            if !self.sync.online() {
                // As it was when this computer started (or joined): what the hub's is compared with.
                if self.sync.timer_key.is_empty() {
                    self.sync.timer_key = key;
                } else {
                    self.sync.timer_waits = true;
                }
                return;
            }
            self.sync.timer_key = key;
            send(&sums::timer_message(&config, &state));
        }
    }

    // The tasks

    fn sync_tasks_came(&mut self, tasks: &[sums::SharedTask], whole: bool) {
        if self.sync.list_apart {
            return;
        }
        if sums::take_tasks(
            &mut self.reminders.todo.value,
            tasks,
            whole,
            &mut self.reminders.shared.value,
            &mut self.sync.sent_tasks,
            super::reminders::start_of_day(hub_now_ms()),
        ) {
            self.sync_tasks_saved();
        }
        self.reminders.save_shared();
    }

    fn sync_tasks_saved(&mut self) {
        self.sync.taking = true;
        self.reminders_saved();
        self.sync.taking = false;
    }

    /// The to-do list changed here (or the line is back): what the other devices have yet to hear, told.
    pub(super) fn sync_tasks(&mut self) {
        if self.sync.taking || self.sync.list_apart || !self.sync.online() {
            return;
        }
        let now = hub_now_ms();
        let before = self.reminders.todo.value.items().len();
        let messages = sums::task_changes(
            &mut self.reminders.todo.value,
            &self.reminders.shared.value,
            &mut self.sync.sent_tasks,
            now,
            || sums::new_id(random()),
        );
        if !messages.is_empty() {
            // The ids given, kept.
            debug_assert_eq!(before, self.reminders.todo.value.items().len());
            self.reminders.save_todo_now();
        }
        for message in &messages {
            send(message);
        }
    }

    // Music

    /// The song playing here, told (as it changes).
    pub(super) fn sync_song(&mut self) {
        let playing = self.media.now();
        let key = playing
            .as_ref()
            .map(|p| format!("{}|{}|{}", p.song.title, p.song.artist, p.playing))
            .unwrap_or_default();
        if key == self.sync.told_song || !self.sync.online() {
            return;
        }
        self.sync.told_song = key;
        let data = playing.filter(|p| !p.song.title.is_empty()).map(|p| {
            let app = p.song.app.rsplit(['!', '\\', '.']).next().unwrap_or_default().to_owned();
            json!({
                "title": p.song.title, "artist": p.song.artist, "app": app, "playing": p.playing,
                "position_ms": p.position_at(Instant::now()) as i64, "duration_ms": p.length_ms as i64,
                "at_ms": hub_now_ms(),
            })
        });
        send(&json!({"t": "media", "data": data}));
    }

    /// The song another device plays, as the island shows it, while nothing plays here: its artist says where.
    pub(super) fn remote_playing(&self) -> Option<(String, crate::media::Playing)> {
        let (device, remote) = sums::remote_on_show(&self.sync.media, &self.sync.me)?;
        // Where it plays: "on Laptop", or "on another device" for one without a name.
        let place = match self.sync.names.get(device) {
            Some(name) => format!("{} {name}", super::ru::tr("on")),
            None => super::ru::tr("on another device").into_owned(),
        };
        let artist = if remote.artist.is_empty() {
            place
        } else {
            format!("{} \u{b7} {place}", remote.artist)
        };
        let late = if remote.playing {
            (hub_now_ms() - remote.at_ms).max(0) as f64
        } else {
            0.0
        };
        let playing = crate::media::Playing {
            song: crate::media::Song {
                title: remote.title.clone(),
                artist,
                album: String::new(),
                cover: None,
                app: remote.app.clone(),
            },
            playing: remote.playing,
            position_ms: remote.position_ms + late,
            length_ms: remote.length_ms,
            rate: 1.0,
            at: Instant::now(),
        };
        Some((device.to_owned(), playing))
    }

    /// Play, pause or skip on the device whose song is on show.
    pub(super) fn remote_media(&self, device: &str, command: &super::media::Command) {
        let action = match command {
            super::media::Command::PlayPause => "play_pause",
            super::media::Command::Next => "next",
            super::media::Command::Previous => "previous",
            super::media::Command::Seek(_) => return,
        };
        send(&json!({"t": "command", "to": device, "name": "media", "args": {"action": action}}));
    }

    // The remote

    fn sync_command(&mut self, name: &str, args: &Value, from: &str) {
        match name {
            "media" => {
                let command = match args["action"].as_str().unwrap_or_default() {
                    "play_pause" | "play" | "pause" => super::media::Command::PlayPause,
                    "next" => super::media::Command::Next,
                    "previous" => super::media::Command::Previous,
                    _ => return,
                };
                self.media.ask(command);
            }
            "volume" => {
                if let Some(level) = args["level"].as_f64() {
                    super::audio::set_level(level / 100.0);
                } else if let Some(step) = args["step"].as_f64() {
                    let now = super::audio::volume().map_or(0.0, |volume| volume.level);
                    super::audio::set_level(now + step / 100.0);
                }
                if let Some(muted) = args["mute"].as_bool() {
                    super::audio::set_muted(muted);
                }
            }
            "lock" => unsafe {
                let _ = windows::Win32::System::Shutdown::LockWorkStation();
            },
            "open" => super::remote::open(args["url"].as_str().unwrap_or_default()),
            "clip" => {
                let words = args["text"].as_str().unwrap_or_default();
                if words.is_empty() {
                    return;
                }
                super::field::set_clipboard(self.island.hwnd, words);
                self.post(super::alert::Alert {
                    key: "phone-file",
                    id: "clip".into(),
                    lead: super::alert::Lead::Icon("isle-phone-symbolic"),
                    title: format!(
                        "{} \u{201C}{from}\u{201D}",
                        super::ru::tr("On the clipboard: text from")
                    ),
                    subtitle: words.chars().take(80).collect(),
                    millis: 4000,
                    ..Default::default()
                });
            }
            "file" => {
                let (id, name) = (
                    args["id"].as_str().unwrap_or_default().to_owned(),
                    args["name"].as_str().unwrap_or("file").to_owned(),
                );
                let Some(dir) = DIR.get().cloned() else {
                    return;
                };
                let reporter = Reporter::new("in", &name, from);
                reporter.tell("going", 0, args["size"].as_u64().unwrap_or(0), "");
                let _ = thread::Builder::new()
                    .name("isle-file".into())
                    .spawn(move || {
                        let saved = with_hub(&dir, |host, port, pin, token| {
                            super::remote::download(
                                host,
                                port,
                                pin,
                                token,
                                &id,
                                &name,
                                &|done, size| reporter.progress(done, size),
                            )
                        });
                        let path = saved
                            .as_ref()
                            .map(|path| path.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let size = saved
                            .as_ref()
                            .and_then(|path| std::fs::metadata(path).ok())
                            .map_or(0, |m| m.len());
                        reporter.tell(
                            if saved.is_some() { "done" } else { "failed" },
                            size,
                            size,
                            &path,
                        );
                    });
            }
            "key" => super::remote::key(args["key"].as_str().unwrap_or_default()),
            "power" => super::remote::power(args["action"].as_str().unwrap_or_default()),
            "mixer" => {
                let key = args["id"].as_str().unwrap_or_default();
                match args["action"].as_str().unwrap_or_default() {
                    "set" => super::audio::set_app_level(
                        key,
                        args["level"].as_f64().unwrap_or(100.0) / 100.0,
                    ),
                    "mute" => {
                        super::audio::set_app_muted(key, args["muted"].as_bool().unwrap_or(true))
                    }
                    _ => {}
                }
                // The apps and their sound now, for the phone's list.
                let apps: Vec<Value> = super::audio::app_volumes()
                    .into_iter()
                    .map(|app| {
                        json!({"id": app.key, "name": app.name, "level": (app.level * 100.0).round() as i64,
                               "muted": app.muted})
                    })
                    .collect();
                send(&json!({"t": "event", "kind": "mixer", "data": {"apps": apps}}));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    use windows::Win32::System::StationsAndDesktops::{
        CreateDesktopW, CreateWindowStationW, DESKTOP_CONTROL_FLAGS, SetProcessWindowStation,
        SetThreadDesktop,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
    };
    use windows::core::{HSTRING, PCWSTR, w};

    use super::*;
    use crate::clips::PRIVATE_FORMATS;
    use crate::win::shelf::clipboard;

    /// Set for the test's own process, the one that leaves the person's window station.
    const APART: &str = "ONDAERO_TEST_CLIPBOARD_APART";

    /// This process moved to another window station than the person's, with its own clipboard: theirs is neither read
    /// nor written. Gives a window there to own the copies.
    fn own_clipboard() -> HWND {
        const WINSTA_ALL_ACCESS: u32 = 0x37f;
        const GENERIC_ALL: u32 = 0x1000_0000;
        unsafe {
            let station = CreateWindowStationW(PCWSTR::null(), 0, WINSTA_ALL_ACCESS, None).unwrap();
            SetProcessWindowStation(station).unwrap();
            let desktop = CreateDesktopW(
                w!("ondaero-test"),
                PCWSTR::null(),
                None,
                DESKTOP_CONTROL_FLAGS(0),
                GENERIC_ALL,
                None,
            )
            .unwrap();
            SetThreadDesktop(desktop).unwrap();
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .unwrap()
        }
    }

    /// A file only one process holds at a time, at most half a minute waited for.
    fn turn() -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        let file = std::env::temp_dir().join("ondaero-test-clipboard.lock");
        let until = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let mut open = std::fs::File::options();
            match open.write(true).create(true).share_mode(0).open(&file) {
                Ok(held) => return held,
                Err(why) => assert!(std::time::Instant::now() < until, "{why}"),
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Copies `words`, with a program's `mark` and its value beside them.
    fn copy(owner: HWND, words: &str, mark: Option<(&str, u32)>) {
        let wide = words.encode_utf16().chain(Some(0));
        let mut formats = vec![(
            u32::from(CF_UNICODETEXT.0),
            wide.flat_map(u16::to_le_bytes).collect(),
        )];
        if let Some((name, value)) = mark {
            let id = unsafe { RegisterClipboardFormatW(&HSTRING::from(name)) };
            assert_ne!(id, 0);
            formats.push((id, value.to_le_bytes().to_vec()));
        }
        clipboard::put(owner, &formats).unwrap();
    }

    #[test]
    fn a_private_copy_is_not_sent_to_the_phone() {
        if std::env::var_os(APART).is_none() {
            // A process has one window station for all its threads: a process of its own, the other tests left alone.
            let run = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "win::sync::tests::a_private_copy_is_not_sent_to_the_phone",
                ])
                .env(APART, "1")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&run.stdout);
            assert!(
                run.status.success() && said.contains("1 passed"),
                "{said}{}",
                String::from_utf8_lossy(&run.stderr)
            );
            return;
        }
        // Windows gives every process of a sign-in the same nameless station: another run of this test waits.
        let _turn = turn();
        let owner = own_clipboard();

        // Words and links go as they are, less the room round them.
        copy(owner, "  Hello, phone \r\n", None);
        assert_eq!(clipboard_for_phone(), Ok((false, "Hello, phone".into())));
        copy(owner, "https://ondaero.com/a?b=c\r\n", None);
        assert_eq!(
            clipboard_for_phone(),
            Ok((true, "https://ondaero.com/a?b=c".into()))
        );
        copy(owner, "see https://ondaero.com", None);
        assert_eq!(
            clipboard_for_phone(),
            Ok((false, "see https://ondaero.com".into()))
        );
        // The history's mark may also say the copy can be kept.
        copy(owner, "kept", Some(("CanIncludeInClipboardHistory", 1)));
        assert_eq!(clipboard_for_phone(), Ok((false, "kept".into())));
        // A long text is cut as before: the hub drops the line of a message past 256 KiB.
        copy(owner, &"\u{44f}".repeat(100_000), None);
        let (_, long) = clipboard_for_phone().unwrap();
        assert_eq!(long.encode_utf16().count(), 1 << 16);

        // A secret stays here, whichever mark it has, a link too.
        for mark in PRIVATE_FORMATS {
            for secret in ["correct horse battery", "https://ondaero.com/?key=secret"] {
                copy(owner, secret, Some((mark, 0)));
                let why = clipboard_for_phone().expect_err(mark);
                assert!(why.contains("marked private"), "{mark}: {why}");
            }
        }

        // Nothing to send is said too.
        copy(owner, " \r\n", None);
        assert!(clipboard_for_phone().is_err());
    }

    /// Against a test hub: its address in `ONDAERO_TEST_CLOUD`, a device's token in `ONDAERO_TEST_TOKEN`. Changes the
    /// line lost, and ones the hub took with its answer lost, end at the hub once each.
    #[test]
    #[ignore = "needs a test hub: ONDAERO_TEST_CLOUD, ONDAERO_TEST_TOKEN"]
    fn a_real_hub_has_every_change_after_the_line_drops() {
        use crate::planner::{Board, Clock};
        let var = |name: &str| std::env::var(name).unwrap();
        let at = crate::cloud::Endpoint::parse(&var("ONDAERO_TEST_CLOUD")).unwrap();
        let token = var("ONDAERO_TEST_TOKEN");
        let dir = std::env::temp_dir().join(format!("ondaero-unsent-hub-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let today = crate::calendar::Day::parse("2026-12-28").unwrap();
        let clock = Clock {
            at_of: &|_| None,
            ms_of: &|_| None,
            today,
        };
        let mut n = 0;
        let run = random();
        let mut new_id = || {
            n += 1;
            format!("{run:032x}-{n}")
        };
        // One stay on the hub: what it said, until it is quiet; then the line is dropped.
        let stay = |go: &mut dyn FnMut(&Value) -> Vec<Value>, hear: bool| {
            let (sender, outbox) = channel::<String>();
            let (said, heard) = channel::<Value>();
            let (mut hub, token, dir) = (at.hub("", "", ""), token.clone(), dir.clone());
            let line = thread::spawn(move || {
                let host = hub.hosts[0].clone();
                let pin = hub.pin();
                session(
                    &host,
                    &mut hub,
                    &pin,
                    &token,
                    &dir,
                    (&outbox, times_left()),
                    &|message| {
                        let _ = said.send(message);
                    },
                )
            });
            let mut welcomed = false;
            while let Ok(message) = heard.recv_timeout(Duration::from_millis(1500)) {
                welcomed |= message["t"] == "welcome";
                if welcomed && (hear || message["t"] == "welcome") {
                    for message in go(&message) {
                        sender.send(message.to_string()).unwrap();
                    }
                }
            }
            assert!(welcomed);
            drop(sender);
            assert!(matches!(line.join().unwrap(), Ended::Dropped));
        };
        let take = |board: &mut Board, message: &Value| match message["t"].as_str() {
            Some("welcome") => board.hub_welcome(message, &clock),
            Some("task") if message["op"] == "delete" => {
                board.hub_task_gone(message["id"].as_str().unwrap());
            }
            Some("task") => board.hub_task(&message["task"], &clock),
            Some("list") if message["op"] == "put" => board.hub_list(&message["list"]),
            Some("comment") => board.hub_comment(&message["comment"]),
            _ => {}
        };
        let titles = |board: &Board| {
            let mut titles: Vec<_> = board.tasks.iter().map(|t| t.title.clone()).collect();
            titles.sort();
            titles
        };

        let mut board = Board::empty();
        // Two tasks there, the plain way: each is told, answered, and nothing is kept.
        let mut first = true;
        stay(
            &mut |message| {
                take(&mut board, message);
                if std::mem::take(&mut first) {
                    let list = board.lists[0].id;
                    board.add("Kept", list, 0, None, false).unwrap();
                    board.add("To delete", list, 0, None, false).unwrap();
                }
                board.changes(now_ms(), &clock, &mut new_id)
            },
            true,
        );
        assert_eq!(board.unsent(&clock), None);
        assert_eq!(titles(&board), ["Kept", "To delete"]);

        // Lost on the way: made while the line is thought up, never written to it.
        let of =
            |board: &Board, title: &str| board.tasks.iter().find(|t| t.title == title).unwrap().id;
        let list = board.lists[0].id;
        let gone = of(&board, "To delete");
        board.delete_held(&[gone]);
        board.release(&[gone]);
        board.add("Lost on the way", list, 0, None, false).unwrap();
        let kept = of(&board, "Kept");
        board.task_mut(kept).unwrap().note = "Edited".into();
        assert!(board.comment(kept, "Said", now_ms(), new_id()).is_some());
        board.outbox.clear();
        assert_eq!(board.changes(now_ms(), &clock, &mut new_id).len(), 3);
        board.hub_gone();
        // The app closed and started again meanwhile.
        crate::unsent::save(&dir, board.unsent(&clock).as_ref()).unwrap();
        let mut board = Board::empty();
        board.keep_unsent(crate::unsent::load(&dir).unwrap());

        // Taken by the hub, its answers lost.
        stay(
            &mut |message| {
                take(&mut board, message);
                let mut out = board.changes(now_ms(), &clock, &mut new_id);
                out.append(&mut board.outbox);
                assert_eq!(out.len(), 4, "{out:?}");
                out
            },
            false,
        );
        board.hub_gone();
        assert!(board.unsent(&clock).is_some());

        // There, once each, and with nothing left to send.
        let mut sent = Vec::new();
        stay(
            &mut |message| {
                take(&mut board, message);
                sent = board.changes(now_ms(), &clock, &mut new_id);
                sent.append(&mut board.outbox);
                sent.clone()
            },
            true,
        );
        assert_eq!(titles(&board), ["Kept", "Lost on the way"]);
        let kept = of(&board, "Kept");
        assert_eq!(board.task(kept).unwrap().note, "Edited");
        assert_eq!(board.unsent(&clock), None);

        // One task changed here with the line down, and on another device meanwhile; the app is closed and started.
        board.hub_gone();
        let mut phone = Board::empty();
        phone.keep_unsent(None);
        let step = |board: &mut Board, title: &str, id: String| {
            let task = board.task_mut(kept).unwrap();
            task.subtasks.push(crate::planner::Subtask {
                id,
                title: title.into(),
                done: false,
            });
        };
        step(&mut board, "From the PC", new_id());
        let task = board.task_mut(kept).unwrap();
        task.note = "Edited\nhere".into();
        task.tags = vec!["pc".into()];
        crate::unsent::save(&dir, board.unsent(&clock).as_ref()).unwrap();
        let (mut first, ids) = (true, [new_id(), new_id(), new_id()]);
        stay(
            &mut |message| {
                take(&mut phone, message);
                if std::mem::take(&mut first) {
                    let id = of(&phone, "Kept");
                    let task = phone.task_mut(id).unwrap();
                    task.note = "On the phone\nEdited".into();
                    task.tags = vec!["phone".into()];
                    task.title = "Kept, renamed".into();
                    task.subtasks.push(crate::planner::Subtask {
                        id: ids[0].clone(),
                        title: "From the phone".into(),
                        done: false,
                    });
                }
                phone.changes(now_ms(), &clock, &mut || ids[1].clone())
            },
            true,
        );
        let mut board = Board::empty();
        board.keep_unsent(crate::unsent::load(&dir).unwrap());
        for _ in 0..2 {
            let mut more = || ids[2].clone();
            stay(
                &mut |message| {
                    take(&mut board, message);
                    board.changes(now_ms(), &clock, &mut more)
                },
                true,
            );
            let task = board.task(of(&board, "Kept, renamed")).unwrap();
            assert_eq!(task.note, "On the phone\nEdited\nhere");
            assert_eq!(task.tags, ["pc", "phone"]);
            let steps: Vec<_> = task.subtasks.iter().map(|s| s.title.as_str()).collect();
            assert_eq!(steps, ["From the PC", "From the phone"]);
            assert_eq!(board.unsent(&clock), None);
            board = Board::empty();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
