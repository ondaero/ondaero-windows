// SPDX-License-Identifier: GPL-3.0-or-later

//! Devices joining the hub (docs/protocol.md in ondaero-hub): this computer joins with a code (from another
//! device, an invite or an e-mail), or sets up a new hub with its setup code (onboarding-spec.md, H2); a code is
//! shown for another device to join with; and an owner's answer to a device that asks goes back to the hub.

use std::net::UdpSocket;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::secret;
use crate::cloud;
use crate::line::{self, Hub, Pin};
use crate::onboarding::FoundHub;

/// UDP port the hub answers "ONDAERO?" on.
pub const DISCOVERY_PORT: u16 = 47802;

static JOINING: Mutex<()> = Mutex::new(());

/// What went wrong joining, in words for the settings page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    BadAddress,
    AlreadyPaired,
    NotReached,
    WrongCode,
    TooManyTries,
    Denied,
    Expired,
    /// The hub has devices already: it is signed in to, not set up.
    AlreadySetUp,
    /// The hub sends no codes by e-mail (an older one, or no mail set up).
    NoEmail,
    /// Setting up: the e-mail is someone else's, or a field the hub refused.
    EmailTaken,
    BadField,
}

impl Problem {
    /// Short, and saying what to do next (onboarding-spec.md, C10).
    pub fn words(&self) -> &'static str {
        match self {
            Self::BadAddress => "Enter the hub\u{2019}s host or host:port",
            Self::AlreadyPaired => {
                "This computer already has a hub configuration; it was not changed"
            }
            Self::NotReached => "The hub did not answer. Check the address and try again",
            Self::WrongCode => "That code is wrong or has expired. Get a new one",
            Self::TooManyTries => "Too many wrong codes: wait a few minutes",
            Self::Denied => "The other device said no",
            Self::Expired => "Nobody answered in time. Try again with a new code",
            Self::AlreadySetUp => "This hub is already set up \u{2014} sign in instead",
            Self::NoEmail => {
                "This hub can\u{2019}t send codes by e-mail. Use a code from another device"
            }
            Self::EmailTaken => "Someone on this hub already has this e-mail",
            Self::BadField => "Check your name, e-mail and the hub name",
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
pub struct Endpoint {
    pub host: String,
    pub port: u16,
}

/// The hub typed on the Devices page: host, host:port, [IPv6]:port. The device line is TLS with the hub's own
/// pinned certificate on its own port, never a web server's, so `https://host` is taken as that host on the hub's
/// port (47801) too, not 443: a reverse proxy in front of the hub can't carry it.
pub fn explicit_endpoint(text: &str) -> Option<Endpoint> {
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

/// The hub at an address typed, as it says of itself (`/v1/info`), the certificate it showed noted.
pub fn look_at(endpoint: &Endpoint) -> Result<FoundHub, Problem> {
    let pin = Pin::new(None);
    let (status, info) = line::request(
        &endpoint.host,
        endpoint.port,
        &pin,
        "GET",
        "/v1/info",
        None,
        None,
        Duration::from_secs(5),
    )
    .map_err(|_| Problem::NotReached)?;
    let seen = pin.seen().ok_or(Problem::NotReached)?;
    if status != 200 || info["fingerprint"].as_str() != Some(seen.as_str()) {
        return Err(Problem::NotReached);
    }
    let mut hub = FoundHub::of(&endpoint.host, &info).ok_or(Problem::NotReached)?;
    // Reached at this port, whatever it says of itself.
    hub.port = endpoint.port;
    Ok(hub)
}

/// This computer joins `hub` (found, typed or from a link) with `code`, at the first of its addresses that answers.
pub fn join_found(
    dir: &Path,
    hub: &FoundHub,
    code: &str,
    check: &dyn Fn(&str),
) -> Result<Hub, Problem> {
    let _serial = JOINING.lock().map_err(|_| Problem::NotReached)?;
    if installed_pairing_exists(dir) {
        return Err(Problem::AlreadyPaired);
    }
    let expected = Some(hub.fingerprint.as_str()).filter(|fp| !fp.is_empty());
    let mut last = Problem::NotReached;
    for host in &hub.hosts {
        match join_at(dir, code, host, hub.port, expected, check) {
            Ok(joined) => return Ok(joined),
            Err(Problem::NotReached) => {}
            Err(problem) => last = problem,
        }
    }
    Err(last)
}

/// The certificate `host` shows, checked against `/v1/info` (and against `expected`, from a link, if given).
fn certificate(host: &str, port: u16, expected: Option<&str>) -> Result<String, Problem> {
    let pin = Pin::new(expected);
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
    Ok(fingerprint)
}

/// What this computer says of itself to a hub it joins.
fn this_device() -> Value {
    let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".into());
    json!({
        "name": name,
        "kind": "windows",
        "platform": "Windows",
        "app_version": env!("CARGO_PKG_VERSION"),
    })
}

fn join_at(
    dir: &Path,
    code: &str,
    host: &str,
    port: u16,
    expected: Option<&str>,
    check: &dyn Fn(&str),
) -> Result<Hub, Problem> {
    // The certificate seen first: the proof binds the code to it, so a hub in between learns nothing usable.
    let fingerprint = certificate(host, port, expected)?;
    let pin = Pin::new(Some(&fingerprint));
    // Looked at again before the hub is asked: refused only after a yes, the hub would keep a device nobody uses.
    if installed_pairing_exists(dir) {
        return Err(Problem::AlreadyPaired);
    }
    let mut body = this_device();
    body["proof"] = json!(line::proof(code, &fingerprint));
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
                return keep(
                    dir,
                    (host, port, &pin),
                    &fingerprint,
                    token,
                    said["server"]["name"].as_str(),
                    said["device"]["role"].as_str(),
                    said["device"]["id"].as_str(),
                );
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

/// A token the hub gave (joined or set up) checked on the same pinned line, then kept: `hub.json` and the protected
/// token. If it can't be kept here, this device takes itself off the hub again, so none is left there unused.
fn keep(
    dir: &Path,
    (host, port, pin): (&str, u16, &Arc<Pin>),
    fingerprint: &str,
    token: &str,
    name: Option<&str>,
    role: Option<&str>,
    device: Option<&str>,
) -> Result<Hub, Problem> {
    let hub = Hub {
        hosts: vec![host.to_owned()],
        port,
        fingerprint: fingerprint.to_owned(),
        name: name
            .filter(|name| !name.trim().is_empty())
            .unwrap_or("Ondaero Hub")
            .to_owned(),
        role: role.unwrap_or("member").to_owned(),
        ..Hub::default()
    };
    keep_hub(dir, hub, pin, token, device)
}

/// `hub` and its `token` checked on a line trusted as `pin`, then kept (as `keep` says).
fn keep_hub(
    dir: &Path,
    hub: Hub,
    pin: &Arc<Pin>,
    token: &str,
    device: Option<&str>,
) -> Result<Hub, Problem> {
    let host = hub.hosts.first().ok_or(Problem::NotReached)?.clone();
    let (host, port) = (host.as_str(), hub.port);
    let (verified, _) = line::request(
        host,
        port,
        pin,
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
    let withdraw = |problem: Problem| {
        if let Some(me) = device {
            let _ = line::request(
                host,
                port,
                pin,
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
    Ok(hub)
}

/// What a new hub is set up with (`POST /v1/setup`): the setup code, the owner's name and e-mail, the hub's name.
pub struct Setup<'a> {
    pub code: &'a str,
    pub owner: &'a str,
    pub email: &'a str,
    pub hub_name: &'a str,
}

/// A new hub set up from here (onboarding-spec.md, H2/C3): this computer becomes its first, owner device. A hub
/// without `/v1/setup` (older) is joined with the same code, its first, which it lets in at once.
pub fn setup(dir: &Path, hub: &FoundHub, asked: &Setup) -> Result<Hub, Problem> {
    let _serial = JOINING.lock().map_err(|_| Problem::NotReached)?;
    if installed_pairing_exists(dir) {
        return Err(Problem::AlreadyPaired);
    }
    let expected = Some(hub.fingerprint.as_str()).filter(|fp| !fp.is_empty());
    let mut last = Problem::NotReached;
    for host in &hub.hosts {
        match setup_at(dir, host, hub.port, expected, asked) {
            Ok(done) => return Ok(done),
            Err(Problem::NotReached) => {}
            Err(problem) => last = problem,
        }
    }
    Err(last)
}

fn setup_at(
    dir: &Path,
    host: &str,
    port: u16,
    expected: Option<&str>,
    asked: &Setup,
) -> Result<Hub, Problem> {
    let fingerprint = certificate(host, port, expected)?;
    let pin = Pin::new(Some(&fingerprint));
    let mut body = this_device();
    body["proof"] = json!(line::proof(asked.code, &fingerprint));
    body["owner_name"] = json!(asked.owner.trim());
    if !asked.email.trim().is_empty() {
        body["owner_email"] = json!(asked.email.trim().to_lowercase());
    }
    if !asked.hub_name.trim().is_empty() {
        body["hub_name"] = json!(asked.hub_name.trim());
    }
    let (status, said) = line::request(
        host,
        port,
        &pin,
        "POST",
        "/v1/setup",
        None,
        Some(&body),
        Duration::from_secs(10),
    )
    .map_err(|_| Problem::NotReached)?;
    match status {
        200 | 201 => {
            let token = said["token"].as_str().ok_or(Problem::NotReached)?;
            keep(
                dir,
                (host, port, &pin),
                &fingerprint,
                token,
                said["name"].as_str().or(said["server"]["name"].as_str()),
                said["role"].as_str().or(Some("owner")),
                said["device_id"].as_str().or(said["device"]["id"].as_str()),
            )
        }
        // An older hub: the first code joins it, and is let in at once.
        404 | 405 => join_at(dir, asked.code, host, port, Some(&fingerprint), &|_| {}),
        403 => Err(Problem::WrongCode),
        409 if said["error"] == "email_taken" => Err(Problem::EmailTaken),
        409 => Err(Problem::AlreadySetUp),
        400 => Err(Problem::BadField),
        429 => Err(Problem::TooManyTries),
        _ => Err(Problem::NotReached),
    }
}

/// A sign-in code asked for by e-mail (`POST /v1/email-code`): the hub answers alike whether or not the e-mail is
/// someone's.
pub fn email_code(hub: &FoundHub, email: &str) -> Result<(), Problem> {
    let expected = Some(hub.fingerprint.as_str()).filter(|fp| !fp.is_empty());
    let mut last = Problem::NotReached;
    for host in &hub.hosts {
        let pin = Pin::new(expected);
        let body = json!({"email": email.trim().to_lowercase(), "lang": crate::cloud::ui_lang()});
        match line::request(
            host,
            hub.port,
            &pin,
            "POST",
            "/v1/email-code",
            None,
            Some(&body),
            Duration::from_secs(10),
        ) {
            Ok((200..=299, _)) => return Ok(()),
            Ok((404 | 405, _)) => last = Problem::NoEmail,
            Ok((429, _)) => last = Problem::TooManyTries,
            _ => {}
        }
    }
    Err(last)
}

/// An Ondaero account's code mailed to `email`, to make it (`creating`) or to sign in, the cloud hub asked first what
/// it is (whether new accounts are made).
pub fn cloud_code(email: &str, creating: bool) -> Result<cloud::Info, cloud::Problem> {
    let at = cloud::endpoint();
    let info = cloud::info(&at)?;
    cloud::ask_code(&at, email, creating)?;
    Ok(info)
}

pub fn pc_start(dir: &Path, at: &cloud::Endpoint) -> Result<cloud::PcLogin, cloud::Problem> {
    if installed_pairing_exists(dir) {
        return Err(cloud::Problem::AlreadyPaired);
    }
    cloud::info(at)?;
    cloud::PcLogin::start(at, this_device())
}

pub fn pc_finish(
    dir: &Path,
    at: &cloud::Endpoint,
    login: &cloud::PcLogin,
) -> Result<Hub, cloud::Problem> {
    let _serial = JOINING.lock().map_err(|_| cloud::Problem::NotReached)?;
    if installed_pairing_exists(dir) {
        return Err(cloud::Problem::AlreadyPaired);
    }
    let (approved, email) = login.finish(at)?;
    let hub = at.hub(&approved.name, &approved.role, &email);
    keep_hub(
        dir,
        hub,
        &at.pin(),
        &approved.token,
        Some(&approved.device_id),
    )
    .map_err(|_| cloud::Problem::NotReached)
}

/// This computer signs in to the Ondaero account of `email` with its e-mailed `code` (`creating`: the account is made;
/// `recover`: without another device's yes). The first device of an account comes in at once; another waits for one of the account's devices,
/// `pending` told the number they show, until it answers, the request runs out or `stop` says nobody waits. Kept
/// as `keep` keeps a self-hosted hub's, its kind of TLS and the account with it; whether the account was made now.
pub fn cloud_sign_in(
    dir: &Path,
    email: &str,
    code: &str,
    creating: bool,
    recover: bool,
    pending: &dyn Fn(&cloud::Pending),
    stop: &dyn Fn() -> bool,
) -> Result<(Hub, bool), cloud::Problem> {
    let _serial = JOINING.lock().map_err(|_| cloud::Problem::NotReached)?;
    if installed_pairing_exists(dir) {
        return Err(cloud::Problem::AlreadyPaired);
    }
    let at = cloud::endpoint();
    let info = cloud::info(&at)?;
    // The account's zone, for its "today" and due times: where Windows' ICU can name it.
    let mut device = this_device();
    if let Some(zone) = super::zone::this_zone() {
        device["tz"] = json!(zone);
    }
    let approved =
        match cloud::sign_in(&at, &info.binding, email, code, &device, creating, recover)? {
            cloud::SignedIn::Approved(approved) => approved,
            cloud::SignedIn::Pending(asked) => {
                pending(&asked);
                cloud::wait(&at, &asked, Duration::from_secs(25), stop)?
            }
        };
    let hub = at.hub(&approved.name, &approved.role, &email.trim().to_lowercase());
    let device = Some(approved.device_id.as_str()).filter(|id| !id.is_empty());
    keep_hub(dir, hub, &at.pin(), &approved.token, device)
        .map(|hub| (hub, approved.created))
        .map_err(|problem| match problem {
            Problem::AlreadyPaired => cloud::Problem::AlreadyPaired,
            _ => cloud::Problem::NotReached,
        })
}

/// A fresh invite code (only an owner gets one) and how many seconds it holds; with the link a phone scans.
pub fn invite(dir: &Path, role: &str) -> Option<(String, String, u64)> {
    let hub = Hub::load(dir).filter(Hub::trusted)?;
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
        let link = if hub.cloud() {
            cloud_link(&said, &code, &hub.name)?
        } else {
            // A self-hosted hub's names the pinned certificate and where this computer reaches it.
            format!(
                "ondaero://join?v=2&c={}&fp={}&a={}&p={}&n={}",
                line::normal(&code),
                hub.fingerprint,
                crate::onboarding::escaped(host),
                hub.port,
                crate::onboarding::escaped(&hub.name)
            )
        };
        Some((code, link, said["expires_in"].as_u64().unwrap_or(600)))
    })
}

/// An account's invite link (docs/protocol.md): `ondaero://join?v=3&u=<its https address>&c=<code>&n=<name>`, the
/// hub's own `link` where it gives one, else made from its `url`; none without an address.
fn cloud_link(said: &Value, code: &str, name: &str) -> Option<String> {
    if let Some(link) = said["link"]
        .as_str()
        .filter(|link| link.starts_with("ondaero://join?v=3&"))
    {
        return Some(link.to_owned());
    }
    let url = said["url"].as_str().filter(|url| !url.is_empty())?;
    let name = said["name"].as_str().unwrap_or(name);
    Some(format!(
        "ondaero://join?v=3&u={}&c={}&n={}",
        crate::onboarding::escaped(url),
        line::normal(code),
        crate::onboarding::escaped(name)
    ))
}

/// The device `id` taken off the hub (this computer's own id: it leaves); whether the hub said so.
pub fn remove(dir: &Path, id: &str) -> bool {
    let Some(hub) = Hub::load(dir).filter(Hub::trusted) else {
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

/// An owner's answer to a device asking to join (`POST /v1/joins/{id}`): allowed or not, and with a yes whose it is
/// (a person's id, a new person's name, or neither: this person's). The hub's status and error code (`device_limit`); none
/// if it wasn't reached.
pub fn answer(
    dir: &Path,
    id: &str,
    allow: bool,
    person: Option<&str>,
    new_person: Option<&str>,
) -> Option<(u16, String)> {
    let hub = Hub::load(dir).filter(Hub::trusted)?;
    let token = secret::token(dir);
    let pin = hub.pin();
    let mut body = json!({"allow": allow});
    if allow {
        if let Some(person) = person {
            body["person_id"] = json!(person);
        } else if let Some(name) = new_person {
            body["new_person"] = json!(name);
        }
    }
    let path = format!("/v1/joins/{id}");
    hub.hosts.iter().find_map(|host| {
        line::request(
            host,
            hub.port,
            &pin,
            "POST",
            &path,
            Some(&token),
            Some(&body),
            Duration::from_secs(10),
        )
        .ok()
        .map(|(status, said)| {
            (
                status,
                said["error"]["code"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
    })
}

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
        let found = FoundHub {
            hosts: vec!["example.test".into()],
            port: 8443,
            ..FoundHub::default()
        };
        assert_eq!(
            join_found(dir, &found, "not-used", &|_| {}),
            Err(Problem::AlreadyPaired)
        );
        assert_eq!(
            setup(
                dir,
                &found,
                &Setup {
                    code: "not-used",
                    owner: "A",
                    email: "",
                    hub_name: "",
                }
            )
            .map(|_| ()),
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
    fn an_account_s_invite_link_names_its_https_address() {
        // The hub's own, as it gives it.
        let given = "ondaero://join?v=3&u=https%3A%2F%2Fhub.example.test&c=ABCDEFGHJKLM&n=Ondaero";
        let said = json!({"code": "ABCD-EFGH-JKLM", "expires_in": 600, "url": "https://hub.example.test",
                          "name": "Ondaero", "link": given});
        assert_eq!(
            cloud_link(&said, "ABCD-EFGH-JKLM", "Ondaero").as_deref(),
            Some(given)
        );
        // Made from its address where it gives none (or another kind).
        let said = json!({"code": "ABCD-EFGH-JKLM", "url": "https://hub.example.test", "name": "My hub",
                          "link": "ondaero://join?v=2&c=X"});
        assert_eq!(
            cloud_link(&said, "ABCD-EFGH-JKLM", "Ondaero").as_deref(),
            Some("ondaero://join?v=3&u=https%3A%2F%2Fhub.example.test&c=ABCDEFGHJKLM&n=My%20hub")
        );
        assert_eq!(
            cloud_link(
                &json!({"code": "ABCD-EFGH-JKLM"}),
                "ABCD-EFGH-JKLM",
                "Ondaero"
            ),
            None
        );
    }
}
