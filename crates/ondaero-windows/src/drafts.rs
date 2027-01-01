// SPDX-License-Identifier: GPL-3.0-or-later

//! What was typed and not added yet, and files that have not reached their tasks: kept in
//! `%APPDATA%\Ondaero\tasks-drafts.json`, so the app closing loses neither. The planner makes it (`Board::drafts`) and
//! puts it back once the lists are here (`Board::take_drafts`).

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The file's name, beside the settings.
pub const FILE: &str = "tasks-drafts.json";

/// Where a draft was being typed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Place {
    /// The field: "step", "column c1"…
    pub what: String,
    pub list: Option<u32>,
    pub task: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Drafts {
    /// Whose: what was typed for one person's hub is not shown to another.
    pub person: String,
    pub words: Vec<Words>,
    pub files: Vec<Sending>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Words {
    pub what: String,
    /// The list's hub id, or its name where it is this computer's own.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub list: String,
    /// The task's hub id.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub task: String,
    /// Of this computer's own tasks: no hub has a part in it.
    pub own: bool,
    pub text: String,
}

/// A file on its way to a task.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sending {
    pub task: String,
    pub path: std::path::PathBuf,
    pub note: bool,
    pub size: u64,
    /// Why it did not get there; none while it waits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Vec<String>>,
}

impl Drafts {
    pub fn is_empty(&self) -> bool {
        self.words.is_empty() && self.files.is_empty()
    }

    /// Only what no hub has a part in.
    pub fn own(mut self) -> Self {
        self.person.clear();
        self.words.retain(|words| words.own);
        self.files.clear();
        self
    }
}

/// The file in `dir`, as `local_tasks::read` reads it.
pub fn load(dir: &Path) -> std::io::Result<Option<Drafts>> {
    crate::local_tasks::read(&dir.join(FILE))
}

/// `drafts` written whole or not at all; none left removes the file.
pub fn save(dir: &Path, drafts: &Drafts) -> std::io::Result<()> {
    let bytes = (!drafts.is_empty())
        .then(|| serde_json::to_vec_pretty(drafts))
        .transpose()
        .map_err(std::io::Error::other)?;
    crate::local_tasks::write(dir, FILE, bytes.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_comes_back_as_it_was_and_goes_with_the_last_draft() {
        let dir = std::env::temp_dir().join(format!("ondaero-drafts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(load(&dir).unwrap(), None);
        let words = |own| Words {
            what: "new".into(),
            list: "Дом".into(),
            own,
            text: "Молоко".into(),
            ..Words::default()
        };
        let drafts = Drafts {
            person: "p1".into(),
            words: vec![words(true), words(false)],
            files: vec![Sending {
                task: "t1".into(),
                path: "a.txt".into(),
                failed: Some(1),
                before: Some(vec!["f1".into()]),
                ..Sending::default()
            }],
        };
        save(&dir, &drafts).unwrap();
        assert_eq!(load(&dir).unwrap(), Some(drafts.clone()));
        let own = drafts.own();
        assert_eq!(
            (own.person.as_str(), &own.words[..]),
            ("", &[words(true)][..])
        );
        assert!(own.files.is_empty());
        save(&dir, &Drafts::default()).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
