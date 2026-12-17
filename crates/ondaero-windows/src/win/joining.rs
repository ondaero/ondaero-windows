// SPDX-License-Identifier: GPL-3.0-or-later

//! Devices joining the hub (docs/protocol.md in ondaero-hub): this computer joins with an invite code (found on the
//! network, or at an address typed), shows a code another device can join with, and, as an owner, says yes or no
//! to a device that asks, after comparing the number both show.

use std::collections::BTreeSet;
use std::net::UdpSocket;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MessageBoxW,
};
use windows::core::HSTRING;

use super::secret;
use crate::line::{self, Hub, Pin};

/// UDP port the hub answers "ONDAERO?" on.
pub const DISCOVERY_PORT: u16 = 47802;

/// Join requests already being asked about, so the same one is asked once.
static ASKING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
static JOINING: Mutex<()> = Mutex::new(());

/// What went wrong joining, in words for the settings page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    BadAddress,
    AlreadyPaired,
    NotFound,
    NotReached,
    WrongCode,
    TooManyTries,
    Denied,
    Expired,
}

impl Problem {
    pub fn words(&self) -> &'static str {
        match self {
            Self::BadAddress => "Enter the hub\u{2019}s host or host:port",
            Self::AlreadyPaired => {
                "This computer already has a hub configuration; it was not changed"
            }
            Self::NotFound => "No Ondaero Hub answered on this network",
            Self::NotReached => "The hub did not answer at that address",
            Self::WrongCode => "That code is wrong or has expired",
            Self::TooManyTries => "Too many wrong codes: wait a few minutes",
            Self::Denied => "The other device said no",
            Self::Expired => "Nobody answered in time",
        }
    }
}

/// Hubs answering on this network: their hosts and announcements.
pub fn discover(wait: Duration) -> Vec<(String, Value)> {
    let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else {
        return Vec::new();
    };
    let _ = socket.set_broadcast(true);
    let _ = socket.set_read_timeout(Some(Duration::from_millis(300)));
    // Every network's own broadcast address too: with several adapters (a VPN's, a virtual machine's) Windows sends
    // 255.255.255.255 out of only one of them.
    let mut targets = vec![std::net::Ipv4Addr::BROADCAST];
    for (lan, _) in super::shelf::phone::adapters().0 {
        let broadcast = lan.broadcast();
        if lan.prefix < 31 && !targets.contains(&broadcast) {
            targets.push(broadcast);
        }
    }
    for target in targets {
        let _ = socket.send_to(b"ONDAERO?", (target, DISCOVERY_PORT));
    }
    let start = Instant::now();
    let mut found: Vec<(String, Value)> = Vec::new();
    let mut buffer = [0u8; 2048];
    while start.elapsed() < wait {
        if let Ok((read, from)) = socket.recv_from(&mut buffer) {
            let Ok(said) = serde_json::from_slice::<Value>(&buffer[..read]) else {
                continue;
            };
            let host = from.ip().to_string();
            if said["ondaero"].is_number() && !found.iter().any(|(known, _)| *known == host) {
                found.push((host, said));
            }
        }
    }
    found
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Endpoint {
    host: String,
    port: u16,
}

/// The hub typed on the Devices page: host, host:port, [IPv6]:port. The device line is TLS with the hub's own
/// pinned certificate on its own port, never a web server's, so `https://host` is taken as that host on the hub's
/// port (47801) too, not 443: a reverse proxy in front of the hub can't carry it.
fn explicit_endpoint(text: &str) -> Option<Endpoint> {
    let input = text.trim();
    let (origin, https) = match input.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => (rest, true),
        Some(_) => return None,
        None => (input, false),
    };
    let default_port = line::PORT;
    let origin = origin.strip_suffix('/').unwrap_or(origin);
    if origin.is_empty()
        || origin.contains(['/', '?', '#', '@', '%'])
        || origin.as_bytes().contains(&0x5c)
        || origin
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return None;
    }
    let port_of = |value: &str| {
        if value.is_empty() || !value.bytes().all(|digit| digit.is_ascii_digit()) {
            return None;
        }
        value.parse::<u16>().ok().filter(|port| *port != 0)
    };
    let (host, port) = if let Some(raw) = origin.strip_prefix('[') {
        let (ip, tail) = raw.split_once(']')?;
        ip.parse::<std::net::Ipv6Addr>().ok()?;
        let port = if tail.is_empty() {
            default_port
        } else {
            port_of(tail.strip_prefix(':')?)?
        };
        (ip, port)
    } else if origin.parse::<std::net::Ipv6Addr>().is_ok() && !https {
        (origin, default_port)
    } else {
        let (host, port) = if let Some((host, tail)) = origin.rsplit_once(':') {
            (host, port_of(tail)?)
        } else {
            (origin, default_port)
        };
        let dns = host.strip_suffix('.').unwrap_or(host);
        if dns.len() > 253
            || !dns.split('.').all(|part| {
                !part.is_empty()
                    && part.len() <= 63
                    && !part.starts_with('-')
                    && !part.ends_with('-')
                    && part
                        .bytes()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-')
            })
        {
            return None;
        }
        (host, port)
    };
    Some(Endpoint {
        host: host.to_ascii_lowercase(),
        port,
    })
}

