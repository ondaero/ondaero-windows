// SPDX-License-Identifier: GPL-3.0-or-later

//! An Ondaero account (welcome-v2-spec.md, card 2; cloud-hub-design.md §3, §8): the cloud hub's address, whether the
//! card signs in yet, and the hub's requests for signing in by e-mail (`/v1/info`, `/v1/email-code`,
//! `/v1/email-signin`, `/v1/joins/{id}`), as the hub's `src/http/v1.rs` answers them. Only the requests here:
//! win/joining.rs keeps what signing in gives, welcome.rs and win/onboarding.rs make its screens.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::line::{self, Hub, Pin, Trust};

/// Ondaero's cloud hub, on HTTPS's port.
pub const CLOUD_HUB: &str = "hub.ondaero.com";
pub const CLOUD_PORT: u16 = line::HTTPS_PORT;
/// Whether this build's "Ondaero account" card signs in (the `cloud` feature). Until it does, the card says "Soon"
/// and opens a screen that says so, unless `CLOUD_URL_ENV` names a hub to test with.
pub const CLOUD_READY: bool = cfg!(feature = "cloud");
/// Another cloud hub instead of `CLOUD_HUB`, for testing: `https://host[:port]`, or `http://127.0.0.1:port` (and
/// `localhost`, `[::1]`) for one on this computer.
pub const CLOUD_URL_ENV: &str = "ONDAERO_CLOUD_URL";

/// Where a cloud hub is, and how its line is trusted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    /// `Public` (https) or `Plain` (this computer only).
    pub trust: Trust,
}

impl Endpoint {
    fn pc_request(&self, body: &Value) -> Result<Value, Problem> {
        let (status, data) =
            self.ask("POST", "/v1/qr-signin", Some(body), Duration::from_secs(10))?;
        match status {
            200 => Ok(data),
            404 => Err(Problem::Expired),
            409 => Err(Problem::DeviceLimit),
            429 => Err(Problem::TooManyTries),
            _ => Err(Problem::NotReached),
        }
    }

    /// Ondaero's own.
    pub fn default_hub() -> Self {
        Self {
            host: CLOUD_HUB.into(),
            port: CLOUD_PORT,
            trust: Trust::Public,
        }
    }

    /// `https://host[:port]` (443 by default), or `http://` to this computer only (`127.0.0.1`, `localhost`,
    /// `[::1]`), with nothing after the address but a `/`. Anything else is refused: never a plain line to another
    /// computer, never a path, user or query.
    pub fn parse(url: &str) -> Option<Self> {
        let url = url.trim();
        let (scheme, rest) = url.split_once("://")?;
        let trust = if scheme.eq_ignore_ascii_case("https") {
            Trust::Public
        } else if scheme.eq_ignore_ascii_case("http") {
            Trust::Plain
        } else {
            return None;
        };
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        if rest.is_empty()
            || rest.contains(['/', '?', '#', '@', '%', '\\'])
            || rest.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return None;
        }
        let default = if trust == Trust::Public {
            CLOUD_PORT
        } else {
            80
        };
        let port_of = |text: &str| {
            (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
                .then(|| text.parse::<u16>().ok())
                .flatten()
                .filter(|port| *port != 0)
        };
        let (host, port) = if let Some(inner) = rest.strip_prefix('[') {
            let (ip, tail) = inner.split_once(']')?;
            ip.parse::<std::net::Ipv6Addr>().ok()?;
            let port = match tail {
                "" => default,
                tail => port_of(tail.strip_prefix(':')?)?,
            };
            (ip.to_owned(), port)
        } else {
            let (host, port) = match rest.rsplit_once(':') {
                Some((host, tail)) => (host, port_of(tail)?),
                None => (rest, default),
            };
            let dns_ok = host.len() <= 253
                && host.split('.').all(|part| {
                    !part.is_empty()
                        && part.len() <= 63
                        && !part.starts_with('-')
                        && !part.ends_with('-')
                        && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                });
            if !dns_ok {
                return None;
            }
            (host.to_ascii_lowercase(), port)
        };
        if trust == Trust::Plain && !line::loopback(&host) {
            return None;
        }
        Some(Self { host, port, trust })
    }

    /// Its origin, as the app reaches it: `https://host` (the port only if not 443), `http://host:port`.
    pub fn origin(&self) -> String {
        let scheme = if self.trust == Trust::Plain {
            "http"
        } else {
            "https"
        };
        let default = if self.trust == Trust::Plain {
            80
        } else {
            CLOUD_PORT
        };
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.port == default {
            format!("{scheme}://{host}")
        } else {
            format!("{scheme}://{host}:{}", self.port)
        }
    }

    pub fn pin(&self) -> Arc<Pin> {
        if self.trust == Trust::Plain {
            Pin::plain()
        } else {
            Pin::public()
        }
    }

    /// The hub configuration kept once signed in here.
    pub fn hub(&self, name: &str, role: &str, email: &str) -> Hub {
        Hub {
            hosts: vec![self.host.clone()],
            port: self.port,
            fingerprint: String::new(),
            name: if name.trim().is_empty() {
                "Ondaero".into()
            } else {
                name.to_owned()
            },
            role: if role.is_empty() {
                "owner".into()
            } else {
                role.to_owned()
            },
            tls: if self.trust == Trust::Plain {
                line::TLS_PLAIN.into()
            } else {
                line::TLS_PUBLIC.into()
            },
            email: email.to_owned(),
        }
    }

    /// One request to it.
    fn ask(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        wait: Duration,
    ) -> Result<(u16, Value), Problem> {
        self.ask_as(None, method, path, body, wait)
    }

    /// One request, with a device's `token` if given.
    fn ask_as(
        &self,
        token: Option<&str>,
        method: &str,
        path: &str,
        body: Option<&Value>,
        wait: Duration,
    ) -> Result<(u16, Value), Problem> {
        line::request(
            &self.host,
            self.port,
            &self.pin(),
            method,
            path,
            token,
            body,
            wait,
        )
        .map_err(|_| Problem::NotReached)
    }

    /// Where the account hub this computer is signed in to is (`hub.json`); none for a self-hosted one.
    pub fn of_hub(hub: &Hub) -> Option<Self> {
        let trust = match hub.trust()? {
            Trust::Pinned => return None,
            trust => trust,
        };
        Some(Self {
            host: hub.hosts.first()?.clone(),
            port: hub.port,
            trust,
        })
    }
}

