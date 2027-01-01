//! A person's own menu, as their hub keeps it for all of their devices (ondaero-hub's docs/navigation.md): the order
//! of their shared spaces, the spaces and lists pinned at the top, and whether the spaces start as they were left.
//! Nobody else's menu changes. Which spaces are unfolded is this computer's own, in a small file beside the tasks.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Which spaces were left unfolded, and by whom.
pub const FILE: &str = "tasks-menu.json";
/// Which pages show their done tasks (`+page`) and which do not (`-page`), where that was chosen for one.
pub const PAGES: &str = "tasks-pages.json";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnMenu {
    pub spaces: Vec<String>,
    pub pinned_spaces: Vec<String>,
    pub pinned_lists: Vec<String>,
    pub remember_open: bool,
}

/// One of its four parts, given anew.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Spaces(Vec<String>),
    PinnedSpaces(Vec<String>),
    PinnedLists(Vec<String>),
    RememberOpen(bool),
}

impl OwnMenu {
    pub fn of(value: &Value) -> Self {
        let ids = |key: &str| {
            value[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect()
        };
        Self {
            spaces: ids("spaces"),
            pinned_spaces: ids("pinned_spaces"),
            pinned_lists: ids("pinned_lists"),
            remember_open: value["remember_open"] == true,
        }
    }

    pub fn take(&mut self, part: Part) {
        match part {
            Part::Spaces(ids) => self.spaces = ids,
            Part::PinnedSpaces(ids) => self.pinned_spaces = ids,
            Part::PinnedLists(ids) => self.pinned_lists = ids,
            Part::RememberOpen(on) => self.remember_open = on,
        }
    }
}

impl Part {
    pub fn same_part(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    pub fn put_in(&self, wire: &mut Value) {
        match self {
            Self::Spaces(ids) => wire["spaces"] = json!(ids),
            Self::PinnedSpaces(ids) => wire["pinned_spaces"] = json!(ids),
            Self::PinnedLists(ids) => wire["pinned_lists"] = json!(ids),
            Self::RememberOpen(on) => wire["remember_open"] = json!(on),
        }
    }
}

/// `ids` with `id` one place up or down; as they were at the end of the way.
pub fn moved(ids: &[String], id: &str, up: bool) -> Vec<String> {
    let mut ids = ids.to_vec();
    if let Some(at) = ids.iter().position(|one| one == id) {
        let beside = if up { at.checked_sub(1) } else { Some(at + 1) };
        if let Some(beside) = beside.filter(|beside| *beside < ids.len()) {
            ids.swap(at, beside);
        }
    }
    ids
}

/// Every word of `words` is in one of `names`.
pub fn named(words: &str, names: &[&str]) -> bool {
    let names = names.join(" ").to_lowercase();
    let words = words.to_lowercase();
    let mut words = words.split_whitespace().peekable();
    words.peek().is_some() && words.all(|word| names.contains(word))
}

#[derive(Serialize, Deserialize)]
struct Kept {
    person: String,
    open: Vec<String>,
}

/// What `person` left in this `file` on this computer.
pub fn load(dir: &Path, file: &str, person: &str) -> Vec<String> {
    std::fs::read(dir.join(file))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Kept>(&bytes).ok())
        .filter(|kept| kept.person == person)
        .map(|kept| kept.open)
        .unwrap_or_default()
}

pub fn save(dir: &Path, file: &str, person: &str, mut open: Vec<String>) {
    open.sort();
    let kept = Kept {
        person: person.to_owned(),
        open,
    };
    let Ok(bytes) = serde_json::to_vec(&kept) else {
        return;
    };
    let beside = dir.join(format!("{file}.{}.tmp", std::process::id()));
    if std::fs::write(&beside, bytes).is_ok() && std::fs::rename(&beside, dir.join(file)).is_err() {
        let _ = std::fs::remove_file(&beside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_one_place_and_stays_at_the_ends() {
        let ids = ["a", "b", "c"].map(str::to_owned);
        assert_eq!(moved(&ids, "b", true), ["b", "a", "c"]);
        assert_eq!(moved(&ids, "b", false), ["a", "c", "b"]);
        assert_eq!(moved(&ids, "a", true), ids);
        assert_eq!(moved(&ids, "c", false), ids);
        assert_eq!(moved(&ids, "z", false), ids);
    }

    #[test]
    fn finds_a_list_by_words_of_its_name_and_its_space() {
        assert!(named("пек IT", &["IT", "Пекарня"]));
        assert!(!named("пек склад", &["IT", "Пекарня"]));
        assert!(!named("  ", &["IT"]));
    }

    #[test]
    fn what_was_left_open_is_the_same_persons_alone() {
        let dir = std::env::temp_dir().join(format!("ondaero-own-menu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        save(&dir, FILE, "anna", vec!["s2".into(), "s1".into()]);
        assert_eq!(load(&dir, FILE, "anna"), ["s1", "s2"]);
        assert!(load(&dir, FILE, "boris").is_empty());
        assert!(load(&dir, PAGES, "anna").is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
