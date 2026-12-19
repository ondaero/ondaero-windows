// SPDX-License-Identifier: GPL-3.0-or-later

//! Files between people who share a space or a board (the hub's docs/protocol.md, "Files to other people"): the
//! offers to and from this person as the hub tells them, and the words for how each stands. A file is taken only
//! after a yes here; names and places are other people's words, shown as text.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

/// The cloud hub's most for one file.
pub const MOST: u64 = 25 * 1024 * 1024;

/// Words for a person go as a small text file called this: an Ondaero that knows it shows the words and puts them on
/// the clipboard, any other saves an ordinary file.
pub const TEXT_NAME: &str = "ondaero-text.txt";
/// The most of them, in bytes.
pub const TEXT_MOST: usize = ondaero_core::clipboard::MAX_TEXT_BYTES;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Offered,
    Accepted,
    Done,
    Declined,
    Cancelled,
    Expired,
}

/// What a person answers to an offer, as the hub's path names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Decline,
    /// Declined, and no more taken from its sender.
    Block,
    /// The sender takes it back.
    Cancel,
}

impl Answer {
    pub fn path(self) -> &'static str {
        match self {
            Self::Decline => "decline",
            Self::Block => "block",
            Self::Cancel => "cancel",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub incoming: bool,
    /// The other person: the sender of one that comes, who gets one that goes.
    pub person: String,
    pub person_name: String,
    pub place: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
    /// Its name says it runs something when opened.
    pub executable: bool,
    pub status: Status,
    /// The device that said yes: it alone can fetch the file.
    pub device: String,
}

/// A name or a place as it is shown: without the marks that turn text around ("photo\u{202e}gnp.exe").
pub fn plain(words: &str) -> String {
    words
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

impl Item {
    pub fn of(wire: &Value) -> Option<Self> {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let id = text(&wire["id"]);
        let incoming = wire["incoming"].as_bool()?;
        let other = &wire[if incoming { "from" } else { "to" }];
        if id.is_empty() {
            return None;
        }
        Some(Self {
            id,
            incoming,
            person: text(&other["person_id"]),
            person_name: plain(&text(&other["name"])),
            place: plain(&text(&wire["place"])),
            name: plain(&text(&wire["name"])),
            size: wire["size"].as_u64().unwrap_or(0),
            sha256: text(&wire["sha256"]),
            executable: wire["executable"] == true,
            status: match wire["status"].as_str()? {
                "offered" => Status::Offered,
                "accepted" => Status::Accepted,
                "done" => Status::Done,
                "declined" => Status::Declined,
                "cancelled" => Status::Cancelled,
                "expired" => Status::Expired,
                _ => return None,
            },
            device: text(&wire["device_id"]),
        })
    }

    /// Words rather than a file.
    pub fn is_text(&self) -> bool {
        self.name == TEXT_NAME && self.size <= TEXT_MOST as u64
    }

    /// Waits for this person's yes or no.
    pub fn waits(&self) -> bool {
        self.incoming && self.status == Status::Offered
    }
}

/// The first of some words, on one line: for an alert and the list.
pub fn glimpse(words: &str, most: usize) -> String {
    let mut line = words
        .split_whitespace()
        .map(plain)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if line.chars().count() > most {
        line = line.chars().take(most).collect::<String>() + "\u{2026}";
    }
    line
}

/// A number that stands for an id on screen: it stays the same when the list around it changes, so a click never
/// lands on another person or file.
pub fn key(id: &str) -> u64 {
    id.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[derive(Debug, Clone, Default)]
pub struct Book {
    /// The hub passes files between people (an older one does not).
    pub ready: bool,
    /// This device, as the hub knows it.
    me: String,
    /// The newest first.
    pub items: Vec<Item>,
    /// Who this person takes no files from: id and name.
    pub blocked: Vec<(String, String)>,
    /// Files on their way to the hub: the file's name, and who gets it.
    pub sending: Vec<(u64, String, String)>,
    /// Those of them the island tells of (sent from its Shelf).
    pub aloud: HashSet<u64>,
    /// The last of their numbers.
    last: u64,
    /// Transfers being answered or fetched here now.
    pub busy: HashSet<String>,
    /// Words received since Ondaero started, by their transfer: kept nowhere else.
    pub texts: HashMap<String, String>,
    /// How the last thing asked went, if it did not go.
    pub trouble: Option<&'static str>,
    /// Offers the island has told of already.
    told: HashSet<String>,
}

impl Book {
    /// All of it, as the hub connects.
    pub fn welcome(&mut self, message: &Value) {
        self.ready = message["team_capabilities"]["people_transfers"] == true;
        self.me = message["you"]["id"].as_str().unwrap_or_default().to_owned();
        self.items = message["transfers"]
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .filter_map(Item::of)
            .collect();
        if !self.ready {
            self.items.clear();
        }
    }

    /// One as it stands now.
    pub fn put(&mut self, wire: &Value) {
        let Some(item) = Item::of(wire) else { return };
        match self.items.iter_mut().find(|known| known.id == item.id) {
            Some(known) => *known = item,
            None => self.items.insert(0, item),
        }
    }

    /// The offers the island has not told of yet, the oldest first; told from now on.
    pub fn news(&mut self) -> Vec<Item> {
        let told = &mut self.told;
        self.items
            .iter()
            .rev()
            .filter(|item| item.waits() && told.insert(item.id.clone()))
            .cloned()
            .collect()
    }

    /// A number for a file on its way to the hub, never given before.
    pub fn number(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    pub fn waiting(&self) -> usize {
        self.items.iter().filter(|item| item.waits()).count()
    }

    pub fn by_key(&self, at: u64) -> Option<&Item> {
        self.items.iter().find(|item| key(&item.id) == at)
    }

    /// Said yes to on this computer, and not fetched yet.
    pub fn here(&self, item: &Item) -> bool {
        item.incoming
            && item.status == Status::Accepted
            && !self.me.is_empty()
            && item.device == self.me
    }

    /// How `item` stands, in words; none for an offer that waits for this person (its buttons say it).
    pub fn words(&self, item: &Item) -> Option<&'static str> {
        Some(match (item.status, item.incoming) {
            (Status::Offered, true) => return None,
            (Status::Offered, false) => "Waiting for an answer",
            (Status::Accepted, true) if self.here(item) => "Accepted, not downloaded yet",
            (Status::Accepted, true) => "Accepted on another of your devices",
            (Status::Accepted, false) => "Accepted, being downloaded",
            (Status::Done, _) => "Received",
            (Status::Declined, _) => "Declined",
            (Status::Cancelled, _) => "Taken back or no longer available",
            (Status::Expired, _) => "Not answered in time",
        })
    }

    pub fn blocks(&mut self, people: &Value) {
        self.blocked = people
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|person| {
                Some((
                    person["person_id"].as_str()?.to_owned(),
                    plain(person["name"].as_str().unwrap_or_default()),
                ))
            })
            .collect();
    }
}

/// Why the hub did not take a file for someone (its status; 0: it was not reached).
pub fn not_sent(status: u16) -> &'static str {
    match status {
        0 => "The hub could not be reached. Try again when it is back.",
        403 => "This person does not take files from you.",
        404 => "You share no space or board with this person any more.",
        413 => "The file is larger than 25 MB, or the account has no room left for it.",
        429 => "Too many files are waiting. Try again later.",
        _ => "The hub did not take the file.",
    }
}

/// Why an answer to an offer did not go.
pub fn not_answered(status: u16) -> &'static str {
    match status {
        0 => "The hub could not be reached. Try again when it is back.",
        404 | 409 => "This file was answered already or is no longer available.",
        _ => "The hub did not do it. Try again later.",
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn wire(id: &str, incoming: bool, status: &str) -> Value {
        json!({"id": id, "incoming": incoming, "from": {"person_id": "olga", "name": "Olga"},
               "to": {"person_id": "ana", "name": "Ana"}, "place": "Team", "name": "plan.pdf", "size": 5,
               "sha256": "ab", "executable": false, "status": status, "created_ms": 1, "expires_ms": 2})
    }

    fn welcome(transfers: Value) -> Value {
        json!({"t": "welcome", "you": {"id": "pc"}, "team_capabilities": {"people_transfers": true},
               "transfers": transfers})
    }

    #[test]
    fn the_list_comes_with_the_welcome_the_newest_first() {
        let mut book = Book::default();
        book.welcome(&welcome(json!([
            wire("a", true, "offered"),
            wire("b", false, "offered")
        ])));
        assert!(book.ready);
        assert_eq!(
            book.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );
        assert_eq!(book.items[0].person_name, "Ana");
        assert_eq!(book.items[1].person_name, "Olga");
        assert_eq!(book.waiting(), 1);
    }

    #[test]
    fn an_older_hub_has_none_of_it() {
        let mut book = Book::default();
        book.welcome(&json!({"t": "welcome", "team_capabilities": {"team": true}}));
        assert!(!book.ready && book.items.is_empty());
    }

    #[test]
    fn an_offer_is_told_once_even_as_the_line_comes_back() {
        let mut book = Book::default();
        book.welcome(&welcome(json!([
            wire("a", true, "offered"),
            wire("mine", false, "offered")
        ])));
        assert_eq!(book.news().len(), 1);
        book.welcome(&welcome(json!([wire("a", true, "offered")])));
        assert!(book.news().is_empty());
        book.put(&wire("b", true, "offered"));
        assert_eq!(book.news()[0].id, "b");
        book.put(&wire("b", true, "declined"));
        assert_eq!(book.waiting(), 1);
        assert!(book.news().is_empty());
    }

    #[test]
    fn only_the_computer_that_said_yes_fetches() {
        let mut book = Book::default();
        book.welcome(&welcome(json!([])));
        let mut accepted = wire("a", true, "accepted");
        accepted["device_id"] = json!("phone");
        book.put(&accepted);
        assert!(!book.here(&book.items[0]));
        assert_eq!(
            book.words(&book.items[0]),
            Some("Accepted on another of your devices")
        );
        accepted["device_id"] = json!("pc");
        book.put(&accepted);
        assert!(book.here(&book.items[0]));
        assert_eq!(book.items.len(), 1);
    }

    #[test]
    fn a_name_cannot_turn_its_ending_around() {
        let mut tricky = wire("a", true, "offered");
        tricky["name"] = json!("photo\u{202e}gnp.exe");
        assert_eq!(Item::of(&tricky).unwrap().name, "photognp.exe");
    }

    #[test]
    fn words_go_by_their_file_s_name_and_size() {
        let mut words = wire("a", true, "offered");
        words["name"] = json!(TEXT_NAME);
        assert!(Item::of(&words).unwrap().is_text());
        words["size"] = json!(TEXT_MOST + 1);
        assert!(!Item::of(&words).unwrap().is_text());
        assert!(!Item::of(&wire("b", true, "offered")).unwrap().is_text());
        assert_eq!(glimpse(" a\n\u{202e} b  c", 9), "a b c");
        assert_eq!(glimpse("abcdef", 3), "abc\u{2026}");
    }

    #[test]
    fn a_click_s_number_belongs_to_its_file() {
        let mut book = Book::default();
        book.put(&wire("a", true, "offered"));
        let at = key("a");
        book.put(&wire("b", true, "offered"));
        assert_eq!(book.by_key(at).unwrap().id, "a");
        assert!(book.by_key(key("gone")).is_none());
    }
}