/// The cloud hub to test with, from `CLOUD_URL_ENV`; none if it isn't set or isn't an address `Endpoint::parse`
/// takes.
pub fn overridden() -> Option<Endpoint> {
    std::env::var(CLOUD_URL_ENV)
        .ok()
        .and_then(|url| Endpoint::parse(&url))
}

/// The cloud hub an Ondaero account signs in at.
pub fn endpoint() -> Endpoint {
    overridden().unwrap_or_else(Endpoint::default_hub)
}

/// Whether the "Ondaero account" card signs in: in a `cloud` build, or with a hub to test with.
pub fn ready() -> bool {
    CLOUD_READY || overridden().is_some()
}

/// What went wrong signing in to an account, in words for the Welcome screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    NotReached,
    /// Not a cloud hub at that address.
    NotCloud,
    AlreadyPaired,
    WrongCode,
    /// Codes asked for too often (from here, or for this address).
    TooManyCodes,
    /// Wrong codes too often.
    TooManyTries,
    /// The hub sends no more codes for now.
    Busy,
    SignupClosed,
    /// Signing in with an address that has no account.
    NoAccount,
    /// Making an account with an address that has one.
    AccountExists,
    Disabled,
    DeviceLimit,
    Denied,
    Expired,
    /// Given up here (another sign-in began).
    Stopped,
}

impl Problem {
    pub fn words(self) -> &'static str {
        match self {
            Self::NotReached => {
                "Ondaero\u{2019}s cloud did not answer. Check the connection and try again"
            }
            Self::NotCloud => "That is not Ondaero\u{2019}s cloud",
            Self::AlreadyPaired => {
                "This computer already has a hub configuration; it was not changed"
            }
            Self::WrongCode => "That code is wrong or has expired. Ask for a new one",
            Self::TooManyCodes => "Too many codes asked for. Try again in an hour",
            Self::TooManyTries => "Too many wrong codes: wait a few minutes",
            Self::Busy => "Ondaero sends no more codes right now. Try again later",
            Self::SignupClosed => "Registration opens soon. For now only existing accounts sign in",
            Self::NoAccount => {
                "No Ondaero account has this e-mail. Check the address or create an account"
            }
            Self::AccountExists => "This e-mail already has an account. Sign in to it",
            Self::Disabled => "This account is disabled",
            Self::DeviceLimit => {
                "Your account has as many devices as it may. Remove one in Settings \u{2192} Account and devices on another"
            }
            Self::Denied => "Your other device said no",
            Self::Expired => "Nobody allowed it in time. Ask for a new code and try again",
            Self::Stopped => "Stopped",
        }
    }
}

/// What the cloud hub says of itself: its name, whether new accounts may be made, and what a code's proof is bound
/// to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    pub name: String,
    pub signup: bool,
    pub binding: String,
}

/// `/v1/info`: a cloud hub's (`"cloud": true`) or none. A code's proof is bound to its `url`, as given (the hub's
/// public address in its one spelling). Over HTTPS that must be the very origin this computer reached: a hub in
/// between that relays the code and names the real one is refused, so it never gets a proof usable there. A hub on
/// this computer without TLS (testing only) names its public `https://` address itself.
pub fn info(at: &Endpoint) -> Result<Info, Problem> {
    let (status, said) = at.ask("GET", "/v1/info", None, Duration::from_secs(10))?;
    if status != 200 || said["ondaero"].as_i64().is_none() {
        return Err(Problem::NotReached);
    }
    if said["cloud"] != true {
        return Err(Problem::NotCloud);
    }
    let binding = binding_of(at, &said)?;
    Ok(Info {
        name: said["name"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or("Ondaero")
            .to_owned(),
        signup: said["signup"] != false,
        binding,
    })
}

/// What a code's proof is bound to: `/v1/info`'s `url` as given; over HTTPS only if it is the origin reached.
fn binding_of(at: &Endpoint, said: &Value) -> Result<String, Problem> {
    let binding = said["url"]
        .as_str()
        .filter(|url| !url.is_empty())
        .ok_or(Problem::NotCloud)?;
    if at.trust == Trust::Public && binding != at.origin() {
        return Err(Problem::NotCloud);
    }
    Ok(binding.to_owned())
}

/// The `code` of an error answer (`{"error": {"code", "message"}}`), empty if it has none.
fn error_code(said: &Value) -> &str {
    said["error"]["code"].as_str().unwrap_or_default()
}

/// The language of Ondaero's words now (`en`, `ru`): the hub writes this account's e-mails in it.
pub fn ui_lang() -> &'static str {
    #[cfg(windows)]
    if crate::win::russian() {
        return "ru";
    }
    "en"
}

/// What the person came for, as the hub is told it: an older hub takes no notice.
fn intent(creating: bool) -> &'static str {
    if creating { "signup" } else { "signin" }
}

/// A code mailed to `email` (`/v1/email-code`), in the language of Ondaero's words, to make an account (`creating`)
/// or to sign in: the hub says at once if the address has one already, or has none.
pub fn ask_code(at: &Endpoint, email: &str, creating: bool) -> Result<(), Problem> {
    let body = json!({"email": email.trim().to_lowercase(), "lang": ui_lang(), "intent": intent(creating)});
    match at.ask(
        "POST",
        "/v1/email-code",
        Some(&body),
        Duration::from_secs(15),
    )? {
        (200..=299, _) => Ok(()),
        (403, said) if error_code(&said) == "signup_closed" => Err(Problem::SignupClosed),
        (404, said) if error_code(&said) == "no_account" => Err(Problem::NoAccount),
        (409, said) if error_code(&said) == "account_exists" => Err(Problem::AccountExists),
        (429, _) => Err(Problem::TooManyCodes),
        (503, _) => Err(Problem::Busy),
        _ => Err(Problem::NotReached),
    }
}

/// A device let in: its token, id and role, the account's, whether the account was made now, and the hub's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approved {
    pub token: String,
    pub device_id: String,
    pub role: String,
    pub person_id: String,
    pub created: bool,
    pub name: String,
}

