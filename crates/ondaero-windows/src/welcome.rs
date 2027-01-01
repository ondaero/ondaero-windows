// SPDX-License-Identifier: GPL-3.0-or-later

//! Welcome and the steps after it (onboarding-spec.md, C1–C5) as screens of their own in Ondaero's window: what each
//! shows (`screen`, from the onboarding's state as `panel::HubNote` keeps it) and where each part goes (`place`), in
//! one column in the middle of the window. Only sums here: win/welcome_window.rs draws them and takes the pointer and
//! the keys, win/onboarding.rs does what is pressed.

use crate::onboarding::{Act, CodeKind, Entry, Step, check_words, fingerprint_words};
use crate::panel::{HUB_COMMAND, HubNote};

/// The column's widest, the room kept round it, in pixels at 96 DPI.
pub const COLUMN: f64 = 560.0;
pub const MARGIN: f64 = 32.0;
/// A step's header (Back and its title), and the room under it.
pub const HEADER: f64 = 40.0;
/// How far the way back reaches out of the column, its arrow in line with what is under it.
const BACK_OUT: f64 = 16.0;
/// The island's strip at the window's top: the page is under it.
pub const TOP: f64 = 62.0;
const HEADER_GAP: f64 = 20.0;
/// The buttons at the foot: their height, the room above them, the least width, the room round their words and
/// between two.
pub const BUTTON: f64 = 36.0;
const BUTTONS_GAP: f64 = 28.0;
const BUTTON_LEAST: f64 = 120.0;
const BUTTON_PAD: f64 = 20.0;
const BUTTON_GAP: f64 = 8.0;
/// A button inside a part (a guide's step's "Copy command").
pub const INLINE: f64 = 36.0;
/// The room between two parts, and between two cards.
const GAP: f64 = 12.0;
/// Cards one after another, and steps, are the rows of one block, which reaches this much past them.
const CARD_GAP: f64 = 0.0;
pub const BLOCK_PAD: f64 = 8.0;
pub const TICK: f64 = 56.0;
const TITLE: f64 = 40.0;
const SUBTITLE: f64 = 24.0;
const HEADING: f64 = 24.0;
pub const CARD: f64 = 76.0;
pub const LABEL: f64 = 20.0;
const LABEL_GAP: f64 = 6.0;
pub const BOX: f64 = 36.0;
pub const LINE: f64 = 18.0;
const LINE_GAP: f64 = 4.0;
const GUIDE: f64 = 68.0;
const NUMBER: f64 = 112.0;
const LINK: f64 = 32.0;
/// A line of words wrapped (a note, a problem) is at least this tall.
const WORDS: f64 = 20.0;

/// A large choice: the whole card is pressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub act: Act,
    pub icon: &'static str,
    pub title: String,
    pub line: String,
    /// A word beside its title ("New hub — needs setup").
    pub badge: Option<String>,
}

/// A field to type in: its label over it, a hint under it, and what is wrong with what is typed, under that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub entry: Entry,
    pub label: String,
    pub hint: String,
    /// Shown in it while it is empty.
    pub empty: String,
    pub error: Option<String>,
}

/// One of a screen's parts, top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// A tick in a circle, over Done's title.
    Tick,
    /// A large title and the line under it, in the middle (Welcome, Done).
    Title(String),
    Subtitle(String),
    /// A small heading over what follows ("Or enter it yourself").
    Heading(String),
    Card(Card),
    Field(Field),
    /// Words, wrapped.
    Note(String),
    /// A step of setting up a hub: its number, title and line, and a button beside it.
    Guide {
        number: u8,
        title: String,
        line: String,
        button: Option<(Act, String)>,
    },
    /// The six digits to compare, large.
    Number(String),
    Qr(Vec<String>),
    /// A small button of words alone ("Advanced").
    Link(Act, String),
    /// What went wrong (with no field of its own to be said under).
    Error(String),
    /// How it goes ("Signing in…").
    Status(String),
}

/// A screen: its header (none on Welcome and Done), the way back, its parts, its buttons at the foot (the primary at
/// the right, the secondary at the left), and whether it waits for the hub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub step: Step,
    pub header: Option<String>,
    pub back: Option<Act>,
    pub parts: Vec<Part>,
    pub primary: Option<(Act, String)>,
    pub secondary: Option<(Act, String)>,
    pub busy: bool,
}

/// What the keyboard's focus or the pointer can be on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Back,
    /// A card, a field or a link: its place among the parts.
    Part(usize),
    /// The button inside a part.
    Inline(usize),
    Secondary,
    Primary,
}

fn card(act: Act, icon: &'static str, title: &str, line: &str) -> Part {
    Part::Card(Card {
        act,
        icon,
        title: title.into(),
        line: line.into(),
        badge: None,
    })
}

fn field(entry: Entry, label: &str, hint: &str, empty: &str) -> Part {
    Part::Field(Field {
        entry,
        label: label.into(),
        hint: hint.into(),
        empty: empty.into(),
        error: None,
    })
}

fn note(words: &str) -> Part {
    Part::Note(words.into())
}

/// "Move N tasks from this device to the hub?" (to an Ondaero account: "to your account?").
pub fn move_words(count: usize, cloud: bool) -> String {
    let to = if cloud { "your account" } else { "the hub" };
    if count == 1 {
        format!("Move 1 task from this device to {to}?")
    } else {
        format!("Move {count} tasks from this device to {to}?")
    }
}