/// Whether any hub configuration is here, usable or not: joining never replaces one.
pub fn installed_pairing_exists(dir: &Path) -> bool {
    dir.join("hub.json").exists() || dir.join("hub.txt").exists() || secret::present(dir)
}

/// This computer joins the hub at `host` (or the first found on the network) with an invite `code`; `check` is told
/// the number to compare with the device that answers. Kept in `hub.json` and the protected token once let in.
pub fn join(
    dir: &Path,
    code: &str,
    host: Option<&str>,
    check: &dyn Fn(&str),
) -> Result<Hub, Problem> {
    let _serial = JOINING.lock().map_err(|_| Problem::NotReached)?;
    if installed_pairing_exists(dir) {
        return Err(Problem::AlreadyPaired);
    }
    let targets: Vec<Endpoint> = match host {
        Some(host) => vec![explicit_endpoint(host).ok_or(Problem::BadAddress)?],
        None => {
            let found = discover(Duration::from_secs(2));
            if found.is_empty() {
                return Err(Problem::NotFound);
            }
            found
                .into_iter()
                .map(|(host, _)| Endpoint {
                    host,
                    port: line::PORT,
                })
                .collect()
        }
    };
    let mut last = Problem::NotReached;
    for Endpoint { host, port } in targets {
        match join_at(dir, code, &host, port, check) {
            Ok(hub) => return Ok(hub),
            Err(Problem::NotReached) => {}
            Err(problem) => last = problem,
        }
    }
    Err(last)
}