impl Approved {
    fn of(said: &Value) -> Option<Self> {
        Some(Self {
            token: said["token"].as_str().filter(|t| !t.is_empty())?.to_owned(),
            device_id: said["device_id"]
                .as_str()
                .or(said["device"]["id"].as_str())
                .unwrap_or_default()
                .to_owned(),
            role: said["device"]["role"]
                .as_str()
                .unwrap_or("owner")
                .to_owned(),
            person_id: said["person_id"].as_str().unwrap_or_default().to_owned(),
            created: said["created"] == true,
            name: said["server"]["name"]
                .as_str()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or("Ondaero")
                .to_owned(),
        })
    }
}

/// An account with devices: one of them is to allow this one. The request's id, the number shown on both, for how
/// long it waits, and from when (ms since 1970) a new code lets this device in without them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub join: String,
    pub check: String,
    pub expires_in: u64,
    pub recover_after_ms: Option<i64>,
}

/// How signing in went: in at once, or waiting for another device of the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignedIn {
    Approved(Approved),
    Pending(Pending),
}

/// Held only by the login thread. In particular, never put the secret in the QR or the UI state.
pub struct PcLogin {
    id: String,
    secret: String,
    until: Instant,
    pub check: String,
}

impl PcLogin {
    pub fn start(at: &Endpoint, mut device: Value) -> Result<Self, Problem> {
        device["action"] = json!("start");
        let data = at.pc_request(&device)?;
        let field = |key: &str| data[key].as_str().unwrap_or_default().to_owned();
        let (id, secret, check) = (field("id"), field("secret"), field("check"));
        if id.len() != 32
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            || secret.len() != 43
            || check.len() != 6
            || !check.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(Problem::NotReached);
        }
        let ttl = data["expires_in"].as_u64().unwrap_or_default().min(180);
        Ok(Self {
            id,
            secret,
            check,
            until: Instant::now() + Duration::from_secs(ttl),
        })
    }
    pub fn link(&self) -> String {
        format!("ondaero://pc/v1/{}", self.id)
    }
    pub fn expired(&self) -> bool {
        Instant::now() >= self.until
    }
    fn request(&self, at: &Endpoint, action: &str) -> Result<Value, Problem> {
        if self.expired() {
            return Err(Problem::Expired);
        }
        at.pc_request(&json!({"action":action,"id":self.id,"secret":self.secret}))
    }
    pub fn cancel(&self, at: &Endpoint) {
        let _ = self.request(at, "cancel");
    }
    pub fn poll(&self, at: &Endpoint) -> Result<Option<String>, Problem> {
        let data = self.request(at, "poll")?;
        match data["status"].as_str() {
            Some("pending") => Ok(None),
            Some("ready") => data["account"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| Some(s.to_owned()))
                .ok_or(Problem::NotReached),
            Some("denied") => Err(Problem::Denied),
            _ => Err(Problem::NotReached),
        }
    }
    pub fn finish(&self, at: &Endpoint) -> Result<(Approved, String), Problem> {
        let data = self.request(at, "finish")?;
        if data["status"] != "approved" {
            return Err(Problem::Denied);
        }
        let approved = Approved::of(&data).ok_or(Problem::NotReached)?;
        Ok((
            approved,
            data["email"].as_str().unwrap_or_default().to_owned(),
        ))
    }
}

/// `/v1/email-signin` with the code's proof, bound to `binding` (`Info::binding`); `device` is what this computer
/// says of itself, `creating` makes the account, `recover` asks to come in without another device's yes (a day after
/// the first wait).
pub fn sign_in(
    at: &Endpoint,
    binding: &str,
    email: &str,
    code: &str,
    device: &Value,
    creating: bool,
    recover: bool,
) -> Result<SignedIn, Problem> {
    let mut body = device.clone();
    let pair = email.is_empty() && code.len() == 12 && !recover;
    if !pair {
        body["email"] = json!(email.trim().to_lowercase());
        body["intent"] = json!(intent(creating));
    }
    body["proof"] = json!(line::proof(code, binding));
    body["lang"] = json!(ui_lang());
    if recover {
        body["recover"] = json!(true);
    }
    let (status, said) = at.ask(
        "POST",
        if pair { "/v1/join" } else { "/v1/email-signin" },
        Some(&body),
        Duration::from_secs(15),
    )?;
    match status {
        200 if pair && said["status"] != "pending" => Err(Problem::NotReached),
        200 if said["status"] == "pending" => Ok(SignedIn::Pending(Pending {
            join: said["join"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or(Problem::NotReached)?
                .to_owned(),
            check: said["check"].as_str().unwrap_or_default().to_owned(),
            expires_in: said["expires_in"].as_u64().unwrap_or(300),
            recover_after_ms: said["recover_after_ms"].as_i64(),
        })),
        200 => Approved::of(&said)
            .map(SignedIn::Approved)
            .ok_or(Problem::NotReached),
        403 => Err(refused(&said)),
        404 if error_code(&said) == "no_account" => Err(Problem::NoAccount),
        409 if error_code(&said) == "account_exists" => Err(Problem::AccountExists),
        404 => Err(Problem::NotCloud),
        409 => Err(Problem::DeviceLimit),
        429 => Err(Problem::TooManyTries),
        _ => Err(Problem::NotReached),
    }
}

/// A 403's reason, by the error's `code`.
fn refused(said: &Value) -> Problem {
    match error_code(said) {
        "signup_closed" => Problem::SignupClosed,
        "account_disabled" => Problem::Disabled,
        _ => Problem::WrongCode,
    }
}

/// Waits for the account's other device to answer `pending` (`/v1/joins/{id}?wait=…`): let in, refused, or gone.
/// `poll` is how long one wait at the hub lasts; `stop` says between two that nobody waits for it any more.
pub fn wait(
    at: &Endpoint,
    pending: &Pending,
    poll: Duration,
    stop: &dyn Fn() -> bool,
) -> Result<Approved, Problem> {
    let until = Instant::now() + Duration::from_secs(pending.expires_in.max(1));
    let path = format!("/v1/joins/{}?wait={}", pending.join, poll.as_secs().max(1));
    loop {
        match at.ask("GET", &path, None, poll + Duration::from_secs(10)) {
            Ok((200, said)) if said["status"] == "approved" => {
                return Approved::of(&said).ok_or(Problem::NotReached);
            }
            Ok((200, said)) if said["status"] == "denied" => return Err(Problem::Denied),
            Ok((200, _)) => {}
            Ok((404 | 410, _)) => return Err(Problem::Expired),
            Ok((409, _)) => return Err(Problem::DeviceLimit),
            _ => std::thread::sleep(Duration::from_secs(2)),
        }
        if stop() {
            return Err(Problem::Stopped);
        }
        if Instant::now() > until {
            return Err(Problem::Expired);
        }
    }
}

/// What went wrong changing an account's e-mail or deleting it, in words for Settings → Devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountProblem {
    NotReached,
    /// The new address isn't one, or by now is someone else's.
    Email,
    /// The code from the e-mail is wrong or has expired.
    Code,
    /// Too many codes asked for (this address, or from here).
    TooMany,
    /// The code could not be sent, or the hub sends no more mail for now.
    MailFailed,
    /// The account has no e-mail to send a code to.
    NoEmail,
    /// The person has as many working API keys as they may.
    ManyKeys,
}