/// The screen of the onboarding's step now; none while it isn't shown.
pub fn screen(state: &HubNote) -> Option<Screen> {
    let flow = &state.flow;
    let step = flow.step?;
    let hub = flow.hub.as_ref();
    let hub_name = hub.map_or("", |hub| hub.name.as_str());
    let certificate = hub
        .map(|hub| hub.fingerprint.as_str())
        .filter(|fp| !fp.is_empty())
        .map(|fp| format!("Certificate {}", fingerprint_words(fp)));
    // The Advanced line, and the certificate under it while it is open.
    let advanced = |parts: &mut Vec<Part>, certificates: Vec<String>| {
        if certificates.is_empty() {
            return;
        }
        parts.push(Part::Link(Act::Advanced, "Advanced".into()));
        if flow.advanced {
            parts.extend(certificates.into_iter().map(Part::Note));
        }
    };
    let back = flow.can_go_back().then_some(Act::Back);
    let mut screen = Screen {
        step,
        header: None,
        back,
        parts: Vec::new(),
        primary: None,
        secondary: None,
        busy: flow.busy,
    };
    let parts = &mut screen.parts;
    match step {
        Step::Welcome => {
            if flow.from_settings {
                screen.back = Some(Act::Cancel);
                screen.header = Some(String::new());
            }
            parts.extend([
                Part::Title("Welcome to Ondaero".into()),
                Part::Subtitle("Your tasks and notes on every device.".into()),
                card(
                    Act::Local,
                    "isle-laptop-symbolic",
                    "Only on this device",
                    "Everything stays here. You can connect later.",
                ),
                Part::Card(Card {
                    act: Act::Cloud,
                    icon: "isle-globe",
                    title: "Ondaero account".into(),
                    line: "Create one or sign in: with your e-mail or phone.".into(),
                    badge: (!flow.cloud_ready).then(|| "Soon".to_owned()),
                }),
                Part::Card(Card {
                    act: Act::SelfHost,
                    icon: "isle-home",
                    title: "Your own server".into(),
                    line: "Ondaero Hub at home, on a Raspberry Pi or NAS.".into(),
                    badge: Some("Self-host".into()),
                }),
            ]);
            if state.stale {
                parts.push(Part::Error(
                    "An old hub configuration is in the way. Forget it in Settings \u{2192} Account and devices".into(),
                ));
            }
        }
        Step::Cloud => {
            screen.header = Some("Ondaero account".into());
            parts.push(note(
                "Ondaero\u{2019}s cloud is being prepared. Until then, use Ondaero on this device or connect your \
                 own server \u{2014} your tasks can move to the account later.",
            ));
            screen.secondary = Some((Act::SelfHost, "Your own server".into()));
            screen.primary = Some((Act::Local, "Use on this device".into()));
        }
        Step::SelfHost => {
            screen.header = Some("Your own server".into());
            parts.extend([
                note(
                    "Ondaero Hub runs on your own computer, Raspberry Pi or NAS. Your data never leaves it.",
                ),
                card(
                    Act::Join,
                    "isle-link",
                    "Connect to my server",
                    "The hub is already running at home or at work.",
                ),
                card(
                    Act::NewHub,
                    "isle-plus-symbolic",
                    "Install a new server",
                    "Step-by-step guide: Docker, Raspberry Pi or NAS.",
                ),
            ]);
        }
        Step::NewHub => {
            screen.header = Some("Set up a new hub".into());
            parts.extend([
                note("Run Ondaero Hub on a home server, a Raspberry Pi or a NAS."),
                Part::Guide {
                    number: 1,
                    title: "Get Ondaero Hub".into(),
                    line: "Its guide has the compose file for Docker".into(),
                    button: None,
                },
                Part::Guide {
                    number: 2,
                    title: "Start it".into(),
                    line: HUB_COMMAND.into(),
                    button: Some((Act::CopyCommand, "Copy command".into())),
                },
                Part::Guide {
                    number: 3,
                    title: "Note the setup code".into(),
                    line: "Shown in the hub\u{2019}s log: docker compose logs hub".into(),
                    button: None,
                },
            ]);
            screen.secondary = Some((Act::Guide, "Open guide".into()));
            screen.primary = Some((Act::Next, "Continue".into()));
        }
        Step::Find => {
            screen.header = Some("Find your hub".into());
            if flow.searching {
                parts.push(Part::Status(
                    "Looking for hubs on this network\u{2026}".into(),
                ));
            } else if flow.found.is_empty() {
                parts.push(note(
                    "No hub found on this network. Check that it is running, or enter its address.",
                ));
            }
            for (place, hub) in flow.found.iter().enumerate() {
                parts.push(Part::Card(Card {
                    act: Act::Hub(place),
                    icon: "isle-home",
                    title: hub.name.clone(),
                    line: hub.address(),
                    badge: hub.setup.then(|| "New hub \u{2014} needs setup".to_owned()),
                }));
            }
            if !flow.found.is_empty() {
                parts.push(Part::Heading("Or enter it yourself".into()));
            }
            parts.extend([
                field(
                    Entry::Address,
                    "Hub address",
                    "For example 192.168.1.20 or https://hub.example.net",
                    "192.168.1.20",
                ),
                field(
                    Entry::Link,
                    "Or paste a link",
                    "An ondaero://join link from another device",
                    "ondaero://join?\u{2026}",
                ),
            ]);
            let certificates = flow
                .found
                .iter()
                .filter(|hub| !hub.fingerprint.is_empty())
                .map(|hub| {
                    format!(
                        "{} \u{2022} Certificate {}",
                        hub.name,
                        fingerprint_words(&hub.fingerprint)
                    )
                })
                .collect();
            advanced(parts, certificates);
            screen.secondary = Some((Act::Search, "Search again".into()));
            // A link pasted goes on with its code; else the address typed.
            let link = state.text(Entry::Link).trim().is_empty();
            screen.primary = Some((
                if link { Act::UseAddress } else { Act::UseLink },
                "Continue".into(),
            ));
        }
        Step::Setup => {
            screen.header = Some(format!("Set up {hub_name}").trim_end().into());
            parts.extend([
                field(
                    Entry::SetupCode,
                    "Setup code",
                    "Shown in the hub\u{2019}s log: docker compose logs hub",
                    "ABCD-EFGH-JKLM",
                ),
                field(Entry::OwnerName, "Your name", "How others see you", "Name"),
                field(
                    Entry::OwnerEmail,
                    "E-mail (optional)",
                    "For a code when you sign in on a new device",
                    "name@example.com",
                ),
                field(Entry::HubName, "Hub name", "", "Home server"),
            ]);
            advanced(parts, certificate.into_iter().collect());
            screen.primary = Some((Act::SetUp, "Set up".into()));
        }
        Step::SignIn => {
            screen.header = Some(format!("Sign in to {hub_name}"));
            parts.push(card(
                Act::WithDevice,
                "isle-smartphone-symbolic",
                "Code from another device",
                "On a device already connected, open Devices \u{2192} Add a device.",
            ));
            if hub.is_some_and(|hub| hub.email_signin) {
                parts.push(card(
                    Act::WithEmail,
                    "isle-send-symbolic",
                    "Code by e-mail",
                    "A code goes to the e-mail you gave this hub",
                ));
            }
            parts.push(card(
                Act::Invited,
                "isle-plus-symbolic",
                "I was invited",
                "A code from an invite e-mail or from another person",
            ));
            advanced(parts, certificate.into_iter().collect());
        }
        Step::Code => match &flow.check {
            // Waiting for the other device to allow this one: the number it shows, large.
            Some(check) => {
                screen.header = Some("Waiting for approval".into());
                parts.extend([
                    note("On your other device, check that it shows this number, then allow it."),
                    Part::Number(check_words(check)),
                ]);
            }
            None => {
                let device = flow.code_kind == CodeKind::Device;
                screen.header = Some(
                    if device {
                        "Code from another device"
                    } else {
                        "I was invited"
                    }
                    .into(),
                );
                parts.extend([
                    note(if flow.is_cloud() {
                        "On a connected device, open Devices (on a computer or in a browser they are in Settings) and press Add a device. Enter the code under the QR here."
                    } else if device {
                        "On a connected device, open Devices (on a computer or in a browser they are in Settings) and press Add a device."
                    } else {
                        "A code from an invite e-mail or from another person"
                    }),
                    field(
                        Entry::Code,
                        "Code",
                        "12 letters and digits, or paste the link",
                        "ABCD-EFGH-JKLM",
                    ),
                ]);
                screen.primary = Some((Act::SignIn, "Sign in".into()));
            }
        },
        // An Ondaero account: its own words, its six digits, and the wait for another device of the account.
        Step::PhoneQr => {
            screen.header = Some("Sign in with your phone".into());
            if flow.busy {
                // Finishing the approved request.
            } else if let Some(account) = &flow.qr_account {
                parts.push(Part::Heading("Approved on your phone".into()));
                parts.push(Part::Note(account.clone()));
                parts.push(note(
                    "Continue only if you scanned the code and this is your account.",
                ));
                screen.primary = Some((Act::AcceptQr, "Sign in".into()));
                screen.secondary = Some((Act::ShowQr, "New QR code".into()));
            } else if !flow.qr_rows.is_empty() {
                parts.push(note("On your phone, open Ondaero, then Settings → Scan PC code. Scan this QR and compare the numbers."));
                parts.push(Part::Qr(flow.qr_rows.clone()));
                if let Some(code) = &flow.check {
                    parts.push(Part::Number(check_words(code)));
                }
                parts.push(Part::Status(
                    "Valid for 3 minutes. Keep this window open.".into(),
                ));
                screen.primary = Some((Act::ShowQr, "New QR code".into()));
            } else if flow.error.is_some() {
                screen.primary = Some((Act::ShowQr, "New QR code".into()));
            } else {
                parts.push(Part::Status("Getting a QR code…".into()));
            }
        }
        Step::Email if flow.is_cloud() && flow.creating => {
            screen.header = Some("Create an Ondaero account".into());
            parts.extend([
                note("Type your e-mail: a code goes to it. You don\u{2019}t need a password."),
                field(
                    Entry::Email,
                    "E-mail",
                    "You will sign in with this address",
                    "name@example.com",
                ),
                Part::Link(
                    Act::EnterEmailCode,
                    "I already have a code from the e-mail".into(),
                ),
                note("By creating an account you accept the terms of use and the privacy policy:"),
                Part::Link(Act::Terms, "Terms of use".into()),
                Part::Link(Act::Privacy, "Privacy policy".into()),
            ]);
            screen.secondary = Some((Act::HaveAccount, "I have an account".into()));
            screen.primary = Some((Act::SendEmail, "Send code".into()));
        }
        Step::Email if flow.is_cloud() => {
            if !flow.recovering {
                parts.push(card(
                    Act::ShowQr,
                    "isle-smartphone-symbolic",
                    "Sign in with your phone",
                    "Show a QR code to scan in Ondaero.",
                ));
            }
            screen.header = Some("Ondaero account".into());
            parts.extend([
                note(if flow.recovering {
                    "A new code lets this device in without your other devices. They and your mailbox are told."
                } else {
                    "Type the e-mail of your account: a code goes to it. You don\u{2019}t need a password."
                }),
                field(
                    Entry::Email,
                    "E-mail",
                    "Your account is this address",
                    "name@example.com",
                ),
            ]);
            if !flow.recovering {
                parts.push(Part::Link(
                    Act::WithDevice,
                    "Use a code from another device".into(),
                ));
                parts.push(Part::Link(
                    Act::EnterEmailCode,
                    "I already have a code from the e-mail".into(),
                ));
            } else {
                parts.push(note("Request a fresh code 24 hours after the first approval request. You can close Ondaero while you wait."));
            }
            if !flow.recovering {
                screen.secondary = Some((Act::CreateAccount, "Create account".into()));
            }
            screen.primary = Some((Act::SendEmail, "Send code".into()));
        }
        Step::EmailCode if flow.is_cloud() => match &flow.check {
            Some(check) => {
                screen.header = Some("Waiting for approval".into());
                parts.extend([
                    note(
                        "On a device already signed in to your account, open Ondaero: check that it shows this \
                         number, then allow it.",
                    ),
                    Part::Number(check_words(check)),
                ]);
                parts.push(note("These digits are for comparison only. Do not enter them in the e-mail code field."));
                if flow.recover_open {
                    parts.push(Part::Link(
                        Act::Recover,
                        "Can\u{2019}t reach your other devices? Sign in with a new code".into(),
                    ));
                }
            }
            None => {
                screen.header = Some("Enter the code from your e-mail".into());
                let email = state.text(Entry::Email);
                parts.push(Part::Note(if email.trim().is_empty() {
                    "A code is on its way. It works for 10 minutes.".to_owned()
                } else {
                    format!(
                        "A code is on its way to {}. It works for 10 minutes.",
                        email.trim()
                    )
                }));
                parts.push(field(
                    Entry::AccountCode,
                    "6 digits",
                    "Paste with Ctrl+V or type the code and press Enter",
                    "",
                ));
                if flow.recovering {
                    parts.push(note(
                        "This code lets this device in without your other devices. They and your mailbox are told.",
                    ));
                }
                if flow.signup_closed {
                    parts.push(note(
                        "No code? Registration opens soon: for now only existing accounts sign in.",
                    ));
                }
                if flow.recover_open && !flow.recovering {
                    parts.push(Part::Link(
                        Act::Recover,
                        "Can\u{2019}t reach your other devices? Sign in with a new code".into(),
                    ));
                }
                screen.secondary = Some((Act::SendEmail, "Send a new code".into()));
                let words = if flow.creating {
                    "Create account"
                } else {
                    "Sign in"
                };
                screen.primary = Some((Act::SignInEmail, words.into()));
            }
        },
        Step::Email => {
            screen.header = Some("Code by e-mail".into());
            parts.push(field(
                Entry::Email,
                "E-mail",
                "A code goes to the e-mail you gave this hub",
                "name@example.com",
            ));
            parts.push(Part::Link(
                Act::EnterEmailCode,
                "I already have a code from the e-mail".into(),
            ));
            screen.primary = Some((Act::SendEmail, "Send code".into()));
        }
        Step::EmailCode => {
            screen.header = Some("Enter the code from your e-mail".into());
            screen.secondary = Some((Act::SendEmail, "Send a new code".into()));
            parts.extend([
                note("If this e-mail belongs to someone on this hub, a code is on its way"),
                field(
                    Entry::EmailCode,
                    "8 letters and digits",
                    "Paste with Ctrl+V or type the code and press Enter",
                    "",
                ),
            ]);
            screen.primary = Some((Act::SignInEmail, "Sign in".into()));
        }
        Step::Done => {
            parts.extend([
                Part::Tick,
                Part::Title(if flow.is_cloud() {
                    "Signed in to your Ondaero account.".to_owned()
                } else {
                    format!("Connected to {}.", flow.joined)
                }),
                Part::Subtitle("Your tasks and devices sync through it now".into()),
            ]);
            match flow.moving {
                Some(count) => {
                    parts.extend([
                        Part::Note(move_words(count, flow.is_cloud())),
                        note(if flow.is_cloud() {
                            "Moved, they go to your Tasks list in your account. \
                             Kept, they stay in an \u{201C}On this device\u{201D} list."
                        } else {
                            "Moved, they go to your Tasks list on the hub. \
                             Kept, they stay in an \u{201C}On this device\u{201D} list."
                        }),
                    ]);
                    screen.secondary = Some((Act::Keep, "Keep on this device".into()));
                    screen.primary = Some((Act::Move, "Move".into()));
                }
                None => screen.primary = Some((Act::Finish, "Open Tasks".into())),
            }
        }
    }
    if step == Step::EmailCode
        && flow.is_cloud()
        && !flow.recover_open
        && let Some(at) = &flow.recover_at
    {
        parts.push(Part::Note(format!(
            "No other device? Request a new recovery code after {at}. You can close Ondaero now."
        )));
    }
    // What went wrong: under its field, else over the buttons; how it goes, over the buttons.
    if let Some(error) = &flow.error {
        let under = parts.iter_mut().find_map(|part| match part {
            Part::Field(field) if Some(field.entry) == flow.error_at => Some(field),
            _ => None,
        });
        match under {
            Some(field) => field.error = Some(error.clone()),
            None => parts.push(Part::Error(error.clone())),
        }
    }
    if let Some(status) = &flow.status {
        parts.push(Part::Status(status.clone()));
    } else if flow.check.is_some() && matches!(step, Step::Code | Step::EmailCode) {
        parts.push(Part::Status("Waiting for approval\u{2026}".into()));
    }
    Some(screen)
}

