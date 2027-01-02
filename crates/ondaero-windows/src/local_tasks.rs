// SPDX-License-Identifier: GPL-3.0-or-later

//! Tasks without a hub (onboarding-spec.md, C9): this computer's own lists and tasks, kept in
//! `%APPDATA%\Ondaero\tasks-local.json` with an atomic write. The planner shows them in a space of their own,
//! "This computer" (planner.rs, `LOCAL_SPACE`); on joining a hub they can move there.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The file's name, beside the settings.
pub const FILE: &str = "tasks-local.json";

/// What the file holds: its version, and the lists with their tasks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalFile {
    pub version: u32,
    pub lists: Vec<LocalList>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalList {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub board_view: Option<bool>,
    pub name: String,
    pub tasks: Vec<LocalTask>,
}

/// A task as the hub would hold it, without what only a hub gives (an id, people, files).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalTask {
    pub title: String,
    pub note: String,
    pub done: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done_at_ms: Option<i64>,
    /// `YYYY-MM-DD`, and `HH:MM`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_day: Option<String>,
    /// `YYYY-MM-DDTHH:MM` on the clock here, and `daily`, `weekly`, `monthly` or `yearly`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remind_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remind_repeat: Option<String>,
    pub pinned: bool,
    pub tags: Vec<String>,
    pub subtasks: Vec<LocalSubtask>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalSubtask {
    pub title: String,
    pub done: bool,
}

impl LocalFile {
    #[cfg(test)]
    pub fn tasks(&self) -> usize {
        self.lists.iter().map(|list| list.tasks.len()).sum()
    }
}

pub fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// The file in `dir`, as `read` reads it.
pub fn load(dir: &Path) -> std::io::Result<Option<LocalFile>> {
    read(&path(dir))
}

/// What the file at `path` holds; none if there is none. One that isn't what it should be is put aside as
/// `<name>.json.corrupt` (as reminders.rs does), and there is none then. An error: it is there and couldn't be read
/// (or put aside), so it is not to be written over.
pub fn read<T: serde::de::DeserializeOwned>(path: &Path) -> std::io::Result<Option<T>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            crate::report::unreadable(path);
            return Err(error);
        }
    };
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    match serde_json::from_slice(text) {
        Ok(value) => Ok(Some(value)),
        Err(_) => {
            crate::report::unreadable(path);
            std::fs::rename(path, path.with_extension("json.corrupt"))?;
            Ok(None)
        }
    }
}

/// `file` written whole or not at all: to a file beside it first, then put in its place. `None` removes it (the tasks
/// moved to a hub).
pub fn save(dir: &Path, file: Option<&LocalFile>) -> std::io::Result<()> {
    let bytes = file
        .map(|file| {
            let mut saved = file.clone();
            saved.version = 1;
            serde_json::to_vec_pretty(&saved)
        })
        .transpose()
        .map_err(std::io::Error::other)?;
    write(dir, FILE, bytes.as_deref())
}

/// The file `name` in `dir` written whole or not at all; `None` removes it.
pub fn write(dir: &Path, name: &str, bytes: Option<&[u8]>) -> std::io::Result<()> {
    let target = dir.join(name);
    let Some(bytes) = bytes else {
        return match std::fs::remove_file(&target) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    };
    let temporary = dir.join(format!("{name}.{}.tmp", std::process::id()));
    let written = (|| {
        use std::io::Write;
        let mut out = std::fs::File::create(&temporary)?;
        out.write_all(bytes)?;
        out.sync_all()
    })();
    if let Err(error) = written.and_then(|()| std::fs::rename(&temporary, &target)) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of the test's own, removed however it ends.
    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn scratch(name: &str) -> Scratch {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "ondaero-local-{name}-{}-{nanos:x}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    #[test]
    fn local_tasks_are_saved_whole_and_read_back() {
        let dir = scratch("save");
        assert_eq!(load(&dir.0).unwrap(), None);
        let file = LocalFile {
            version: 0,
            lists: vec![LocalList {
                board_view: None,
                name: "Tasks".into(),
                tasks: vec![LocalTask {
                    title: "Milk".into(),
                    note: "2 l".into(),
                    due_date: Some("2026-12-18".into()),
                    due_time: Some("09:30".into()),
                    tags: vec!["shop".into()],
                    subtasks: vec![LocalSubtask {
                        title: "Bag".into(),
                        done: true,
                    }],
                    ..LocalTask::default()
                }],
            }],
        };
        save(&dir.0, Some(&file)).unwrap();
        let back = load(&dir.0).unwrap().unwrap();
        assert_eq!(back.version, 1);
        assert_eq!(back.lists, file.lists);
        assert_eq!(back.tasks(), 1);
        // No file left beside it.
        let names: Vec<_> = std::fs::read_dir(&dir.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, [std::ffi::OsString::from(FILE)]);
        // Written again over it, then removed.
        save(&dir.0, Some(&LocalFile::default())).unwrap();
        assert_eq!(load(&dir.0).unwrap().unwrap().tasks(), 0);
        save(&dir.0, None).unwrap();
        save(&dir.0, None).unwrap();
        assert_eq!(load(&dir.0).unwrap(), None);
    }

    #[test]
    fn a_file_from_a_newer_app_is_read_for_what_it_has() {
        let dir = scratch("newer");
        std::fs::write(
            path(&dir.0),
            "\u{feff}{\"version\": 2, \"lists\": [{\"name\": \"Tasks\", \"colour\": 3, \"tasks\": [{\"title\": \"A\", \"later\": 1}]}]}",
        )
        .unwrap();
        let file = load(&dir.0).unwrap().unwrap();
        assert_eq!(file.lists[0].tasks[0].title, "A");
    }

    #[test]
    fn a_damaged_file_is_put_aside_and_one_not_read_is_left_alone() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = scratch("damaged");
        let damaged = "{\"version\": 1, \"lists\": [{\"name\": \"Tasks\", \"tas";
        std::fs::write(path(&dir.0), damaged).unwrap();
        assert_eq!(load(&dir.0).unwrap(), None);
        // The first change after it takes nothing with it.
        save(&dir.0, Some(&LocalFile::default())).unwrap();
        let aside = std::fs::read_to_string(dir.0.join("tasks-local.json.corrupt")).unwrap();
        assert_eq!(aside, damaged);
        // Held by another program: there, but not read.
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path(&dir.0))
            .unwrap();
        assert!(load(&dir.0).is_err());
        drop(held);
        assert!(load(&dir.0).unwrap().is_some());
    }
}
