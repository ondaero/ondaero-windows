// SPDX-License-Identifier: GPL-3.0-or-later

//! Onboarding (onboarding-spec.md, C1–C5): the steps from Welcome to a hub joined or set up, or to this device
//! alone; the fields typed on the way, and the rules for what each takes; the hubs found; and the
//! `ondaero://join` links a code comes in. Only sums here: welcome.rs makes its screens of it, win/welcome_window.rs
//! draws them and win/onboarding.rs talks to the hub.

use serde_json::Value;

/// The hub's TLS port, the default of an address typed or a link.
const PORT: u16 = 47801;

/// Digits in an Ondaero account's e-mailed code.
pub const ACCOUNT_CODE: usize = 6;

/// Where the onboarding stands: one decision per screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Three ways to start: only on this device, an Ondaero account, your own server.
    Welcome,
    /// The Ondaero account while the cloud isn't open: it is being prepared; this device or your own server meanwhile.
    Cloud,
    /// Your own server: connect to one already running, or install a new one.
    SelfHost,
    /// How a new hub is started (the three steps and the command), then on to finding it.
    NewHub,
    /// The hubs on this network, an address typed, or a link pasted.
    Find,
    /// A hub with no devices yet: its setup code, the owner's name and e-mail, the hub's name.
    Setup,
    /// A hub in use: how this device signs in.
    SignIn,
    /// The code from another device, or from an invite.
    Code,
    /// The e-mail a code goes to, and then the code from it (an Ondaero account's too, its six digits; while another
    /// device of the account is to allow this one, the number to compare).
    Email,
    EmailCode,
    PhoneQr,
    /// Connected; asked once whether this computer's tasks move to the hub.
    Done,
}

/// Which code the Code step takes: one shown on another device (approved there), or an invite (admitted at once).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CodeKind {
    #[default]
    Device,
    Invite,
}

/// A field typed in on the Welcome screens or the Devices page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Entry {
    Address,
    Link,
    SetupCode,
    OwnerName,
    OwnerEmail,
    HubName,
    Code,
    Email,
    EmailCode,
    ProfileName,
    ProfileEmail,
    InviteName,
    InviteEmail,
    /// The name of someone new whose device is let in.
    NewPerson,
    /// An Ondaero account's code from the e-mail: six digits.
    AccountCode,
    /// The code mailed to an account's new e-mail, and the one to delete the account: six digits too.
    NewEmailCode,
    DeleteCode,
    /// What a new API key is for.
    KeyName,
    /// A city looked for, for the world clocks (Settings → Calendar).
    City,
}

/// A button or card on the Welcome screens, or a button on the Devices page beyond the old ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Local,
    /// Welcome's "Ondaero account" card.
    Cloud,
    /// Welcome's "Your own server" card, and the Ondaero account screen's button to it.
    SelfHost,
    /// "Connect to my server": on to finding it.
    Join,
    /// "Install a new server": the guide.
    NewHub,
    CopyCommand,
    Guide,
    Next,
    Search,
    UseAddress,
    UseLink,
    Hub(usize),
    SetUp,
    WithDevice,
    ShowQr,
    AcceptQr,
    WithEmail,
    Invited,
    SignIn,
    SendEmail,
    EnterEmailCode,
    SignInEmail,
    Move,
    Keep,
    Finish,
    Back,
    /// Welcome opened from Settings → Devices left: back there.
    Cancel,
    /// The Advanced lines (the hubs' certificates) shown or hidden.
    Advanced,
    SaveProfile,
    InvitePerson,
    CreateInvite,
    CopyLink,
    Allow,
    Deny,
    /// An Ondaero account's e-mail step, for making an account and for signing in to one; and the pages a person
    /// making one agrees to.
    CreateAccount,
    HaveAccount,
    Terms,
    Privacy,
    /// An Ondaero account's device no other device let in: a new code lets it in without them (a day after the
    /// first wait).
    Recover,
    /// The code mailed to an account's new e-mail typed: the address is the account's.
    ConfirmEmail,
    /// The code from the e-mail typed: the account deleted.
    DeleteAccount,
    /// An account's API keys: the page about the API, a new key, it copied, and it put away.
    ApiGuide,
    /// Done on the site only: a copy of everything one has, and what connected assistants may do.
    MyData,
    Connected,
    CreateKey,
    CopyKey,
    KeyDone,
    /// The keys asked for again, when the hub did not answer.
    LoadKeys,
}