impl Screen {
    /// What Tab and the arrows go through, in order: Back, the cards, fields, links and the buttons in parts, then
    /// the secondary button and the primary.
    pub fn stops(&self) -> Vec<Stop> {
        let mut stops = Vec::new();
        if self.back.is_some() {
            stops.push(Stop::Back);
        }
        for (place, part) in self.parts.iter().enumerate() {
            match part {
                Part::Card(_) | Part::Field(_) | Part::Link(..) => stops.push(Stop::Part(place)),
                Part::Guide {
                    button: Some(_), ..
                } => stops.push(Stop::Inline(place)),
                _ => {}
            }
        }
        if self.secondary.is_some() {
            stops.push(Stop::Secondary);
        }
        if self.primary.is_some() {
            stops.push(Stop::Primary);
        }
        stops
    }

    /// What pressing `stop` does (none for a field: it is typed in).
    pub fn act(&self, stop: Stop) -> Option<Act> {
        match stop {
            Stop::Back => self.back,
            Stop::Primary => self.primary.as_ref().map(|(act, _)| *act),
            Stop::Secondary => self.secondary.as_ref().map(|(act, _)| *act),
            Stop::Part(place) => match self.parts.get(place)? {
                Part::Card(card) => Some(card.act),
                Part::Link(act, _) => Some(*act),
                _ => None,
            },
            Stop::Inline(place) => match self.parts.get(place)? {
                Part::Guide {
                    button: Some((act, _)),
                    ..
                } => Some(*act),
                _ => None,
            },
        }
    }

