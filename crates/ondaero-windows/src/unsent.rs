// SPDX-License-Identifier: GPL-3.0-or-later

//! What was changed here in the hub's lists and the hub has not yet said it has: kept in
//! `%APPDATA%\Ondaero\tasks-unsent.json`, so it outlives the line going down and the app closing. The planner makes
//! it (`Board::unsent`) and puts it back over what the hub says on connecting (`Board::hub_welcome`).

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The file's name, beside the settings.
pub const FILE: &str = "tasks-unsent.json";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Unsent {
    /// Whose changes: they never go to another person's hub.
    pub person: String,
    pub lists: Vec<UnsentList>,
    pub tasks: Vec<UnsentTask>,
    /// Tasks deleted here.
    pub deleted: Vec<Deleted>,
    /// Lists deleted here.
    pub deleted_lists: Vec<Deleted>,
    /// Comments written here, as the hub's put has them.
    pub comments: Vec<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnsentList {
    /// The list as the hub's put has it.
    pub list: Value,
    /// Made here, never seen at the hub; else what of it was changed.
    pub new: bool,
    pub name: bool,
    pub columns: bool,
    /// When it was sent just as it is here (the hub may have it then).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnsentTask {
    /// The task as the hub's put has it.
    pub task: Value,
    /// Made here, never seen at the hub.
    pub new: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Deleted {
    pub id: String,
    /// When: of a list, when it was deleted; of a task, when that was sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<i64>,
}

impl Unsent {
    pub fn is_empty(&self) -> bool {
        self.lists.is_empty()
            && self.tasks.is_empty()
            && self.deleted.is_empty()
            && self.deleted_lists.is_empty()
            && self.comments.is_empty()
    }
}

/// The file in `dir`; none if there is none or it can't be read.
pub fn load(dir: &Path) -> Option<Unsent> {
    let text = std::fs::read_to_string(dir.join(FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

/// `unsent` written whole or not at all; `None` removes the file (the hub has everything).
pub fn save(dir: &Path, unsent: Option<&Unsent>) -> std::io::Result<()> {
    let bytes = unsent
        .map(serde_json::to_vec_pretty)
        .transpose()
        .map_err(std::io::Error::other)?;
    crate::local_tasks::write(dir, FILE, bytes.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_comes_back_as_it_was_and_goes_once_the_hub_has_all() {
        let dir = std::env::temp_dir().join(format!("ondaero-unsent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(load(&dir), None);
        let unsent = Unsent {
            person: "p1".into(),
            tasks: vec![UnsentTask {
                task: serde_json::json!({"id": "t1", "title": "Молоко"}),
                new: true,
                sent_ms: Some(5),
            }],
            ..Unsent::default()
        };
        save(&dir, Some(&unsent)).unwrap();
        assert_eq!(load(&dir), Some(unsent));
        save(&dir, None).unwrap();
        assert_eq!(load(&dir), None);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