impl AccountProblem {
    pub fn words(self) -> &'static str {
        match self {
            Self::NotReached => "Ondaero\u{2019}s cloud did not answer. Try again",
            Self::Email => "Check the e-mail: it may be someone else\u{2019}s",
            Self::Code => "That code is wrong or has expired",
            Self::TooMany => "Too many codes asked for. Try again in an hour",
            Self::MailFailed => "The code could not be sent. Try again later",
            Self::NoEmail => "This account has no e-mail to send a code to",
            Self::ManyKeys => "You have the most keys allowed. Revoke one first",
        }
    }
}

/// An account's e-mail change as the hub answered: a code is on its way to the new address, or it is the account's
/// now (the address as the hub keeps it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmailChange {
    Pending,
    Changed(String),
}

/// `PATCH /api/v1/me` with the device's `token`: `{"email"}` to ask for a code at a new address, `{"email_code"}`
/// (as typed) to make it the account's. Errors by their `field` (`email`, `email_code`, `mail_rate_limit`,
/// `mail_failed`).
pub fn change_email(
    at: &Endpoint,
    token: &str,
    body: &Value,
) -> Result<EmailChange, AccountProblem> {
    let (status, said) = at
        .ask_as(
            Some(token),
            "PATCH",
            "/api/v1/me",
            Some(body),
            Duration::from_secs(15),
        )
        .map_err(|_| AccountProblem::NotReached)?;
    match status {
        200 if said["pending"] == "email" => Ok(EmailChange::Pending),
        200 => Ok(EmailChange::Changed(
            said["user"]["email"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        )),
        422 => Err(match said["error"]["field"].as_str().unwrap_or_default() {
            "email_code" => AccountProblem::Code,
            "mail_rate_limit" => AccountProblem::TooMany,
            "mail_failed" => AccountProblem::MailFailed,
            _ => AccountProblem::Email,
        }),
        429 => Err(AccountProblem::TooMany),
        _ => Err(AccountProblem::NotReached),
    }
}

/// A key for the API and MCP, as the hub lists it (never the key itself: that is shown once, when made).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiKey {
    pub id: String,
    pub name: String,
    pub write: bool,
    /// The device it was made on, and stops with.
    pub device: String,
    /// Its last day, `YYYY-MM-DD`; empty for a key with no end.
    pub until: String,
}

impl ApiKey {
    fn of(said: &Value) -> Option<Self> {
        let text = |key: &str| said[key].as_str().unwrap_or_default().to_owned();
        let id = text("id");
        (!id.is_empty() && said["revoked_at"].is_null()).then(|| Self {
            id,
            name: text("name"),
            write: said["scopes"]
                .as_array()
                .is_some_and(|scopes| scopes.iter().any(|scope| scope == "tasks:write")),
            device: text("device"),
            until: text("expires_at").chars().take(10).collect(),
        })
    }
}

/// `GET /api/v1/tokens`: the person's keys that were not revoked, newest first.
pub fn keys(at: &Endpoint, token: &str) -> Result<Vec<ApiKey>, AccountProblem> {
    let wait = Duration::from_secs(15);
    match at.ask_as(Some(token), "GET", "/api/v1/tokens", None, wait) {
        Ok((200, said)) => Ok(said["tokens"]
            .as_array()
            .map(|all| all.iter().rev().filter_map(ApiKey::of).collect())
            .unwrap_or_default()),
        _ => Err(AccountProblem::NotReached),
    }
}

/// `POST /api/v1/tokens`: a new key that works for `days` (none: with no end). The key itself, given this once.
pub fn create_key(
    at: &Endpoint,
    token: &str,
    name: &str,
    write: bool,
    days: Option<u32>,
) -> Result<String, AccountProblem> {
    let mut body = json!({
        "name": name,
        "scopes": if write { vec!["tasks:read", "tasks:write"] } else { vec!["tasks:read"] },
    });
    if let Some(days) = days {
        body["expires_in_days"] = json!(days);
    }
    let wait = Duration::from_secs(15);
    match at.ask_as(Some(token), "POST", "/api/v1/tokens", Some(&body), wait) {
        Ok((201, said)) => said["token"]
            .as_str()
            .map(str::to_owned)
            .ok_or(AccountProblem::NotReached),
        Ok((422, said)) if said["error"]["field"] == "tokens" => Err(AccountProblem::ManyKeys),
        _ => Err(AccountProblem::NotReached),
    }
}

/// `DELETE /api/v1/tokens/{id}`: the key stops working at once. One revoked elsewhere already is gone all the same.
pub fn revoke_key(at: &Endpoint, token: &str, id: &str) -> Result<(), AccountProblem> {
    let path = format!("/api/v1/tokens/{id}");
    match at.ask_as(Some(token), "DELETE", &path, None, Duration::from_secs(15)) {
        Ok((204 | 404, _)) => Ok(()),
        _ => Err(AccountProblem::NotReached),
    }
}