    /// The field at `stop`, if it is one.
    pub fn entry(&self, stop: Stop) -> Option<Entry> {
        match stop {
            Stop::Part(place) => match self.parts.get(place)? {
                Part::Field(field) => Some(field.entry),
                _ => None,
            },
            _ => None,
        }
    }

    /// The first field, where typing starts as a screen opens.
    pub fn first_field(&self) -> Option<Stop> {
        self.stops()
            .into_iter()
            .find(|stop| self.entry(*stop).is_some())
    }

    /// Enter in the field at `stop`: on to the next field, or from the last, the primary button's act.
    pub fn enter(&self, stop: Stop) -> Result<Stop, Option<Act>> {
        let fields: Vec<Stop> = self
            .stops()
            .into_iter()
            .filter(|stop| self.entry(*stop).is_some())
            .collect();
        match fields.iter().position(|field| *field == stop) {
            Some(at) if at + 1 < fields.len() => Ok(fields[at + 1]),
            _ => Err(self.act(Stop::Primary)),
        }
    }
}

/// What the layout asks of the words: how tall they are wrapped at a width, or how wide on one line (a button's).
pub enum Measure<'a> {
    Lines(&'a str, f64),
    Width(&'a str),
}

/// Where a screen's parts are, in the window's pixels: the column, the header's title and Back, each part, the button
/// inside a part, the buttons at the foot; and how far it scrolls.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Placed {
    pub column: [f64; 4],
    pub header: Option<[f64; 4]>,
    pub back: Option<[f64; 4]>,
    pub parts: Vec<[f64; 4]>,
    pub inline: Vec<Option<[f64; 4]>>,
    pub primary: Option<[f64; 4]>,
    pub secondary: Option<[f64; 4]>,
    pub most_scroll: f64,
}

impl Placed {
    pub fn rect(&self, stop: Stop) -> Option<[f64; 4]> {
        match stop {
            Stop::Back => self.back,
            Stop::Part(place) => self.parts.get(place).copied(),
            Stop::Inline(place) => self.inline.get(place).copied().flatten(),
            Stop::Secondary => self.secondary,
            Stop::Primary => self.primary,
        }
    }

    /// The stop at (`x`, `y`) among `stops`: a field's box and label, a card, a button.
    pub fn hit(&self, stops: &[Stop], x: f64, y: f64) -> Option<Stop> {
        // An inline button is inside its part: it wins over it.
        stops.iter().rev().copied().find(|stop| {
            self.rect(*stop)
                .is_some_and(|r| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3])
        })
    }
}

/// A part's height at `s`, `width` wide.
fn height(part: &Part, width: f64, s: f64, measure: &dyn Fn(Measure) -> f64) -> f64 {
    let words = |text: &str| measure(Measure::Lines(text, width)).max(WORDS * s);
    match part {
        Part::Tick => TICK * s,
        Part::Title(_) => TITLE * s,
        Part::Subtitle(_) => SUBTITLE * s,
        Part::Heading(_) => HEADING * s,
        Part::Card(_) => CARD * s,
        Part::Field(field) => {
            let mut h = (LABEL + LABEL_GAP + BOX) * s;
            if !field.hint.is_empty() {
                h += (LINE_GAP + LINE) * s;
            }
            if field.error.is_some() {
                h += (LINE_GAP + LINE) * s;
            }
            h
        }
        Part::Guide { .. } => GUIDE * s,
        Part::Number(_) => NUMBER * s,
        Part::Qr(_) => (272.0 * s).min(width),
        Part::Link(..) => LINK * s,
        Part::Note(text) | Part::Error(text) | Part::Status(text) => words(text),
    }
}