impl Entry {
    /// The longest a field's text gets, in characters (a code's dashes not counted: they are its own).
    fn most(self) -> usize {
        match self {
            Self::SetupCode | Self::Code => 12,
            Self::EmailCode => 8,
            Self::AccountCode | Self::NewEmailCode | Self::DeleteCode => ACCOUNT_CODE,
            Self::Address => 80,
            Self::Link => 1000,
            Self::OwnerEmail | Self::Email | Self::ProfileEmail | Self::InviteEmail => 254,
            Self::OwnerName
            | Self::HubName
            | Self::ProfileName
            | Self::InviteName
            | Self::NewPerson
            | Self::KeyName
            | Self::City => 40,
        }
    }

    /// The button Enter presses in this field: the one its step goes on with (none where the field is one of
    /// several the button needs, but the last).
    pub fn submit(self) -> Option<Act> {
        Some(match self {
            Self::Address => Act::UseAddress,
            Self::Link => Act::UseLink,
            Self::HubName => Act::SetUp,
            Self::Code => Act::SignIn,
            Self::Email => Act::SendEmail,
            Self::EmailCode | Self::AccountCode => Act::SignInEmail,
            Self::ProfileEmail => Act::SaveProfile,
            Self::NewEmailCode => Act::ConfirmEmail,
            Self::DeleteCode => Act::DeleteAccount,
            Self::KeyName => Act::CreateKey,
            Self::SetupCode
            | Self::OwnerName
            | Self::OwnerEmail
            | Self::ProfileName
            | Self::InviteName
            | Self::InviteEmail
            | Self::NewPerson
            | Self::City => return None,
        })
    }

    fn is_code(self) -> bool {
        matches!(self, Self::SetupCode | Self::Code | Self::EmailCode)
    }

    fn is_email(self) -> bool {
        matches!(
            self,
            Self::OwnerEmail | Self::Email | Self::ProfileEmail | Self::InviteEmail
        )
    }

    /// `c` typed into `text`, if this field takes it: a code takes letters and digits (upper case, shown in groups
    /// of four as the hub shows it), an address what a host has, an e-mail or link no spaces, a name any letter.
    pub fn type_char(self, text: &mut String, c: char) {
        if c.is_control() {
            return;
        }
        // An account's code: digits alone, as the e-mail shows them.
        if matches!(
            self,
            Self::AccountCode | Self::NewEmailCode | Self::DeleteCode
        ) {
            if c.is_ascii_digit() && text.len() < self.most() {
                text.push(c);
            }
            return;
        }
        if self.is_code() {
            if !c.is_ascii_alphanumeric() {
                return;
            }
            let mut plain: String = text.chars().filter(char::is_ascii_alphanumeric).collect();
            if plain.len() >= self.most() {
                return;
            }
            plain.push(c.to_ascii_uppercase());
            *text = grouped(&plain);
            return;
        }
        if text.chars().count() >= self.most() {
            return;
        }
        let takes = match self {
            Self::Address => c.is_ascii_alphanumeric() || ".:-[]/".contains(c),
            Self::Link => !c.is_whitespace(),
            _ if self.is_email() => !c.is_whitespace(),
            _ => true,
        };
        if takes {
            text.push(c);
        }
    }

    /// Text pasted: a code field given a whole `ondaero://join` link takes its code (the link is returned, for its
    /// hub); anything else is typed in letter by letter.
    pub fn paste(self, text: &mut String, pasted: &str) -> Option<JoinLink> {
        if self == Self::Code
            && let Some(query) = pasted.trim().strip_prefix("ondaero://join?")
            && query.split('&').any(|p| p == "v=3")
        {
            let get = |k: &str| {
                query
                    .split('&')
                    .find_map(|p| p.strip_prefix(k).map(unescaped))
            };
            if get("u=").as_deref() == Some(crate::cloud::endpoint().origin().as_str())
                && let Some(code) = get("c=")
                && plain_code(&code).len() == 12
            {
                *text = grouped(&plain_code(&code));
            } else {
                text.clear();
            }
            return None;
        }
        if self == Self::Code && plain_code(pasted).len() == 12 {
            text.clear();
        }
        if self == Self::Code
            && let Some(link) = parse_link(pasted)
        {
            *text = grouped(&link.code);
            return Some(link);
        }
        // A complete code replaces a partial or rejected one, even when pasted with separators.
        if matches!(self, Self::EmailCode | Self::AccountCode) {
            let clean = plain_code(pasted);
            if clean.len() == self.most()
                && (self != Self::AccountCode || clean.bytes().all(|c| c.is_ascii_digit()))
            {
                text.clear();
            }
        }
        for c in pasted.trim().chars() {
            self.type_char(text, c);
        }
        None
    }
}