/// `POST /v1/account/delete-code`: a code to delete the account, mailed to its address.
pub fn delete_code(at: &Endpoint, token: &str) -> Result<(), AccountProblem> {
    let (status, said) = at
        .ask_as(
            Some(token),
            "POST",
            "/v1/account/delete-code",
            Some(&json!({})),
            Duration::from_secs(15),
        )
        .map_err(|_| AccountProblem::NotReached)?;
    match (status, error_code(&said)) {
        (200, _) => Ok(()),
        (_, "no_email") => Err(AccountProblem::NoEmail),
        (_, "rate_limited") | (429, _) => Err(AccountProblem::TooMany),
        (_, "mail_busy") | (503, _) => Err(AccountProblem::MailFailed),
        _ => Err(AccountProblem::NotReached),
    }
}

/// `POST /v1/account/delete` with the proof of the code typed, bound to the hub's `/v1/info` address (as a sign-in's
/// is): the account and everything only it had are gone.
pub fn delete_account(at: &Endpoint, token: &str, code: &str) -> Result<(), AccountProblem> {
    let binding = info(at).map_err(|_| AccountProblem::NotReached)?.binding;
    let body = json!({"proof": line::proof(code, &binding)});
    let (status, said) = at
        .ask_as(
            Some(token),
            "POST",
            "/v1/account/delete",
            Some(&body),
            Duration::from_secs(30),
        )
        .map_err(|_| AccountProblem::NotReached)?;
    match (status, error_code(&said)) {
        (200, _) => Ok(()),
        (403, _) => Err(AccountProblem::Code),
        (429, _) => Err(AccountProblem::TooMany),
        _ => Err(AccountProblem::NotReached),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Mutex;

    #[test]
    fn the_cloud_hub_is_ondaero_s_own_over_https() {
        let hub = Endpoint::default_hub();
        assert_eq!(
            (hub.host.as_str(), hub.port, hub.trust),
            ("hub.ondaero.com", 443, Trust::Public)
        );
        assert_eq!(hub.origin(), "https://hub.ondaero.com");
        // Shipped closed: the card says "Soon" unless a build or a test hub opens it.
        #[cfg(not(feature = "cloud"))]
        const {
            assert!(!CLOUD_READY)
        };
    }

    #[test]
    fn a_test_hub_is_https_anywhere_or_plain_on_this_computer_only() {
        let parsed = |url: &str| Endpoint::parse(url).map(|at| (at.host, at.port, at.trust));
        assert_eq!(
            parsed("https://hub.example.test"),
            Some(("hub.example.test".into(), 443, Trust::Public))
        );
        assert_eq!(
            parsed(" HTTPS://Hub.Example.Test:8443/ "),
            Some(("hub.example.test".into(), 8443, Trust::Public))
        );
        assert_eq!(
            parsed("http://127.0.0.1:47810"),
            Some(("127.0.0.1".into(), 47810, Trust::Plain))
        );
        assert_eq!(
            parsed("http://localhost:47810/"),
            Some(("localhost".into(), 47810, Trust::Plain))
        );
        assert_eq!(
            parsed("http://[::1]:47810"),
            Some(("::1".into(), 47810, Trust::Plain))
        );
        for refused in [
            "http://hub.example.test",
            "http://10.0.0.5:47810",
            "http://localhost.example.test:80",
            "http://[2001:db8::1]:80",
            "ftp://hub.example.test",
            "hub.example.test",
            "https://hub.example.test/v1",
            "https://user@hub.example.test",
            "https://hub.example.test?x=1",
            "https://hub.example.test:0",
            "https://hub.example.test:99999",
            "https://",
            "https://hub example.test",
        ] {
            assert_eq!(Endpoint::parse(refused), None, "{refused}");
        }
    }

    #[test]
    fn an_origin_names_the_port_only_when_it_isn_t_the_scheme_s() {
        let origin = |url: &str| Endpoint::parse(url).unwrap().origin();
        assert_eq!(
            origin("https://hub.example.test:443"),
            "https://hub.example.test"
        );
        assert_eq!(
            origin("https://hub.example.test:8443"),
            "https://hub.example.test:8443"
        );
        assert_eq!(origin("http://127.0.0.1:47810"), "http://127.0.0.1:47810");
        assert_eq!(origin("http://[::1]:47810"), "http://[::1]:47810");
    }

    #[test]
    fn the_hub_kept_says_its_kind_of_tls_and_the_account() {
        let hub = Endpoint::default_hub().hub("", "", "anna@example.test");
        assert_eq!(
            (
                hub.tls.as_str(),
                hub.name.as_str(),
                hub.role.as_str(),
                hub.port
            ),
            ("public", "Ondaero", "owner", 443)
        );
        assert!(hub.cloud() && hub.trusted());
        let local = Endpoint::parse("http://127.0.0.1:47810").unwrap().hub(
            "Test",
            "owner",
            "anna@example.test",
        );
        assert_eq!(local.tls, "plain");
        assert!(local.trusted());
    }

    /// A hub on this computer answering each request with the next of `answers` (status, body), noting what was
    /// asked: the request line and body.
    struct Fake {
        at: Endpoint,
        asked: Arc<Mutex<Vec<(String, Value)>>>,
        server: Option<std::thread::JoinHandle<()>>,
    }

    impl Fake {
        fn start(answers: Vec<(u16, Value)>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let asked = Arc::new(Mutex::new(Vec::new()));
            let noted = asked.clone();
            let server = std::thread::spawn(move || {
                for (status, body) in answers {
                    let (mut tcp, _) = listener.accept().unwrap();
                    let mut got = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let (head, length) = loop {
                        let read = tcp.read(&mut chunk).unwrap();
                        got.extend_from_slice(&chunk[..read]);
                        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&got[..at]).into_owned();
                            let length: usize = head
                                .lines()
                                .find_map(|line| {
                                    let (key, value) = line.split_once(':')?;
                                    key.eq_ignore_ascii_case("content-length")
                                        .then(|| value.trim().parse().ok())?
                                })
                                .unwrap_or(0);
                            got.drain(..at + 4);
                            break (head, length);
                        }
                    };
                    while got.len() < length {
                        let read = tcp.read(&mut chunk).unwrap();
                        got.extend_from_slice(&chunk[..read]);
                    }
                    let first = head.lines().next().unwrap_or_default().to_owned();
                    noted
                        .lock()
                        .unwrap()
                        .push((first, serde_json::from_slice(&got).unwrap_or(Value::Null)));
                    let (text, kind) = match &body {
                        Value::String(text) => (text.clone(), "text/plain"),
                        other => (other.to_string(), "application/json"),
                    };
                    let _ = write!(
                        tcp,
                        "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
                         Connection: close\r\n\r\n{text}",
                        text.len()
                    );
                }
            });
            Self {
                at: Endpoint::parse(&format!("http://127.0.0.1:{port}")).unwrap(),
                asked,
                server: Some(server),
            }
        }

        fn asked(mut self) -> Vec<(String, Value)> {
            self.server.take().unwrap().join().unwrap();
            self.asked.lock().unwrap().clone()
        }
    }

    const BINDING: &str = "https://hub.example.test";

    /// An error answer as the hub gives it.
    fn failure(code: &str) -> Value {
        json!({"error": {"code": code, "message": "words for people"}})
    }

    fn device() -> Value {
        json!({"name": "PC", "kind": "windows", "platform": "Windows", "app_version": "0"})
    }

    fn cloud_info() -> Value {
        json!({"ondaero": 1, "cloud": true, "signup": false, "name": "Ondaero", "url": "https://hub.example.test",
               "port": 47801, "fingerprint": "", "setup": false, "email_signin": true})
    }

    #[test]
    fn a_plain_test_hub_binds_codes_to_the_address_it_names() {
        let fake = Fake::start(vec![(200, cloud_info())]);
        let said = info(&fake.at).unwrap();
        assert_eq!(said.binding, BINDING);
        assert!(!said.signup);
        assert_eq!(fake.asked()[0].0, "GET /v1/info HTTP/1.1");
        // A self-hosted hub is no account's.
        let fake = Fake::start(vec![(200, json!({"ondaero": 1, "fingerprint": "ab"}))]);
        assert_eq!(info(&fake.at), Err(Problem::NotCloud));
        fake.asked();
    }

    #[test]
    fn a_public_hub_must_name_the_very_origin_reached() {
        let at = Endpoint::parse("https://hub.example.test:8443").unwrap();
        let said = |url: &str| json!({"url": url});
        assert_eq!(
            binding_of(&at, &said("https://hub.example.test:8443")).as_deref(),
            Ok("https://hub.example.test:8443")
        );
        // A hub in between naming the real one gets no proof bound to it.
        for other in [
            "https://hub.ondaero.com",
            "https://hub.example.test",
            "",
            "http://hub.example.test:8443",
        ] {
            assert_eq!(
                binding_of(&at, &said(other)),
                Err(Problem::NotCloud),
                "{other}"
            );
        }
        assert_eq!(binding_of(&at, &json!({})), Err(Problem::NotCloud));
        // On this computer (testing), the address it names, as given.
        let local = Endpoint::parse("http://127.0.0.1:47810").unwrap();
        assert_eq!(
            binding_of(&local, &said("https://hub.example.test")).as_deref(),
            Ok("https://hub.example.test")
        );
    }

    #[test]
    fn a_code_is_asked_for_and_the_hub_s_limits_are_told_apart() {
        let fake = Fake::start(vec![
            (202, json!({"status": "accepted"})),
            (403, failure("signup_closed")),
            (429, failure("rate_limited")),
            (503, failure("mail_busy")),
        ]);
        assert_eq!(ask_code(&fake.at, " Anna@Example.Test ", false), Ok(()));
        assert_eq!(
            ask_code(&fake.at, "new@example.test", false),
            Err(Problem::SignupClosed)
        );
        assert_eq!(
            ask_code(&fake.at, "anna@example.test", false),
            Err(Problem::TooManyCodes)
        );
        assert_eq!(
            ask_code(&fake.at, "anna@example.test", false),
            Err(Problem::Busy)
        );
        let asked = fake.asked();
        assert_eq!(asked[0].0, "POST /v1/email-code HTTP/1.1");
        assert_eq!(
            asked[0].1,
            json!({"email": "anna@example.test", "lang": ui_lang(), "intent": "signin"})
        );
    }

    #[test]
    fn making_an_account_and_signing_in_are_told_apart() {
        let fake = Fake::start(vec![
            (404, failure("no_account")),
            (409, failure("account_exists")),
            (404, failure("no_account")),
            (409, failure("account_exists")),
            (409, failure("device_limit")),
        ]);
        let mail = "anna@example.test";
        assert_eq!(ask_code(&fake.at, mail, false), Err(Problem::NoAccount));
        assert_eq!(ask_code(&fake.at, mail, true), Err(Problem::AccountExists));
        let enter = |creating| {
            sign_in(
                &fake.at,
                BINDING,
                mail,
                "123456",
                &device(),
                creating,
                false,
            )
        };
        assert_eq!(enter(false), Err(Problem::NoAccount));
        assert_eq!(enter(true), Err(Problem::AccountExists));
        assert_eq!(enter(false), Err(Problem::DeviceLimit));
        let said: Vec<_> = fake.asked().iter().map(|a| a.1["intent"].clone()).collect();
        assert_eq!(said, ["signin", "signup", "signin", "signup", "signin"]);
    }

    #[test]
    fn pc_login_shows_only_a_scan_id_and_keeps_the_secret_for_finish() {
        let id = "Q".repeat(32);
        let secret = "Z".repeat(43);
        let fake = Fake::start(vec![
            (
                200,
                json!({"id":id,"secret":secret,"check":"004500","expires_in":180}),
            ),
            (200, json!({"status":"pending"})),
            (
                200,
                json!({"status":"ready","account":"an***@example.test"}),
            ),
            (
                200,
                json!({"status":"approved","token":"tok","device_id":"d2","person_id":"p1","created":false,
          "email":"anna@example.test","device":{"id":"d2","role":"owner"},"server":{"name":"Ondaero","url":BINDING}}),
            ),
        ]);
        let login = PcLogin::start(&fake.at, device()).unwrap();
        assert_eq!(login.link(), format!("ondaero://pc/v1/{id}"));
        assert_eq!(login.poll(&fake.at), Ok(None));
        assert_eq!(
            login.poll(&fake.at).unwrap().as_deref(),
            Some("an***@example.test")
        );
        let (ok, email) = login.finish(&fake.at).unwrap();
        assert_eq!(
            (ok.token.as_str(), email.as_str()),
            ("tok", "anna@example.test")
        );
        let asked = fake.asked();
        assert_eq!(
            asked[3].1,
            json!({"action":"finish","id":id,"secret":secret})
        );
    }

    #[test]
    fn a_first_device_is_let_in_at_once_with_the_proof_of_its_code() {
        assert_immediate_email_sign_in(true);
    }

    #[test]
    fn an_existing_account_can_sign_in_by_email_without_a_device_challenge() {
        assert_immediate_email_sign_in(false);
    }

    fn assert_immediate_email_sign_in(created: bool) {
        let fake = Fake::start(vec![(
            200,
            json!({"status": "approved", "token": "tok", "device_id": "d1", "person_id": "p1", "created": created,
                   "device": {"id": "d1", "role": "owner"}, "server": {"name": "Ondaero", "url": BINDING}}),
        )]);
        let signed = sign_in(
            &fake.at,
            BINDING,
            "Anna@example.test",
            "123 456",
            &device(),
            false,
            false,
        )
        .unwrap();
        assert_eq!(
            signed,
            SignedIn::Approved(Approved {
                token: "tok".into(),
                device_id: "d1".into(),
                role: "owner".into(),
                person_id: "p1".into(),
                created,
                name: "Ondaero".into(),
            })
        );
        let asked = fake.asked();
        assert_eq!(asked[0].0, "POST /v1/email-signin HTTP/1.1");
        let body = &asked[0].1;
        assert_eq!(body["email"], "anna@example.test");
        assert_eq!(body["proof"], line::proof("123456", BINDING));
        assert_eq!(
            (body["kind"].as_str(), body.get("recover")),
            (Some("windows"), None)
        );
    }

    #[test]
    fn a_new_device_of_an_account_waits_for_a_yes_then_comes_in() {
        let fake = Fake::start(vec![
            (
                200,
                json!({"status": "pending", "join": "j1", "check": "042137", "expires_in": 300, "person_id": "p1",
                       "created": false, "recover_after_ms": 1_000}),
            ),
            (200, json!({"status": "pending"})),
            (
                200,
                json!({"status": "approved", "token": "tok", "device_id": "d2", "person_id": "p1", "created": false,
                       "device": {"id": "d2", "role": "owner"}, "server": {"name": "Ondaero", "url": BINDING}}),
            ),
        ]);
        let SignedIn::Pending(pending) = sign_in(
            &fake.at,
            BINDING,
            "anna@example.test",
            "123456",
            &device(),
            false,
            true,
        )
        .unwrap() else {
            panic!("not pending");
        };
        assert_eq!(
            pending,
            Pending {
                join: "j1".into(),
                check: "042137".into(),
                expires_in: 300,
                recover_after_ms: Some(1_000),
            }
        );
        let approved = wait(&fake.at, &pending, Duration::from_secs(1), &|| false).unwrap();
        assert_eq!(
            (approved.token.as_str(), approved.device_id.as_str()),
            ("tok", "d2")
        );
        let asked = fake.asked();
        assert_eq!(asked[0].1["recover"], true);
        assert_eq!(asked[1].0, "GET /v1/joins/j1?wait=1 HTTP/1.1");
    }

    #[test]
    fn a_wait_ends_with_a_no_or_when_the_request_is_gone() {
        let pending = Pending {
            join: "j1".into(),
            check: "000001".into(),
            expires_in: 300,
            recover_after_ms: None,
        };
        let fake = Fake::start(vec![(200, json!({"status": "denied"}))]);
        assert_eq!(
            wait(&fake.at, &pending, Duration::from_secs(1), &|| false),
            Err(Problem::Denied)
        );
        fake.asked();
        let fake = Fake::start(vec![(404, Value::String("no such request".into()))]);
        assert_eq!(
            wait(&fake.at, &pending, Duration::from_secs(1), &|| false),
            Err(Problem::Expired)
        );
        fake.asked();
    }

    #[test]
    fn the_hub_s_refusals_are_told_apart() {
        let fake = Fake::start(vec![
            (403, failure("wrong_code")),
            (403, failure("signup_closed")),
            (403, failure("account_disabled")),
            (409, failure("device_limit")),
            (429, failure("rate_limited")),
            (500, Value::Null),
        ]);
        for expected in [
            Problem::WrongCode,
            Problem::SignupClosed,
            Problem::Disabled,
            Problem::DeviceLimit,
            Problem::TooManyTries,
            Problem::NotReached,
        ] {
            assert_eq!(
                sign_in(
                    &fake.at,
                    BINDING,
                    "anna@example.test",
                    "123456",
                    &device(),
                    false,
                    false
                ),
                Err(expected)
            );
        }
        fake.asked();
    }

    #[test]
    fn a_hub_that_isn_t_there_is_not_reached() {
        // The near end of a connection: a port nobody listens on, and held, so that no other test is given it.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let held = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let port = held.local_addr().unwrap().port();
        let at = Endpoint::parse(&format!("http://127.0.0.1:{port}")).unwrap();
        assert_eq!(
            ask_code(&at, "anna@example.test", false),
            Err(Problem::NotReached)
        );
    }

    fn me(email: &str, pending: bool) -> Value {
        let mut me = json!({"user": {"id": "p1", "name": "Anna", "email": email},
                            "scopes": ["tasks:read", "tasks:write"], "spaces": [], "today": "2026-12-18"});
        if pending {
            me["pending"] = json!("email");
        }
        me
    }

    fn invalid(field: &str) -> Value {
        json!({"error": {"code": "invalid", "message": "words for people", "field": field}})
    }

    #[test]
    fn a_new_e_mail_is_the_account_s_once_its_code_is_typed() {
        let fake = Fake::start(vec![
            (200, me("anna@example.test", true)),
            (200, me("new@example.test", false)),
        ]);
        assert_eq!(
            change_email(&fake.at, "tok", &json!({"email": "new@example.test"})),
            Ok(EmailChange::Pending)
        );
        assert_eq!(
            change_email(&fake.at, "tok", &json!({"email_code": "123456"})),
            Ok(EmailChange::Changed("new@example.test".into()))
        );
        let asked = fake.asked();
        assert_eq!(asked[0].0, "PATCH /api/v1/me HTTP/1.1");
        assert_eq!(asked[1].1, json!({"email_code": "123456"}));
    }

    #[test]
    fn keys_are_listed_made_once_and_revoked() {
        let fake = Fake::start(vec![
            (
                200,
                json!({"tokens": [
                    {"id": "k1", "name": "Old", "scopes": ["tasks:read"], "revoked_at": "2026-12-01T10:00:00Z"},
                    {"id": "k2", "name": "Script", "scopes": ["tasks:read", "tasks:write"], "revoked_at": null,
                     "expires_at": "2027-03-18T10:00:00Z", "device": "PC"},
                    {"id": "k3", "name": "Assistant", "scopes": ["tasks:read"], "revoked_at": null,
                     "expires_at": null, "device": null},
                ]}),
            ),
            (201, json!({"id": "k4", "token": "odt_new"})),
            (201, json!({"id": "k5", "token": "odt_all"})),
            (422, invalid("tokens")),
            (204, Value::Null),
            (404, Value::Null),
            (500, Value::Null),
        ]);
        let listed = keys(&fake.at, "tok").unwrap();
        assert_eq!(
            listed.iter().map(|k| k.id.as_str()).collect::<Vec<_>>(),
            ["k3", "k2"]
        );
        assert!(listed[1].write && !listed[0].write);
        assert_eq!(
            (listed[1].device.as_str(), listed[1].until.as_str()),
            ("PC", "2027-03-18")
        );
        assert_eq!(
            create_key(&fake.at, "tok", "Script", false, Some(90)),
            Ok("odt_new".into())
        );
        assert_eq!(
            create_key(&fake.at, "tok", "All", true, None),
            Ok("odt_all".into())
        );
        assert_eq!(
            create_key(&fake.at, "tok", "More", true, None),
            Err(AccountProblem::ManyKeys)
        );
        assert_eq!(revoke_key(&fake.at, "tok", "k2"), Ok(()));
        assert_eq!(revoke_key(&fake.at, "tok", "k2"), Ok(()));
        assert_eq!(
            revoke_key(&fake.at, "tok", "k2"),
            Err(AccountProblem::NotReached)
        );
        let asked = fake.asked();
        assert_eq!(
            asked[1].1,
            json!({"name": "Script", "scopes": ["tasks:read"], "expires_in_days": 90})
        );
        assert_eq!(
            asked[2].1,
            json!({"name": "All", "scopes": ["tasks:read", "tasks:write"]})
        );
        assert_eq!(asked[4].0, "DELETE /api/v1/tokens/k2 HTTP/1.1");
    }

    /// Against a test hub: its address in `ONDAERO_TEST_CLOUD`, a test device's token beside it.
    #[test]
    #[ignore = "needs a test hub: ONDAERO_TEST_CLOUD and ONDAERO_TEST_TOKEN"]
    fn a_real_hub_makes_and_revokes_a_key() {
        let at = Endpoint::parse(&std::env::var("ONDAERO_TEST_CLOUD").unwrap()).unwrap();
        let token = std::env::var("ONDAERO_TEST_TOKEN").unwrap();
        let key = create_key(&at, &token, "Windows test", true, Some(30)).unwrap();
        assert!(key.starts_with("odt_"));
        let made = keys(&at, &token).unwrap().remove(0);
        assert_eq!((made.name.as_str(), made.write), ("Windows test", true));
        assert!(!made.device.is_empty() && made.until.len() == 10);
        revoke_key(&at, &token, &made.id).unwrap();
        assert!(keys(&at, &token).unwrap().iter().all(|k| k.id != made.id));
        assert!(keys(&at, &key).is_err());
    }

    #[test]
    fn a_new_e_mail_s_problems_go_by_their_field() {
        let fake = Fake::start(vec![
            (422, invalid("email")),
            (422, invalid("email_code")),
            (422, invalid("mail_rate_limit")),
            (422, invalid("mail_failed")),
            (500, Value::Null),
        ]);
        for expected in [
            AccountProblem::Email,
            AccountProblem::Code,
            AccountProblem::TooMany,
            AccountProblem::MailFailed,
            AccountProblem::NotReached,
        ] {
            assert_eq!(
                change_email(&fake.at, "tok", &json!({"email": "x@example.test"})),
                Err(expected)
            );
        }
        fake.asked();
    }

    #[test]
    fn an_account_is_deleted_with_the_proof_of_the_code_mailed_for_it() {
        let fake = Fake::start(vec![
            (200, json!({"sent": true, "expires_in": 600})),
            (200, cloud_info()),
            (200, json!({"deleted": true})),
        ]);
        assert_eq!(delete_code(&fake.at, "tok"), Ok(()));
        assert_eq!(delete_account(&fake.at, "tok", "123456"), Ok(()));
        let asked = fake.asked();
        assert_eq!(asked[0].0, "POST /v1/account/delete-code HTTP/1.1");
        assert_eq!(asked[0].1, json!({}));
        assert_eq!(asked[1].0, "GET /v1/info HTTP/1.1");
        assert_eq!(asked[2].0, "POST /v1/account/delete HTTP/1.1");
        // Bound to the address the hub names, as a sign-in's proof is.
        assert_eq!(asked[2].1, json!({"proof": line::proof("123456", BINDING)}));
    }

    #[test]
    fn deleting_an_account_s_problems_are_told_apart() {
        let fake = Fake::start(vec![
            (409, failure("no_email")),
            (429, failure("rate_limited")),
            (503, failure("mail_busy")),
            (200, cloud_info()),
            (403, failure("wrong_code")),
        ]);
        assert_eq!(delete_code(&fake.at, "tok"), Err(AccountProblem::NoEmail));
        assert_eq!(delete_code(&fake.at, "tok"), Err(AccountProblem::TooMany));
        assert_eq!(
            delete_code(&fake.at, "tok"),
            Err(AccountProblem::MailFailed)
        );
        assert_eq!(
            delete_account(&fake.at, "tok", "000000"),
            Err(AccountProblem::Code)
        );
        fake.asked();
    }

    #[test]
    fn an_account_s_hub_json_says_where_its_requests_go() {
        let cloud = Endpoint::default_hub().hub("", "", "anna@example.test");
        let at = Endpoint::of_hub(&cloud).unwrap();
        assert_eq!(at.origin(), "https://hub.ondaero.com");
        let pinned = Hub {
            hosts: vec!["hub.example.test".into()],
            port: 47801,
            fingerprint: "ab".repeat(32),
            ..Hub::default()
        };
        assert!(Endpoint::of_hub(&pinned).is_none());
    }
}