/// The room above `part`, after `before`.
fn gap_before(part: &Part, before: Option<&Part>, s: f64) -> f64 {
    match (before, part) {
        (None, _) => 0.0,
        (Some(Part::Card(_)), Part::Card(_)) | (Some(Part::Guide { .. }), Part::Guide { .. }) => {
            CARD_GAP * s
        }
        // The block round them has its own room.
        (Some(Part::Card(_) | Part::Guide { .. }), _) | (_, Part::Card(_) | Part::Guide { .. }) => {
            (GAP + 2.0 * BLOCK_PAD) * s
        }
        (Some(Part::Tick), _) => 16.0 * s,
        (Some(Part::Title(_)), Part::Subtitle(_)) => 0.0,
        (Some(Part::Subtitle(_)), _) => 28.0 * s,
        (_, Part::Heading(_)) => 20.0 * s,
        _ => GAP * s,
    }
}

/// A button's width for its `words`.
fn button_width(words: &str, s: f64, measure: &dyn Fn(Measure) -> f64) -> f64 {
    (measure(Measure::Width(words)) + 2.0 * BUTTON_PAD * s).max(BUTTON_LEAST * s)
}

/// Where `screen`'s parts go in a window `size` pixels big at scale `s`, scrolled `scroll` down: in a column at most
/// COLUMN wide in the middle, the whole in the middle of the height when it fits, else from the top, scrolling.
pub fn place(
    screen: &Screen,
    size: (f64, f64),
    s: f64,
    scroll: f64,
    measure: &dyn Fn(Measure) -> f64,
) -> Placed {
    let (width, height_) = size;
    let column = (COLUMN * s).min(width - 2.0 * MARGIN * s).max(1.0);
    let left = ((width - column) / 2.0).floor();
    let header = if screen.header.is_some() {
        (HEADER + HEADER_GAP) * s
    } else {
        0.0
    };
    let mut parts_height = 0.0;
    let mut heights = Vec::with_capacity(screen.parts.len());
    let mut before = None;
    for part in &screen.parts {
        let h = height(part, column, s, measure);
        parts_height += gap_before(part, before, s) + h;
        heights.push(h);
        before = Some(part);
    }
    let buttons = if screen.primary.is_some() || screen.secondary.is_some() {
        (BUTTONS_GAP + BUTTON) * s
    } else {
        0.0
    };
    let total = header + parts_height + buttons;
    let room = height_ - (TOP + 2.0 * MARGIN) * s;
    let (top, most_scroll) = if total <= room {
        (((height_ + TOP * s - total) / 2.0).floor(), 0.0)
    } else {
        let most = total - room;
        ((TOP + MARGIN) * s - scroll.clamp(0.0, most), most)
    };
    let mut placed = Placed {
        column: [left, top, column, total],
        most_scroll,
        ..Placed::default()
    };
    let mut y = top;
    if screen.header.is_some() {
        let side = HEADER * s;
        if screen.back.is_some() {
            placed.back = Some([left - BACK_OUT * s, y, side, side]);
        }
        let after = if screen.back.is_some() {
            side + (4.0 - BACK_OUT) * s
        } else {
            0.0
        };
        placed.header = Some([left + after, y, column - after, side]);
        y += header;
    }
    let mut before = None;
    for (part, h) in screen.parts.iter().zip(&heights) {
        y += gap_before(part, before, s);
        // A link is as wide as its words (what is beside it is no part of it).
        let w = match part {
            Part::Link(_, words) => (measure(Measure::Width(words)) + 16.0 * s).min(column),
            _ => column,
        };
        let r = [left, y, w, *h];
        placed.parts.push(r);
        placed.inline.push(match part {
            Part::Guide {
                button: Some((_, words)),
                ..
            } => {
                let w = button_width(words, s, measure);
                // Inside its card, short of its right edge.
                Some([
                    left + column - w - 12.0 * s,
                    y + (h - INLINE * s) / 2.0,
                    w,
                    INLINE * s,
                ])
            }
            _ => None,
        });
        y += h;
        before = Some(part);
    }
    if buttons > 0.0 {
        let y = y + BUTTONS_GAP * s;
        let mut right = left + column;
        if let Some((_, words)) = &screen.primary {
            let w = button_width(words, s, measure);
            placed.primary = Some([right - w, y, w, BUTTON * s]);
            right -= w + BUTTON_GAP * s;
        }
        if let Some((_, words)) = &screen.secondary {
            let w = button_width(words, s, measure).min((right - left).max(1.0));
            placed.secondary = Some([left, y, w, BUTTON * s]);
        }
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::onboarding::FoundHub;

    /// Words as wide as 7 pixels a letter at `s` 1, on lines of 20.
    fn measure(m: Measure) -> f64 {
        match m {
            Measure::Width(words) => words.chars().count() as f64 * 7.0,
            Measure::Lines(words, width) => {
                (words.chars().count() as f64 * 7.0 / width).ceil().max(1.0) * 20.0
            }
        }
    }

    fn welcome() -> HubNote {
        let mut note = HubNote::default();
        note.flow.open();
        note
    }

    fn acts(screen: &Screen) -> Vec<Act> {
        screen
            .stops()
            .into_iter()
            .filter_map(|stop| screen.act(stop))
            .collect()
    }

    #[test]
    fn welcome_offers_three_large_choices_and_nothing_to_go_back_to() {
        let note = welcome();
        let screen = screen(&note).unwrap();
        assert_eq!(screen.header, None);
        assert_eq!(screen.back, None);
        assert!(matches!(screen.parts[0], Part::Title(_)));
        assert_eq!(
            screen.parts[1],
            Part::Subtitle("Your tasks and notes on every device.".into())
        );
        assert_eq!(acts(&screen), [Act::Local, Act::Cloud, Act::SelfHost]);
        assert_eq!((screen.primary, screen.secondary), (None, None));
        // The cloud says "Soon" while it is closed (see below); your own server says it is self-hosted; this device,
        // nothing.
        let badges: Vec<Option<&str>> = screen
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Card(card) => Some(card.badge.as_deref()),
                _ => None,
            })
            .collect();
        let cloud = (!note.flow.cloud_ready).then_some("Soon");
        assert_eq!(badges, [None, cloud, Some("Self-host")]);
        let titles: Vec<&str> = screen
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Card(card) => Some(card.title.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            titles,
            ["Only on this device", "Ondaero account", "Your own server"]
        );
        // Opened from Settings: a way back there.
        let mut note = HubNote::default();
        note.flow.open_from_settings();
        let screen = super::screen(&note).unwrap();
        assert_eq!(screen.back, Some(Act::Cancel));
        assert_eq!(screen.stops()[0], Stop::Back);
        // Not shown: no screen.
        assert!(super::screen(&HubNote::default()).is_none());
    }

    /// Welcome with the cloud open, on to the account's e-mail.
    fn account() -> HubNote {
        let mut note = welcome();
        note.flow.cloud_ready = true;
        note.flow.cloud();
        note
    }

    #[test]
    fn the_account_card_loses_its_badge_once_the_cloud_is_open() {
        let mut note = welcome();
        note.flow.cloud_ready = false;
        let badge = |note: &HubNote| {
            screen(note)
                .unwrap()
                .parts
                .into_iter()
                .find_map(|part| match part {
                    Part::Card(card) if card.act == Act::Cloud => Some(card.badge),
                    _ => None,
                })
        };
        assert_eq!(badge(&note), Some(Some("Soon".into())));
        note.flow.cloud_ready = true;
        assert_eq!(badge(&note), Some(None));
    }

    #[test]
    fn replacing_a_partial_code_works_for_both_kinds_of_mail() {
        let mut typed = "01".to_owned();
        Entry::AccountCode.paste(&mut typed, " 123 456 ");
        assert_eq!(typed, "123456");
        Entry::EmailCode.paste(&mut typed, "abcd-1234");
        assert_eq!(typed, "ABCD-1234");
    }

    #[test]
    fn phone_login_removes_the_qr_after_approval_and_forgets_it_on_back() {
        let mut note = account();
        note.flow.go(Step::PhoneQr);
        note.flow.qr_generation = 42;
        note.flow.qr_rows =
            crate::share::qr_rows("ondaero://pc/v1/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        note.flow.check = Some("001002".into());
        let waiting = screen(&note).unwrap();
        assert!(
            waiting
                .parts
                .iter()
                .any(|p| matches!(p, Part::Qr(rows) if !rows.is_empty()))
        );
        assert!(waiting.parts.contains(&Part::Number("001 002".into())));
        assert!(!acts(&waiting).contains(&Act::AcceptQr));
        note.flow.qr_account = Some("an***@example.test".into());
        let ready = screen(&note).unwrap();
        assert!(!ready.parts.iter().any(|p| matches!(p, Part::Qr(_))));
        assert!(acts(&ready).contains(&Act::AcceptQr));
        note.flow.back();
        assert_eq!(note.flow.step, Some(Step::Email));
        assert!(note.flow.qr_rows.is_empty() && note.flow.qr_account.is_none());
        assert_eq!(note.flow.qr_generation, 0);
    }

    #[test]
    fn an_account_signs_in_with_its_e_mail_then_six_digits() {
        let mut note = account();
        let first = screen(&note).unwrap();
        assert_eq!(
            (first.step, first.header.as_deref()),
            (Step::Email, Some("Ondaero account"))
        );
        assert!(
            first
                .parts
                .iter()
                .any(|part| matches!(part, Part::Field(field) if field.entry == Entry::Email))
        );
        assert_eq!(
            acts(&first),
            [
                Act::Back,
                Act::ShowQr,
                Act::WithDevice,
                Act::EnterEmailCode,
                Act::CreateAccount,
                Act::SendEmail
            ]
        );
        note.texts.insert(Entry::Email, "anna@example.test".into());
        note.flow.go(Step::EmailCode);
        let code = screen(&note).unwrap();
        assert!(code.parts.contains(&Part::Note(
            "A code is on its way to anna@example.test. It works for 10 minutes.".into()
        )));
        let field = code
            .parts
            .iter()
            .find_map(|part| match part {
                Part::Field(field) => Some(field.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            (field.entry, field.label.as_str()),
            (Entry::AccountCode, "6 digits")
        );
        assert!(field.empty.is_empty());
        let input = code.first_field().unwrap();
        assert_eq!(code.entry(input), Some(Entry::AccountCode));
        assert_eq!(code.enter(input), Err(Some(Act::SignInEmail)));
        assert_eq!(acts(&code), [Act::Back, Act::SendEmail, Act::SignInEmail]);
        // Sign-up closed: said, as only existing accounts get a code.
        note.flow.signup_closed = true;
        assert!(screen(&note).unwrap().parts.iter().any(
            |part| matches!(part, Part::Note(words) if words.starts_with("No code? Registration opens soon"))
        ));
        // A wrong code is said under the field.
        note.flow.failed_at(
            Entry::AccountCode,
            "That code is wrong or has expired. Ask for a new one",
        );
        assert!(screen(&note).unwrap().parts.iter().any(|part| matches!(part,
            Part::Field(field) if field.error.as_deref() == Some("That code is wrong or has expired. Ask for a new one"))));
    }

    #[test]
    fn an_account_is_made_on_a_screen_of_its_own() {
        let mut note = account();
        note.texts.insert(Entry::Email, "anna@example.test".into());
        // No account has the address: said under it, with "Create account" beside "Send code".
        let none = crate::cloud::Problem::NoAccount.words();
        note.flow.failed_at(Entry::Email, none);
        assert!(acts(&screen(&note).unwrap()).contains(&Act::CreateAccount));
        note.flow.creating(true);
        let first = screen(&note).unwrap();
        assert_eq!(first.header.as_deref(), Some("Create an Ondaero account"));
        assert_eq!(
            acts(&first),
            [
                Act::Back,
                Act::EnterEmailCode,
                Act::Terms,
                Act::Privacy,
                Act::HaveAccount,
                Act::SendEmail
            ]
        );
        // The e-mail stays, what was said of it does not.
        assert_eq!(note.text(Entry::Email), "anna@example.test");
        assert!(note.flow.error.is_none());
        note.flow.go(Step::EmailCode);
        assert_eq!(
            screen(&note).unwrap().primary,
            Some((Act::SignInEmail, "Create account".into()))
        );
        // Back to the e-mail, then to signing in, then to Welcome.
        note.flow.back();
        assert!(note.flow.creating && note.flow.step == Some(Step::Email));
        note.flow.back();
        assert!(!note.flow.creating && note.flow.step == Some(Step::Email));
        note.flow.back();
        assert_eq!(note.flow.step, Some(Step::Welcome));
    }

    #[test]
    fn an_account_s_new_device_shows_the_number_and_later_the_way_round() {
        let mut note = account();
        note.flow.go(Step::EmailCode);
        note.flow.wait("Signing in\u{2026}");
        note.flow.pending("042137", Some(10), 5);
        note.flow.status = Some("Waiting for approval\u{2026}".into());
        note.flow.recover_at = Some("20.12.2026 08:30".into());
        let waiting = screen(&note).unwrap();
        assert!(
            waiting
                .parts
                .iter()
                .any(|part| matches!(part, Part::Note(s) if s.contains("20.12.2026 08:30")))
        );
        assert_eq!(waiting.header.as_deref(), Some("Waiting for approval"));
        assert!(waiting.busy && waiting.parts.contains(&Part::Number("042 137".into())));
        assert!(!acts(&waiting).contains(&Act::Recover));
        assert_eq!(waiting.primary, None);
        note.flow.pending("042137", Some(10), 10);
        assert!(acts(&screen(&note).unwrap()).contains(&Act::Recover));
        // Recovering: the code screen says what the new code does.
        note.flow.recover();
        note.flow.go(Step::Email);
        assert!(screen(&note).unwrap().parts.iter().any(
            |part| matches!(part, Part::Note(words) if words.starts_with("A new code lets this device in"))
        ));
    }

    #[test]
    fn done_for_an_account_moves_tasks_to_it() {
        let mut note = account();
        note.flow.joined("Ondaero", 2);
        let done = screen(&note).unwrap();
        assert!(
            done.parts
                .contains(&Part::Title("Signed in to your Ondaero account.".into()))
        );
        assert!(done.parts.contains(&Part::Note(
            "Move 2 tasks from this device to your account?".into()
        )));
    }
    #[test]
    fn the_ondaero_account_says_it_is_coming_and_offers_the_other_two_ways() {
        let mut note = welcome();
        note.flow.go(Step::Cloud);
        let screen = screen(&note).unwrap();
        assert_eq!(screen.header.as_deref(), Some("Ondaero account"));
        assert_eq!(screen.back, Some(Act::Back));
        assert!(
            matches!(&screen.parts[..], [Part::Note(words)] if words.starts_with("Ondaero\u{2019}s cloud is being prepared."))
        );
        // Your own server at the left, this device (as Welcome's first card) at the right.
        assert_eq!(
            screen.secondary,
            Some((Act::SelfHost, "Your own server".into()))
        );
        assert_eq!(
            screen.primary,
            Some((Act::Local, "Use on this device".into()))
        );
        assert_eq!(acts(&screen), [Act::Back, Act::SelfHost, Act::Local]);
        let placed = place(&screen, (1180.0, 760.0), 1.0, 0.0, &measure);
        let [left, _, column, _] = placed.column;
        assert_eq!(placed.secondary.unwrap()[0], left);
        let primary = placed.primary.unwrap();
        assert_eq!(primary[0] + primary[2], left + column);
    }

    #[test]
    fn your_own_server_connects_to_one_running_or_installs_a_new_one() {
        let mut note = welcome();
        note.flow.go(Step::SelfHost);
        let screen = screen(&note).unwrap();
        assert_eq!(screen.header.as_deref(), Some("Your own server"));
        assert_eq!(
            screen.parts[0],
            Part::Note(
                "Ondaero Hub runs on your own computer, Raspberry Pi or NAS. Your data never leaves it."
                    .into()
            )
        );
        let cards: Vec<(&str, &str, Act)> = screen
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Card(card) => Some((card.title.as_str(), card.line.as_str(), card.act)),
                _ => None,
            })
            .collect();
        assert_eq!(
            cards,
            [
                (
                    "Connect to my server",
                    "The hub is already running at home or at work.",
                    Act::Join
                ),
                (
                    "Install a new server",
                    "Step-by-step guide: Docker, Raspberry Pi or NAS.",
                    Act::NewHub
                ),
            ]
        );
        assert_eq!(acts(&screen), [Act::Back, Act::Join, Act::NewHub]);
        assert!(screen.primary.is_none() && screen.secondary.is_none());
        // Both cards fit the column, one under the other.
        let placed = place(&screen, (600.0, 440.0), 1.0, 0.0, &measure);
        assert!(placed.parts[2][1] >= placed.parts[1][1] + CARD);
    }

    #[test]
    fn the_cards_fit_the_column_in_the_middle_at_any_size_and_scale() {
        let screen = screen(&welcome()).unwrap();
        for s in [1.0, 1.25, 1.75, 2.0] {
            let m = |m: Measure| measure(m) * s;
            for (w, h) in [
                (600.0, 440.0),
                (860.0, 620.0),
                (1180.0, 760.0),
                (2560.0, 1400.0),
            ] {
                let size = (w * s, h * s);
                let placed = place(&screen, size, s, 0.0, &m);
                let [left, top, column, total] = placed.column;
                assert!(column <= COLUMN * s + 0.5, "{w}x{h}@{s}");
                assert!(left >= MARGIN * s - 1.0 && left + column <= size.0 - MARGIN * s + 1.0);
                // In the middle across.
                assert!((left - (size.0 - left - column)).abs() <= 1.0);
                for (part, r) in screen.parts.iter().zip(&placed.parts) {
                    assert!(r[0] >= left && r[0] + r[2] <= left + column + 0.01);
                    if let Part::Card(_) = part {
                        assert_eq!(r[3], CARD * s);
                    }
                }
                // The cards one under another, never over each other.
                for pair in placed.parts.windows(2) {
                    assert!(pair[1][1] >= pair[0][1] + pair[0][3]);
                }
                if total <= size.1 - (TOP + 2.0 * MARGIN) * s {
                    // Fits: in the middle down too, nothing to scroll.
                    assert_eq!(placed.most_scroll, 0.0);
                    // Within the whole pixel it starts on.
                    assert!((top - TOP * s - (size.1 - top - total)).abs() <= 2.0);
                } else {
                    assert!(placed.most_scroll > 0.0);
                    assert_eq!(top, (TOP + MARGIN) * s);
                }
            }
        }
    }

    #[test]
    fn a_tall_screen_scrolls_and_stops_at_its_end() {
        let mut note = welcome();
        note.flow.go(Step::Setup);
        note.flow
            .failed_at(Entry::OwnerName, "Type your name, up to 40 letters");
        let screen = screen(&note).unwrap();
        let placed = place(&screen, (600.0, 300.0), 1.0, 0.0, &measure);
        assert!(placed.most_scroll > 0.0);
        let far = place(&screen, (600.0, 300.0), 1.0, 1e6, &measure);
        let primary = far.primary.unwrap();
        // Scrolled to its end, the buttons sit at the foot's margin.
        assert!((primary[1] + primary[3] - (300.0 - MARGIN)).abs() < 0.5);
    }

    #[test]
    fn the_primary_button_is_at_the_right_and_the_secondary_at_the_left() {
        let mut note = welcome();
        note.flow.go(Step::NewHub);
        let screen = screen(&note).unwrap();
        assert_eq!(screen.primary.as_ref().unwrap().0, Act::Next);
        assert_eq!(screen.secondary.as_ref().unwrap().0, Act::Guide);
        let placed = place(&screen, (1180.0, 760.0), 1.0, 0.0, &measure);
        let [left, _, column, _] = placed.column;
        let (primary, secondary) = (placed.primary.unwrap(), placed.secondary.unwrap());
        assert_eq!(primary[0] + primary[2], left + column);
        assert_eq!(secondary[0], left);
        assert!(secondary[0] + secondary[2] < primary[0]);
        // The command's step has its Copy button inside it, at its right.
        let at = screen
            .parts
            .iter()
            .position(|part| matches!(part, Part::Guide { number: 2, .. }))
            .unwrap();
        let inline = placed.inline[at].unwrap();
        assert_eq!(inline[0] + inline[2], left + column - 12.0);
        assert_eq!(
            placed.hit(&screen.stops(), inline[0] + 2.0, inline[1] + 2.0),
            Some(Stop::Inline(at))
        );
        assert_eq!(screen.act(Stop::Inline(at)), Some(Act::CopyCommand));
        assert_eq!(
            screen
                .parts
                .iter()
                .filter(|p| matches!(p, Part::Guide { .. }))
                .count(),
            3
        );
    }

    #[test]
    fn find_lists_the_hubs_with_a_badge_for_a_new_one_and_takes_an_address_or_link() {
        let mut note = welcome();
        note.flow.go(Step::Find);
        note.flow.searching = true;
        let screen = screen(&note).unwrap();
        assert!(matches!(screen.parts[0], Part::Status(_)));
        note.flow.searching = false;
        note.flow.found = vec![
            FoundHub {
                name: "Home".into(),
                hosts: vec!["hub.test".into()],
                port: 47801,
                setup: true,
                fingerprint: "ab".repeat(32),
                ..FoundHub::default()
            },
            FoundHub {
                name: "Office".into(),
                hosts: vec!["office.test".into()],
                port: 9000,
                ..FoundHub::default()
            },
        ];
        let screen = super::screen(&note).unwrap();
        let cards: Vec<&Card> = screen
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Card(card) => Some(card),
                _ => None,
            })
            .collect();
        assert_eq!(cards.len(), 2);
        assert_eq!(
            cards[0].badge.as_deref(),
            Some("New hub \u{2014} needs setup")
        );
        assert_eq!(
            (cards[1].badge.as_ref(), cards[1].line.as_str()),
            (None, "office.test:9000")
        );
        assert_eq!(cards[0].act, Act::Hub(0));
        assert_eq!(screen.back, Some(Act::Back));
        assert_eq!(screen.secondary.as_ref().unwrap().0, Act::Search);
        assert_eq!(screen.primary.as_ref().unwrap().0, Act::UseAddress);
        // The certificates only when Advanced is open.
        assert!(
            screen
                .parts
                .contains(&Part::Link(Act::Advanced, "Advanced".into()))
        );
        assert!(
            !screen
                .parts
                .iter()
                .any(|p| matches!(p, Part::Note(n) if n.contains("Certificate")))
        );
        note.flow.advanced = true;
        let screen = super::screen(&note).unwrap();
        assert!(screen.parts.iter().any(
            |p| matches!(p, Part::Note(n) if n.starts_with("Home \u{2022} Certificate abab"))
        ));
        // A link pasted: Continue signs in with it.
        note.texts.insert(Entry::Link, "ondaero://join?c=x".into());
        assert_eq!(
            super::screen(&note).unwrap().primary.unwrap().0,
            Act::UseLink
        );
        // An address that won't do: said under its field.
        note.flow.failed_at(Entry::Address, "Check the address");
        let screen = super::screen(&note).unwrap();
        let address = screen.parts.iter().find_map(|p| match p {
            Part::Field(f) if f.entry == Entry::Address => Some(f),
            _ => None,
        });
        assert_eq!(address.unwrap().error.as_deref(), Some("Check the address"));
        assert!(!screen.parts.iter().any(|p| matches!(p, Part::Error(_))));
    }

    #[test]
    fn signing_in_offers_e_mail_only_where_the_hub_sends_it() {
        let mut note = welcome();
        note.flow.go(Step::Find);
        note.flow.choose(FoundHub {
            name: "Home".into(),
            ..FoundHub::default()
        });
        let screen = screen(&note).unwrap();
        assert_eq!(screen.header.as_deref(), Some("Sign in to Home"));
        assert_eq!(acts(&screen), [Act::Back, Act::WithDevice, Act::Invited]);
        note.flow.hub.as_mut().unwrap().email_signin = true;
        let screen = super::screen(&note).unwrap();
        assert_eq!(
            acts(&screen),
            [Act::Back, Act::WithDevice, Act::WithEmail, Act::Invited]
        );
    }

    #[test]
    fn a_code_is_typed_then_its_number_is_shown_large_while_waiting() {
        let mut note = welcome();
        note.flow.go(Step::SignIn);
        note.flow.code(CodeKind::Device);
        let screen = screen(&note).unwrap();
        let first = screen.first_field().unwrap();
        assert_eq!(screen.entry(first), Some(Entry::Code));
        // Enter in the only field signs in.
        assert_eq!(screen.enter(first), Err(Some(Act::SignIn)));
        note.flow.wait("Signing in\u{2026}");
        note.flow.confirm("123456");
        let screen = super::screen(&note).unwrap();
        assert!(screen.busy);
        assert!(screen.parts.contains(&Part::Number("123 456".into())));
        assert_eq!(screen.header.as_deref(), Some("Waiting for approval"));
        assert_eq!(screen.primary, None);
        // An invite: the same field, said otherwise.
        note.flow.failed("Wrong code");
        note.flow.back();
        note.flow.code(CodeKind::Invite);
        let screen = super::screen(&note).unwrap();
        assert_eq!(screen.header.as_deref(), Some("I was invited"));
        assert!(matches!(screen.parts.last(), Some(Part::Field(_))));
    }

    #[test]
    fn enter_goes_down_the_form_then_sets_it_up() {
        let mut note = welcome();
        note.flow.choose(FoundHub {
            name: "Home".into(),
            setup: true,
            ..FoundHub::default()
        });
        let screen = screen(&note).unwrap();
        let fields: Vec<Stop> = screen
            .stops()
            .into_iter()
            .filter(|stop| screen.entry(*stop).is_some())
            .collect();
        assert_eq!(
            fields
                .iter()
                .map(|f| screen.entry(*f).unwrap())
                .collect::<Vec<_>>(),
            [
                Entry::SetupCode,
                Entry::OwnerName,
                Entry::OwnerEmail,
                Entry::HubName
            ]
        );
        assert_eq!(screen.enter(fields[0]), Ok(fields[1]));
        assert_eq!(screen.enter(fields[3]), Err(Some(Act::SetUp)));
        // A problem the hub had, with no field of its own: over the buttons.
        note.flow.failed("The hub did not answer. Try again");
        let screen = super::screen(&note).unwrap();
        assert!(matches!(screen.parts.last(), Some(Part::Error(_))));
    }

    #[test]
    fn done_asks_once_about_this_computer_s_tasks_then_opens_tasks() {
        let mut note = welcome();
        note.flow.joined("Home", 3);
        let screen = screen(&note).unwrap();
        assert_eq!(screen.back, None);
        assert!(
            screen
                .parts
                .contains(&Part::Title("Connected to Home.".into()))
        );
        assert!(screen.parts.contains(&Part::Note(
            "Move 3 tasks from this device to the hub?".into()
        )));
        assert_eq!(acts(&screen), [Act::Keep, Act::Move]);
        note.flow.moving = None;
        assert_eq!(acts(&super::screen(&note).unwrap()), [Act::Finish]);
        assert_eq!(
            move_words(1, false),
            "Move 1 task from this device to the hub?"
        );
        assert_eq!(
            move_words(2, true),
            "Move 2 tasks from this device to your account?"
        );
    }
}