/// A code in groups of four: "ABCD-EFGH-JKLM".
fn grouped(plain: &str) -> String {
    plain
        .as_bytes()
        .chunks(4)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect::<Vec<_>>()
        .join("-")
}

/// A code's letters and digits alone, upper case.
pub fn plain_code(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// An e-mail as the hub takes it: one `@`, something before it, a dot in the domain, no spaces.
pub fn email_ok(email: &str) -> bool {
    let email = email.trim();
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !email.chars().any(char::is_whitespace)
}

/// A name as the hub takes it: trimmed, 1 to 40 letters.
pub fn name_ok(name: &str) -> bool {
    let count = name.trim().chars().count();
    (1..=40).contains(&count)
}

/// A hub that answered on this network (or at an address): its name, where it is, and what it says of itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundHub {
    pub name: String,
    pub hosts: Vec<String>,
    pub port: u16,
    /// The certificate it showed; empty until it is asked (a hub only typed or linked).
    pub fingerprint: String,
    /// No devices yet: it needs setting up.
    pub setup: bool,
    /// Its mail is set up, so a code can come by e-mail.
    pub email_signin: bool,
    /// An Ondaero account's hub (a cloud hub): signed in to by e-mail, its certificate a public one.
    pub cloud: bool,
}

impl FoundHub {
    /// A hub at `host` from its announcement (the UDP answer or `/v1/info`); none if it isn't Ondaero's.
    pub fn of(host: &str, said: &Value) -> Option<Self> {
        if !said["ondaero"].is_number() {
            return None;
        }
        Some(Self {
            name: said["name"]
                .as_str()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or("Ondaero Hub")
                .to_owned(),
            hosts: vec![host.to_owned()],
            port: said["port"]
                .as_u64()
                .and_then(|port| u16::try_from(port).ok())
                .filter(|port| *port != 0)
                .unwrap_or(PORT),
            fingerprint: said["fingerprint"].as_str().unwrap_or_default().to_owned(),
            setup: said["setup"].as_bool() == Some(true),
            email_signin: said["email_signin"].as_bool() == Some(true),
            cloud: said["cloud"] == true,
        })
    }

    /// The cloud hub an Ondaero account signs in at (`cloud::endpoint`): no fingerprint to pin, e-mail sign-in.
    pub fn cloud() -> Self {
        let at = crate::cloud::endpoint();
        Self {
            name: "Ondaero account".into(),
            hosts: vec![at.host],
            port: at.port,
            fingerprint: String::new(),
            setup: false,
            email_signin: true,
            cloud: true,
        }
    }

    /// Where it is, as shown: the host, with the port only if it isn't the usual one (a cloud hub's: HTTPS's).
    pub fn address(&self) -> String {
        let host = self.hosts.first().map_or("", String::as_str);
        let host = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.to_owned()
        };
        let usual = if self.cloud {
            crate::cloud::CLOUD_PORT
        } else {
            PORT
        };
        if self.port == usual {
            host
        } else {
            format!("{host}:{}", self.port)
        }
    }
}

/// An `ondaero://join` link (docs/protocol.md): the code, the certificate, the hub's addresses, port and name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinLink {
    pub code: String,
    pub fingerprint: String,
    pub hosts: Vec<String>,
    pub port: u16,
    pub name: String,
}

impl JoinLink {
    /// The hub it names.
    pub fn hub(&self) -> FoundHub {
        FoundHub {
            name: if self.name.trim().is_empty() {
                "Ondaero Hub".into()
            } else {
                self.name.clone()
            },
            hosts: self.hosts.clone(),
            port: self.port,
            fingerprint: self.fingerprint.clone(),
            setup: false,
            email_signin: false,
            cloud: false,
        }
    }
}

/// `%41` and `+` as their letters.
fn unescaped(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        i += 3;
                        continue;
                    }
                    None => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// An `ondaero://join?v=2&c=…&fp=…&a=…&p=…&n=…` link pasted or typed; none if it isn't one, or its code isn't 12
