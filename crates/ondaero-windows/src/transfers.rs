// SPDX-License-Identifier: GPL-3.0-or-later

//! Files sent to and received from the other devices: each one's way, its progress while it goes, and the last ones
//! kept in transfers.json for the Shelf's Transfers tab.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// How many finished transfers are kept.
pub const KEPT: usize = 30;
const FILE: &str = "transfers.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Way {
    Out,
    In,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Going,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transfer {
    /// Its own number on this computer.
    pub key: u64,
    pub way: Way,
    pub name: String,
    /// The other device's name.
    pub peer: String,
    pub size: u64,
    #[serde(default)]
    pub done: u64,
    pub state: State,
    /// Where a received file was saved.
    #[serde(default)]
    pub path: String,
    /// When it started, in seconds since 1970.
    pub at: u64,
    /// Bytes a second, while it goes.
    #[serde(skip)]
    pub rate: f64,
}

impl Transfer {
    /// How far it is, 0 to 1.
    pub fn fraction(&self) -> f64 {
        match self.state {
            State::Done => 1.0,
            _ if self.size == 0 => 0.0,
            _ => (self.done as f64 / self.size as f64).clamp(0.0, 1.0),
        }
    }

    /// Its share done as a figure ("42%").
    pub fn percent(&self) -> String {
        format!("{}%", (self.fraction() * 100.0).floor() as u32)
    }
}

#[derive(Debug, Default)]
pub struct Transfers {
    /// The newest first.
    pub list: Vec<Transfer>,
}

impl Transfers {
    /// The ones kept in `dir`; one still going when the app stopped did not finish.
    pub fn load(dir: &Path) -> Self {
        let mut list: Vec<Transfer> = std::fs::read_to_string(dir.join(FILE))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        for transfer in &mut list {
            if transfer.state == State::Going {
                transfer.state = State::Failed;
            }
        }
        list.truncate(KEPT);
        Self { list }
    }

    pub fn save(&self, dir: &Path) {
        if let Ok(text) = serde_json::to_string_pretty(&self.list) {
            let _ = std::fs::write(dir.join(FILE), text);
        }
    }

    /// `transfer` as now: in place of the one with its key, else the newest. Whether it has just finished.
    pub fn update(&mut self, transfer: Transfer) -> bool {
        let finished = transfer.state != State::Going;
        match self.list.iter_mut().find(|t| t.key == transfer.key) {
            Some(known) => {
                let was_going = known.state == State::Going;
                *known = transfer;
                was_going && finished
            }
            None => {
                self.list.insert(0, transfer);
                self.list.truncate(KEPT);
                finished
            }
        }
    }

    /// Only those still going stay.
    pub fn clear(&mut self) {
        self.list.retain(|t| t.state == State::Going);
    }
}

/// A size as people read it: "512 B", "3.4 KB", "12 MB", "1.2 GB".
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if value < 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// "3.4 MB of 12 MB · 2.1 MB/s", while it goes.
pub fn progress_text(transfer: &Transfer) -> String {
    let mut text = format!(
        "{} of {}",
        size_text(transfer.done),
        size_text(transfer.size)
    );
    if transfer.rate >= 1.0 {
        text.push_str(&format!(" \u{b7} {}/s", size_text(transfer.rate as u64)));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transfer(key: u64, state: State) -> Transfer {
        Transfer {
            key,
            way: Way::Out,
            name: "a.pdf".into(),
            peer: "Laptop".into(),
            size: 2000,
            done: 500,
            state,
            path: String::new(),
            at: 0,
            rate: 0.0,
        }
    }

    #[test]
    fn sizes_read_as_people_say_them() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(3_400), "3.4 KB");
        assert_eq!(size_text(12_000_000), "12 MB");
        assert_eq!(size_text(1_200_000_000), "1.2 GB");
    }

    #[test]
    fn a_transfer_updates_in_place_and_says_when_it_finished() {
        let mut transfers = Transfers::default();
        assert!(!transfers.update(transfer(1, State::Going)));
        assert!(!transfers.update(transfer(2, State::Going)));
        assert_eq!(transfers.list[0].key, 2);
        assert!(transfers.update(transfer(1, State::Done)));
        assert!(!transfers.update(transfer(1, State::Done)));
        assert_eq!(transfers.list.len(), 2);
        assert_eq!(transfers.list[1].fraction(), 1.0);
        transfers.clear();
        assert_eq!(transfers.list.len(), 1);
        assert_eq!(transfers.list[0].state, State::Going);
    }

    #[test]
    fn progress_reads_with_its_rate() {
        let mut going = transfer(1, State::Going);
        assert_eq!(going.percent(), "25%");
        going.rate = 2_100_000.0;
        assert_eq!(progress_text(&going), "500 B of 2.0 KB \u{b7} 2.1 MB/s");
    }

    #[test]
    fn kept_ones_that_were_going_failed() {
        let dir = std::env::temp_dir().join(format!("ondaero-transfers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut transfers = Transfers::default();
        transfers.update(transfer(7, State::Going));
        transfers.save(&dir);
        let loaded = Transfers::load(&dir);
        assert_eq!(loaded.list[0].state, State::Failed);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