fn join_at(
    dir: &Path,
    code: &str,
    host: &str,
    port: u16,
    check: &dyn Fn(&str),
) -> Result<Hub, Problem> {
    // The certificate seen first: the proof binds the code to it, so a hub in between learns nothing usable.
    let pin = Pin::new(None);
    let (status, info) = line::request(
        host,
        port,
        &pin,
        "GET",
        "/v1/info",
        None,
        None,
        Duration::from_secs(5),
    )
    .map_err(|_| Problem::NotReached)?;
    let fingerprint = pin.seen().ok_or(Problem::NotReached)?;
    if status != 200 || info["fingerprint"].as_str() != Some(fingerprint.as_str()) {
        return Err(Problem::NotReached);
    }
    let pin = Pin::new(Some(&fingerprint));
    // Looked at again before the hub is asked: refused only after a yes, the hub would keep a device nobody uses.
    if installed_pairing_exists(dir) {
        return Err(Problem::AlreadyPaired);
    }
    let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".into());
    let body = json!({
        "proof": line::proof(code, &fingerprint),
        "name": name,
        "kind": "windows",
        "platform": "Windows",
        "app_version": env!("CARGO_PKG_VERSION"),
    });
    let (status, asked) = line::request(
        host,
        port,
        &pin,
        "POST",
        "/v1/join",
        None,
        Some(&body),
        Duration::from_secs(10),
    )
    .map_err(|_| Problem::NotReached)?;
    match status {
        200 => {}
        403 => return Err(Problem::WrongCode),
        429 => return Err(Problem::TooManyTries),
        _ => return Err(Problem::NotReached),
    }
    let id = asked["join"]
        .as_str()
        .ok_or(Problem::NotReached)?
        .to_owned();
    if asked["status"] != "approved" {
        check(asked["check"].as_str().unwrap_or_default());
    }
    let until = Instant::now() + Duration::from_secs(asked["expires_in"].as_u64().unwrap_or(300));
    loop {
        let path = format!("/v1/joins/{id}?wait=25");
        let answer = line::request(
            host,
            port,
            &pin,
            "GET",
            &path,
            None,
            None,
            Duration::from_secs(35),
        );
        match answer {
            Ok((200, said)) if said["status"] == "approved" => {
                let token = said["token"].as_str().ok_or(Problem::NotReached)?;
                let hub = Hub {
                    hosts: vec![host.to_owned()],
                    port,
                    fingerprint,
                    name: said["server"]["name"]
                        .as_str()
                        .unwrap_or("Ondaero Hub")
                        .to_owned(),
                    role: said["device"]["role"]
                        .as_str()
                        .unwrap_or("member")
                        .to_owned(),
                };
                // Check the issued token on the same pinned TLS endpoint before making any local change.
                let (verified, _) = line::request(
                    host,
                    port,
                    &pin,
                    "GET",
                    "/v1/devices",
                    Some(token),
                    None,
                    Duration::from_secs(5),
                )
                .map_err(|_| Problem::NotReached)?;
                if verified != 200 {
                    return Err(Problem::NotReached);
                }
                // Not kept here after all (a configuration came meanwhile, or the files can't be written): this
                // device takes itself off the hub again, so none is left there unused.
                let withdraw = |problem: Problem| {
                    if let Some(me) = said["device"]["id"].as_str() {
                        let _ = line::request(
                            host,
                            port,
                            &pin,
                            "DELETE",
                            &format!("/v1/devices/{me}"),
                            Some(token),
                            None,
                            Duration::from_secs(5),
                        );
                    }
                    Err(problem)
                };
                if installed_pairing_exists(dir) {
                    return withdraw(Problem::AlreadyPaired);
                }
                if !secret::keep_new(dir, token) {
                    return withdraw(Problem::NotReached);
                }
                if hub.save_new(dir).is_err() {
                    secret::forget_new(dir);
                    return withdraw(Problem::NotReached);
                }
                return Ok(hub);
            }
            Ok((200, said)) if said["status"] == "denied" => return Err(Problem::Denied),
            Ok((200, _)) => {}
            Ok((404 | 410, _)) => return Err(Problem::Expired),
            _ => std::thread::sleep(Duration::from_secs(2)),
        }
        if Instant::now() > until {
            return Err(Problem::Expired);
        }
    }
}

/// A fresh invite code (only an owner gets one) and how many seconds it holds; with the link a phone scans.
pub fn invite(dir: &Path, role: &str) -> Option<(String, String, u64)> {
    let hub = Hub::load(dir).filter(Hub::pinned)?;
    let token = secret::token(dir);
    let pin = hub.pin();
    let body = json!({"role": role});
    hub.hosts.iter().find_map(|host| {
        let (status, said) = line::request(
            host,
            hub.port,
            &pin,
            "POST",
            "/v1/invites",
            Some(&token),
            Some(&body),
            Duration::from_secs(10),
        )
        .ok()?;
        if status != 200 {
            return None;
        }
        let code = said["code"].as_str()?.to_owned();
        let link = format!(
            "ondaero://join?v=2&c={}&fp={}&a={}&p={}&n={}",
            line::normal(&code),
            hub.fingerprint,
            escaped(host),
            hub.port,
            escaped(&hub.name)
        );
        Some((code, link, said["expires_in"].as_u64().unwrap_or(600)))
    })
}