/// letters and digits, or it names no address.
pub fn parse_link(text: &str) -> Option<JoinLink> {
    let text = text.trim();
    let (scheme, rest) = text.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("ondaero") {
        return None;
    }
    let (what, query) = rest.split_once('?')?;
    if !what.trim_end_matches('/').eq_ignore_ascii_case("join") {
        return None;
    }
    let mut link = JoinLink {
        code: String::new(),
        fingerprint: String::new(),
        hosts: Vec::new(),
        port: PORT,
        name: String::new(),
    };
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = unescaped(value);
        match key {
            "c" => link.code = plain_code(&value),
            "fp" => link.fingerprint = value.trim().to_ascii_lowercase(),
            "a" => {
                link.hosts = value
                    .split(',')
                    .map(str::trim)
                    .filter(|host| !host.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            "p" => link.port = value.trim().parse().ok().filter(|port| *port != 0)?,
            "n" => link.name = value.trim().to_owned(),
            _ => {}
        }
    }
    let fingerprint_ok = link.fingerprint.is_empty()
        || (link.fingerprint.len() == 64
            && link.fingerprint.bytes().all(|b| b.is_ascii_hexdigit()));
    (link.code.len() == 12 && !link.hosts.is_empty() && fingerprint_ok).then_some(link)
}

/// `text` as a link's value: letters, digits and `-_.~` as they are, the rest `%XX`.
pub fn escaped(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// An invite link with `hosts` (where this device reaches the hub) in it where the hub left its addresses out.
pub fn link_with_hosts(link: &str, hosts: &[String]) -> String {
    let Some((head, query)) = link.split_once('?') else {
        return link.to_owned();
    };
    let listed = hosts
        .iter()
        .map(|host| escaped(host))
        .collect::<Vec<_>>()
        .join(",");
    let mut has = false;
    let mut pairs: Vec<String> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| match pair.split_once('=').unwrap_or((pair, "")) {
            ("a", value) => {
                has = true;
                if value.is_empty() {
                    format!("a={listed}")
                } else {
                    pair.to_owned()
                }
            }
            _ => pair.to_owned(),
        })
        .collect();
    if !has {
        pairs.push(format!("a={listed}"));
    }
    format!("{head}?{}", pairs.join("&"))
}

/// A fingerprint as the Advanced line shows it: in groups of four, so two can be compared by eye.
pub fn fingerprint_words(fingerprint: &str) -> String {
    fingerprint
        .as_bytes()
        .chunks(4)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A six-digit number to compare, as "123 456".
pub fn check_words(check: &str) -> String {
    let at = check.len().min(3);
    if check.is_char_boundary(at) {
        format!("{} {}", &check[..at], &check[at..])
    } else {
        check.to_owned()
    }
}

/// The onboarding as it stands: its step (none while it isn't shown), the way back, the hubs found, the hub chosen
/// and how signing in goes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Flow {
    pub step: Option<Step>,
    back: Vec<Step>,
    pub found: Vec<FoundHub>,
    pub searching: bool,
    /// The hub chosen (found, typed or linked).
    pub hub: Option<FoundHub>,
    pub code_kind: CodeKind,
    /// Talking to the hub now: the buttons wait.
    pub busy: bool,
    /// How it goes, in words ("Signing in…", "Copied").
    pub status: Option<String>,
    /// What went wrong, in words, and the field it is about (said under it); none: the step's as a whole.
    pub error: Option<String>,
    pub error_at: Option<Entry>,
    /// The six digits the other device shows while this one waits to be allowed there.
    pub check: Option<String>,
    /// The Advanced lines (the hubs' certificates) shown.
    pub advanced: bool,
    /// Opened from Settings → Devices: Welcome leads back there.
    pub from_settings: bool,
    /// At Done: the hub's name, and how many of this computer's tasks are asked about (none once answered).
    pub joined: String,
    pub moving: Option<usize>,
    /// Whether the "Ondaero account" card signs in (`cloud::ready`), as it was when Welcome opened.
    pub cloud_ready: bool,
    /// An Ondaero account: no new accounts are made yet (`/v1/info`'s `signup`); only existing ones sign in.
    pub signup_closed: bool,
    /// An Ondaero account is being made, not signed in to: the hub is told which (`intent`), so a mistyped address
    /// neither makes a second account nor waits for a letter.
    pub creating: bool,
    /// An Ondaero account's device no other device let in: from when a new code lets it in without them (ms since
    /// 1970), whether that time has come (the way to it shown), and whether the next sign-in asks for it.
    pub recover_after_ms: Option<i64>,
    pub recover_at: Option<String>,
    pub recover_open: bool,
    pub recovering: bool,
    /// Which sign-in is going on: a thread still waiting for an earlier one says nothing once this changed.
    pub attempt: u32,
    // Only public display state. The PC secret never leaves the login worker.
    pub qr_generation: u64,
    pub qr_rows: Vec<String>,
    pub qr_account: Option<String>,
}

impl Flow {
    /// Welcome, from the start.
    pub fn open(&mut self) {
        *self = Self {
            step: Some(Step::Welcome),
            cloud_ready: crate::cloud::ready(),
            ..Self::default()
        };
    }

    /// Not shown any more.
    pub fn close(&mut self) {
        *self = Self::default();
    }

    /// Welcome, from Settings → Devices: its way back leads there.
    pub fn open_from_settings(&mut self) {
        self.open();
        self.from_settings = true;
    }

    /// Nothing said any more: no progress, no problem, no number to compare.
    fn quiet(&mut self) {
        self.qr_generation = 0;
        self.qr_rows.clear();
        self.qr_account = None;
        self.status = None;
        self.error = None;
        self.error_at = None;
        self.check = None;
    }

    /// On to `step`, the way back remembered.
    pub fn go(&mut self, step: Step) {
        if let Some(now) = self.step
            && now != step
        {
            self.back.push(now);
        }
        self.step = Some(step);
        self.quiet();
    }

    /// One step back (none while the hub is being asked); Welcome is the first.
    pub fn back(&mut self) {
        if self.busy {
            return;
        }
        if self.step == Some(Step::Email) && self.recovering {
            self.recovering = false;
            self.quiet();
            return;
        }
        if self.step == Some(Step::Email) && self.creating {
            self.creating(false);
            return;
        }
        if let Some(step) = self.back.pop() {
            self.step = Some(step);
            self.quiet();
        }
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty() && self.step != Some(Step::Done)
    }

    /// The hub picked: a new one is set up, one in use is signed in to.
    pub fn choose(&mut self, hub: FoundHub) -> Step {
        let step = if hub.setup { Step::Setup } else { Step::SignIn };
        self.hub = Some(hub);
        self.go(step);
        step
    }

    /// The Ondaero account once the cloud is open: straight to a code by e-mail from the cloud hub, with no hub to
    /// find, type or compare (its certificate is a public one, checked against the system's roots, not pinned).
    pub fn cloud(&mut self) {
        self.hub = Some(FoundHub::cloud());
        self.creating = false;
        self.recovering = false;
        self.recover_after_ms = None;
        self.recover_at = None;
        self.recover_open = false;
        self.go(Step::Email);
    }

    /// The account's e-mail step, to make an account (`creating`) or to sign in to one; the e-mail typed stays.
    pub fn creating(&mut self, creating: bool) {
        self.creating = creating;
        self.quiet();
    }

    /// Whether the hub chosen is an Ondaero account's.
    pub fn is_cloud(&self) -> bool {
        self.hub.as_ref().is_some_and(|hub| hub.cloud)
    }

    /// A new sign-in begins (a code sent, or used): one still waiting from before says nothing any more.
    pub fn next_attempt(&mut self) -> u32 {
        self.attempt = self.attempt.wrapping_add(1);
        self.attempt
    }

    /// An account's other device is to allow this one: it shows `check`. From `recover_after_ms` (at `now_ms`), a new
    /// code may let this device in without it.
    pub fn pending(&mut self, check: &str, recover_after_ms: Option<i64>, now_ms: i64) {
        self.confirm(check);
        self.recover_after_ms = recover_after_ms;
        self.recover_open = recover_after_ms.is_some_and(|after| now_ms >= after);
    }

    /// Signing in without the other devices: the next code asks for it. The wait so far is over.
    pub fn recover(&mut self) {
        self.next_attempt();
        self.recovering = true;
        self.busy = false;
        self.quiet();
    }

    /// The code step, for a code from another device or an invite.
    pub fn code(&mut self, kind: CodeKind) {
        self.code_kind = kind;
        self.go(Step::Code);
    }

    /// Joined `name`: Done, with the question about `local_tasks` if there are any. No way back from here.
    pub fn joined(&mut self, name: &str, local_tasks: usize) {
        self.step = Some(Step::Done);
        self.back.clear();
        self.busy = false;
        self.quiet();
        self.joined = name.to_owned();
        self.moving = (local_tasks > 0).then_some(local_tasks);
    }

    /// Asking the hub: the buttons wait, the words say what is happening.
    pub fn wait(&mut self, words: &str) {
        self.busy = true;
        self.quiet();
        self.status = Some(words.to_owned());
    }

    /// The other device is to allow this one: it shows `check`.
    pub fn confirm(&mut self, check: &str) {
        self.check = Some(check.to_owned());
    }

    /// Something said in passing ("Copied"), a problem said before gone.
    pub fn say(&mut self, words: &str) {
        self.quiet();
        self.status = Some(words.to_owned());
    }

    /// The hub answered with a problem, or what was typed won't do: the step's as a whole.
    pub fn failed(&mut self, words: &str) {
        self.busy = false;
        self.quiet();
        self.error = Some(words.to_owned());
    }

    /// A problem with what is typed in `entry`: said under it.
    pub fn failed_at(&mut self, entry: Entry, words: &str) {
        self.failed(words);
        self.error_at = Some(entry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cloud_device_link_only_accepts_our_origin() {
        let mut code = String::new();
        let url = escaped(&crate::cloud::endpoint().origin());
        Entry::Code.paste(
            &mut code,
            &format!("ondaero://join?v=3&u={url}&c=ABCDEFGHJKLM"),
        );
        assert_eq!(plain_code(&code), "ABCDEFGHJKLM");
        Entry::Code.paste(
            &mut code,
            "ondaero://join?v=3&u=https%3A%2F%2Fother.test&c=ABCDEFGHJKLM",
        );
        assert!(code.is_empty());
    }

    const FP: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn a_join_link_gives_its_code_hub_and_certificate() {
        let link = parse_link(&format!(
            "ondaero://join?v=2&c=ABCDEFGHJKLM&fp={FP}&a=hub.example.test,other.example.test&p=8443&n=Home%20Hub"
        ))
        .unwrap();
        assert_eq!(link.code, "ABCDEFGHJKLM");
        assert_eq!(link.fingerprint, FP);
        assert_eq!(link.hosts, ["hub.example.test", "other.example.test"]);
        assert_eq!(link.port, 8443);
        assert_eq!(link.name, "Home Hub");
        let hub = link.hub();
        assert_eq!(hub.address(), "hub.example.test:8443");
        assert!(!hub.setup);
        // Dashes in the code, the default port, a name with a plus.
        let link = parse_link(" ondaero://join?c=abcd-efgh-jklm&a=hub.test&n=Our+hub ").unwrap();
        assert_eq!(
            (link.code.as_str(), link.port, link.name.as_str()),
            ("ABCDEFGHJKLM", 47801, "Our hub")
        );
        assert!(link.fingerprint.is_empty());
    }

    #[test]
    fn an_invite_link_without_addresses_gets_this_device_s() {
        let hosts = vec!["hub.example.test".to_owned(), "2001:db8::1".to_owned()];
        let filled = link_with_hosts(
            "ondaero://join?v=2&c=ABCDEFGHJKLM&a=&p=47801&n=Home",
            &hosts,
        );
        assert_eq!(
            filled,
            "ondaero://join?v=2&c=ABCDEFGHJKLM&a=hub.example.test,2001%3Adb8%3A%3A1&p=47801&n=Home"
        );
        let link = parse_link(&filled).unwrap();
        assert_eq!(link.hosts, hosts);
        // Missing altogether, or already there.
        assert!(
            link_with_hosts("ondaero://join?c=ABCDEFGHJKLM", &hosts)
                .ends_with("&a=hub.example.test,2001%3Adb8%3A%3A1")
        );
        let kept = "ondaero://join?c=ABCDEFGHJKLM&a=other.test";
        assert_eq!(link_with_hosts(kept, &hosts), kept);
    }

    #[test]
    fn what_is_not_a_join_link_is_refused() {
        for text in [
            "",
            "ABCD-EFGH-JKLM",
            "https://join?c=ABCDEFGHJKLM&a=hub.test",
            "ondaero://pair?c=ABCDEFGHJKLM&a=hub.test",
            "ondaero://join?c=ABCDEFGH&a=hub.test",
            "ondaero://join?c=ABCDEFGHJKLM",
            "ondaero://join?c=ABCDEFGHJKLM&a=hub.test&p=0",
            "ondaero://join?c=ABCDEFGHJKLM&a=hub.test&p=99999",
            "ondaero://join?c=ABCDEFGHJKLM&a=hub.test&fp=nothex",
            "ondaero://join?c=ABCDEFGHJKLM&a=hub.test&n=%",
        ] {
            let parsed = parse_link(text);
            if text.ends_with("n=%") {
                // A stray % is kept as it is: the link still holds.
                assert!(parsed.is_some());
            } else {
                assert!(parsed.is_none(), "{text:?}");
            }
        }
    }

    #[test]
    fn fields_take_only_what_they_hold() {
        let mut code = String::new();
        for c in "ab-cd efgh!jklmXYZ".chars() {
            Entry::Code.type_char(&mut code, c);
        }
        assert_eq!(code, "ABCD-EFGH-JKLM");
        let mut mail = String::new();
        for c in "ab cd1234ef".chars() {
            Entry::EmailCode.type_char(&mut mail, c);
        }
        assert_eq!(mail, "ABCD-1234");
        let mut address = String::new();
        for c in "hub.test:47801 x".chars() {
            Entry::Address.type_char(&mut address, c);
        }
        assert_eq!(address, "hub.test:47801x");
        let mut name = String::new();
        for c in "Анна Ли\n".chars() {
            Entry::OwnerName.type_char(&mut name, c);
        }
        assert_eq!(name, "Анна Ли");
        let mut long = String::new();
        for _ in 0..50 {
            Entry::InviteName.type_char(&mut long, 'a');
        }
        assert_eq!(long.len(), 40);
        let mut email = String::new();
        for c in "a b@c.d".chars() {
            Entry::Email.type_char(&mut email, c);
        }
        assert_eq!(email, "ab@c.d");
    }

    #[test]
    fn a_link_pasted_into_the_code_field_gives_its_code_and_hub() {
        let mut code = String::new();
        let link = Entry::Code
            .paste(&mut code, "ondaero://join?c=ABCDEFGHJKLM&a=hub.test")
            .unwrap();
        assert_eq!(code, "ABCD-EFGH-JKLM");
        assert_eq!(link.hosts, ["hub.test"]);
        let mut code = String::new();
        assert!(Entry::Code.paste(&mut code, " abcd efgh jklm ").is_none());
        assert_eq!(code, "ABCD-EFGH-JKLM");
    }

    #[test]
    fn emails_and_names_are_checked_as_the_hub_checks_them() {
        assert!(email_ok("anna@example.test"));
        assert!(email_ok(" anna@example.test "));
        for bad in [
            "",
            "anna",
            "@example.test",
            "anna@test",
            "a@b@c.test",
            "an na@x.test",
            "a@.test",
        ] {
            assert!(!email_ok(bad), "{bad:?}");
        }
        assert!(name_ok(" Anna "));
        assert!(!name_ok("   "));
        assert!(!name_ok(&"a".repeat(41)));
    }

    #[test]
    fn a_hub_found_says_whether_it_needs_setting_up() {
        let said = json!({"ondaero": 1, "name": "Home", "port": 47801, "fingerprint": FP, "setup": true,
            "email_signin": false, "later": "ignored"});
        let hub = FoundHub::of("hub.test", &said).unwrap();
        assert!(hub.setup && !hub.email_signin);
        assert_eq!(
            (hub.name.as_str(), hub.address()),
            ("Home", "hub.test".into())
        );
        // An older hub: no setup, no e-mail sign-in.
        let older = FoundHub::of("2001:db8::1", &json!({"ondaero": 1, "port": 9000})).unwrap();
        assert!(!older.setup && !older.email_signin);
        assert_eq!(older.name, "Ondaero Hub");
        assert_eq!(older.address(), "[2001:db8::1]:9000");
        assert!(FoundHub::of("x", &json!({"name": "not ours"})).is_none());
    }

    #[test]
    fn the_flow_goes_one_decision_at_a_time_and_back() {
        let mut flow = Flow::default();
        assert_eq!(flow.step, None);
        flow.open();
        assert_eq!(flow.step, Some(Step::Welcome));
        assert!(!flow.can_go_back());
        flow.go(Step::NewHub);
        flow.go(Step::Find);
        let hub = FoundHub {
            setup: true,
            ..FoundHub::default()
        };
        assert_eq!(flow.choose(hub), Step::Setup);
        flow.back();
        assert_eq!(flow.step, Some(Step::Find));
        assert_eq!(flow.choose(FoundHub::default()), Step::SignIn);
        flow.code(CodeKind::Invite);
        assert_eq!(
            (flow.step, flow.code_kind),
            (Some(Step::Code), CodeKind::Invite)
        );
        // Busy: no way back until the hub answers.
        flow.wait("Signing in");
        flow.back();
        assert_eq!(flow.step, Some(Step::Code));
        flow.confirm("123456");
        flow.failed_at(Entry::Code, "Wrong code");
        assert_eq!(
            (flow.error.as_deref(), flow.error_at, flow.status.as_deref()),
            (Some("Wrong code"), Some(Entry::Code), None)
        );
        assert_eq!(flow.check, None);
        flow.back();
        assert_eq!(
            (flow.step, flow.error.as_deref(), flow.error_at),
            (Some(Step::SignIn), None, None)
        );
        flow.back();
        flow.back();
        flow.back();
        assert_eq!(flow.step, Some(Step::Welcome));
        flow.back();
        assert_eq!(flow.step, Some(Step::Welcome));
    }

    #[test]
    fn welcome_s_three_ways_lead_to_their_screens_and_back() {
        let mut flow = Flow::default();
        flow.open();
        // Your own server: connect to it (Find) or install one (the guide); Back returns to the choice of the two.
        flow.go(Step::SelfHost);
        assert!(flow.can_go_back());
        flow.go(Step::Find);
        flow.back();
        assert_eq!(flow.step, Some(Step::SelfHost));
        flow.go(Step::NewHub);
        flow.go(Step::Find);
        flow.back();
        flow.back();
        assert_eq!(flow.step, Some(Step::SelfHost));
        flow.back();
        assert_eq!(flow.step, Some(Step::Welcome));
        // The Ondaero account while the cloud is prepared: on to your own server from there, and back to it.
        flow.go(Step::Cloud);
        flow.go(Step::SelfHost);
        flow.back();
        assert_eq!(flow.step, Some(Step::Cloud));
        flow.back();
        assert_eq!(flow.step, Some(Step::Welcome));
    }

    #[test]
    fn the_cloud_once_open_signs_in_by_e_mail_with_no_hub_step() {
        let mut flow = Flow::default();
        flow.open();
        flow.cloud();
        assert_eq!(flow.step, Some(Step::Email));
        let hub = flow.hub.clone().unwrap();
        assert_eq!(
            (
                hub.address(),
                hub.fingerprint.as_str(),
                hub.email_signin,
                hub.setup
            ),
            ("hub.ondaero.com".to_owned(), "", true, false)
        );
        flow.back();
        assert_eq!(flow.step, Some(Step::Welcome));
    }

    #[test]
    fn an_account_s_code_is_six_digits_and_enter_signs_in() {
        let mut code = String::new();
        for c in "12a-34 5678".chars() {
            Entry::AccountCode.type_char(&mut code, c);
        }
        assert_eq!(code, "123456");
        let mut pasted = String::new();
        assert!(Entry::AccountCode.paste(&mut pasted, " 654 321 ").is_none());
        assert_eq!(pasted, "654321");
        assert_eq!(Entry::AccountCode.submit(), Some(Act::SignInEmail));
        // A new e-mail's code and the one to delete the account are typed the same way, each to its own button.
        for (entry, act) in [
            (Entry::NewEmailCode, Act::ConfirmEmail),
            (Entry::DeleteCode, Act::DeleteAccount),
        ] {
            let mut typed = String::new();
            assert!(entry.paste(&mut typed, "12a 345 678").is_none());
            assert_eq!(typed, "123456");
            assert_eq!(entry.submit(), Some(act));
        }
    }

    #[test]
    fn an_account_s_new_device_waits_then_may_recover_a_day_later() {
        let mut flow = Flow::default();
        flow.open();
        flow.cloud();
        assert!(flow.is_cloud() && flow.hub.as_ref().unwrap().cloud);
        flow.go(Step::EmailCode);
        let first = flow.next_attempt();
        flow.wait("Signing in");
        // Pending before the day is out: the number, no way round the other devices yet.
        flow.pending("042137", Some(10_000), 9_999);
        assert_eq!(
            (flow.check.as_deref(), flow.recover_open, flow.busy),
            (Some("042137"), false, true)
        );
        // After it: the way is offered; taken, the wait is over and the next code asks to recover.
        flow.pending("042137", Some(10_000), 10_000);
        assert!(flow.recover_open);
        flow.recover();
        assert!(flow.recovering && !flow.busy && flow.check.is_none());
        assert_ne!(flow.attempt, first);
        // The account again from Welcome: nothing of the recovery is left.
        flow.cloud();
        assert!(!flow.recovering && !flow.recover_open && flow.recover_after_ms.is_none());
        // A self-hosted hub is no account's.
        assert!(!FoundHub::default().cloud);
        let said = json!({"ondaero": 1, "cloud": true, "url": "https://hub.example.test"});
        assert!(FoundHub::of("hub.example.test", &said).unwrap().cloud);
    }
    #[test]
    fn done_asks_about_local_tasks_only_if_there_are_some() {
        let mut flow = Flow::default();
        flow.open();
        flow.go(Step::Find);
        flow.joined("Home", 3);
        assert_eq!(flow.step, Some(Step::Done));
        assert_eq!(flow.moving, Some(3));
        assert!(!flow.can_go_back());
        flow.joined("Home", 0);
        assert_eq!(flow.moving, None);
        flow.close();
        assert_eq!(flow, Flow::default());
    }

    #[test]
    fn numbers_and_fingerprints_are_grouped_for_the_eye() {
        assert_eq!(check_words("123456"), "123 456");
        assert_eq!(check_words("12"), "12 ");
        assert_eq!(fingerprint_words("0123abcd45"), "0123 abcd 45");
    }
}