fn escaped(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The device `id` taken off the hub (this computer's own id: it leaves); whether the hub said so.
pub fn remove(dir: &Path, id: &str) -> bool {
    let Some(hub) = Hub::load(dir).filter(Hub::pinned) else {
        return false;
    };
    let token = secret::token(dir);
    let pin = hub.pin();
    let path = format!("/v1/devices/{id}");
    hub.hosts.iter().any(|host| {
        line::request(
            host,
            hub.port,
            &pin,
            "DELETE",
            &path,
            Some(&token),
            None,
            Duration::from_secs(10),
        )
        .is_ok_and(|(status, _)| status == 200 || status == 404)
    })
}

/// A device asks to join (`join_request`): this owner is asked, on its own thread so the island goes on, and the
/// answer goes to the hub.
pub fn ask(request: Value) {
    let Some(dir) = super::sync::dir() else {
        return;
    };
    let id = request["join_id"].as_str().unwrap_or_default().to_owned();
    if id.is_empty()
        || !ASKING
            .lock()
            .is_ok_and(|mut asking| asking.insert(id.clone()))
    {
        return;
    }
    let _ = std::thread::Builder::new().name("ondaero-join".into()).spawn(move || {
        let name = request["name"].as_str().unwrap_or("A device");
        let platform = request["platform"].as_str().filter(|text| !text.is_empty()).unwrap_or("unknown system");
        let check = request["check"].as_str().unwrap_or_default();
        let words = format!(
            "\u{201C}{name}\u{201D} ({platform}) asks to join your devices.\n\nIt shows the number {check}. Allow it \
             only if the number on it is the same.\n\nIt will see your shared timer, to-do list and music, and send \
             you files."
        );
        let answer = unsafe {
            MessageBoxW(
                None,
                &HSTRING::from(words),
                &HSTRING::from("Ondaero: a new device"),
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND,
            )
        };
        let allow = answer == IDYES;
        if let Some(hub) = Hub::load(&dir).filter(Hub::pinned) {
            let token = secret::token(&dir);
            let pin: Arc<Pin> = hub.pin();
            let body = json!({"allow": allow});
            let path = format!("/v1/joins/{id}");
            let _ = hub.hosts.iter().find(|host| {
                line::request(host, hub.port, &pin, "POST", &path, Some(&token), Some(&body), Duration::from_secs(10))
                    .is_ok_and(|(status, _)| status == 200 || status == 404 || status == 409)
            });
        }
        if let Ok(mut asking) = ASKING.lock() {
            asking.remove(&id);
        }
    });
}

/// Another owner answered (`join_done`). The question already open stays until closed; its answer then finds the
/// request gone, which the hub refuses harmlessly.
pub fn answered(_id: &str) {}

#[cfg(test)]
mod endpoint_tests {
    use super::*;

    #[test]
    fn explicit_hub_endpoint_preserves_port_and_rejects_ambiguous_urls() {
        assert_eq!(
            explicit_endpoint("my-hub.example").unwrap().port,
            line::PORT
        );
        assert_eq!(
            explicit_endpoint("https://my-hub.example/").unwrap().port,
            line::PORT
        );
        assert!(explicit_endpoint("https://2001:db8::1").is_none());
        assert_eq!(explicit_endpoint("2001:db8::1").unwrap().port, line::PORT);
        let custom = explicit_endpoint("https://[2001:db8::1]:8443/").unwrap();
        assert_eq!((custom.host.as_str(), custom.port), ("2001:db8::1", 8443));
        assert_eq!(explicit_endpoint("localhost:14780").unwrap().port, 14780);
        for invalid in [
            "",
            "http://example.test",
            "https://user@example.test",
            "hub.test:0",
            "hub.test:65536",
            "hub.test/path",
            "hub.test?x",
            "https://[::1]junk",
            "example .test",
            "https://server.test#id",
            "-invalid.test",
            "bad..example",
            "hub.test:+3",
        ] {
            assert!(explicit_endpoint(invalid).is_none(), "{invalid:?}");
        }
    }

    #[test]
    fn existing_configuration_is_untouched_before_any_pairing_attempt() {
        /// A directory of this test's own, removed however the test ends.
        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let scratch = Scratch(std::env::temp_dir().join(format!(
            "ondaero-paired-fixture-{}-{nanos:x}",
            std::process::id()
        )));
        let dir = &scratch.0;
        std::fs::create_dir(dir).unwrap();
        let file = dir.join("hub.json");
        let original = b"fixture: previously saved pairing";
        std::fs::write(&file, original).unwrap();
        assert_eq!(
            join(dir, "not-used", Some("example.test:8443"), &|_| {}),
            Err(Problem::AlreadyPaired)
        );
        let new_hub = Hub {
            hosts: vec!["candidate.test".into()],
            ..Hub::default()
        };
        assert_eq!(
            new_hub.save_new(dir).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read(&file).unwrap(), original);
    }

    #[test]
    fn invalid_explicit_address_never_falls_back_to_lan() {
        let dir = std::env::temp_dir().join(format!("ondaero-no-pairing-{}", std::process::id()));
        assert_eq!(
            join(&dir, "not-used", Some("https://bad.test/path"), &|_| {}),
            Err(Problem::BadAddress)
        );
    }
}
