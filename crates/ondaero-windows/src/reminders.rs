// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::io;
use std::path::{Path, PathBuf};

use ondaero_core::reminders::{Reminder, Reminders};
use ondaero_core::todo::{TodoItem, TodoList};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// A reminder is at most a week away (MAX_DELAY_MS in isled's reminders.rs).
pub const MAX_DELAY_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// A list kept in a file: read once at start, written whole after each change.
pub struct Kept<T> {
    path: PathBuf,
    pub value: T,
    /// The file is there but couldn't be read (or put aside): saving would replace what was never seen, so it
    /// waits until Isle starts again (isled's `read_only`).
    read_only: bool,
    /// Nothing was read: there is no file, or not one to be read. An empty list then says nothing of what was removed.
    unread: bool,
}

impl<T: Serialize + DeserializeOwned + Default> Kept<T> {
    /// What `path` holds; none yet, an empty list. One that isn't a list is put aside as `<name>.json.corrupt`
    /// (as isled does), and the list starts empty.
    pub fn load(path: PathBuf) -> Self {
        let (value, read_only, unread) = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(value) => (value, false, false),
                Err(_) => {
                    crate::report::unreadable(&path);
                    let aside = path.with_extension("json.corrupt");
                    (T::default(), std::fs::rename(&path, aside).is_err(), true)
                }
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => (T::default(), false, true),
            Err(_) => {
                crate::report::unreadable(&path);
                (T::default(), true, true)
            }
        };
        Self {
            path,
            value,
            read_only,
            unread,
        }
    }

    /// Writes it to a new file beside the old, then puts that in the old one's place.
    pub fn save(&self) -> io::Result<()> {
        if self.read_only {
            return Ok(());
        }
        write_whole(&self.path, &self.value)
    }
}

/// The to-do list kept in `dir` and the tasks as the server last had them. With the list lost, what the server has is
/// not known to have been here: else each task of it would be taken for one removed here, and deleted for everyone.
pub fn load_todo(dir: &Path) -> (Kept<TodoList>, Kept<crate::sync::Known>) {
    let todo = Kept::<TodoList>::load(dir.join("todo.json"));
    let mut shared = Kept::<crate::sync::Known>::load(dir.join("todo-shared.json"));
    if todo.unread {
        shared.value.clear();
        // The list may be read again at the next start: the two are kept as they belong together.
        shared.read_only |= todo.read_only;
    }
    (todo, shared)
}

/// The list is `person`'s from now on (the hub's id of them). Someone else's from before is put aside in a file of
/// its own with what the server had of it, and comes back with them: what they did not send yet goes to no one else.
/// Whether another list is here now; an error, and nothing may be told of this one.
pub fn turn_to(
    dir: &Path,
    todo: &mut Kept<TodoList>,
    shared: &mut Kept<crate::sync::Known>,
    person: &str,
) -> io::Result<bool> {
    let owner = dir.join("todo-person.json");
    let mut of: Kept<String> = Kept::load(owner);
    if person.is_empty() || of.value == person {
        return Ok(false);
    }
    if of.value.is_empty() {
        of.value = person.to_owned();
        of.save()?;
        return Ok(false);
    }
    if todo.read_only || shared.read_only || of.read_only {
        return Err(io::Error::other("the lists can't be written"));
    }
    let aside = |person: &str| {
        let name: String = person
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        dir.join(format!("todo-of-{name}.json"))
    };
    let old = aside(&of.value);
    // There already: this was begun before and cut short, and the list here may be the next person's.
    if !old.exists() {
        write_whole(&old, &(&todo.value, &shared.value))?;
    }
    let next = aside(person);
    let kept: Kept<(TodoList, crate::sync::Known)> = Kept::load(next.clone());
    if kept.read_only {
        return Err(io::Error::other("the list put aside can't be read"));
    }
    (todo.value, shared.value) = kept.value;
    todo.save()?;
    shared.save()?;
    of.value = person.to_owned();
    of.save()?;
    let _ = std::fs::remove_file(next);
    Ok(true)
}

fn write_whole<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    bytes.push(b'\n');
    let next = path.with_extension("json.new");
    std::fs::write(&next, bytes)?;
    std::fs::rename(next, path)
}

/// A to-do's title holds at most this many characters, as isled's (its todo.rs); a longer one kept from before
/// loads, and shows cut.
pub const MAX_TITLE: usize = 200;
/// The list holds at most this many to-dos, as isled's; more kept from before stay.
pub const MAX_TASKS: usize = 500;
/// A timed reminder's text holds at most this many characters, as isled's (its reminders.rs).
pub const MAX_TEXT: usize = 200;

/// Adds a to-do titled `title` (isled's `Todo1.Add`): its id, or why not, in words for the assistant.
pub fn add_todo(list: &mut TodoList, title: &str) -> Result<u64, String> {
    if title.trim().chars().count() > MAX_TITLE {
        return Err(format!(
            "a to-do's title holds at most {MAX_TITLE} characters"
        ));
    }
    if list.items().len() >= MAX_TASKS {
        return Err(format!(
            "the list holds {MAX_TASKS} to-dos; remove one to add another"
        ));
    }
    list.add(title)
        .ok_or_else(|| "text must say what the to-do is".to_owned())
}

/// What the page says under its field after Enter added nothing there (the field keeps what was typed): the list
/// is full. Those ticked off today still count until the day is over, so only removing one makes room.
pub fn add_refused(list: &TodoList) -> Option<&'static str> {
    (list.items().len() >= MAX_TASKS).then_some("The list is full: remove one to add another")
}

/// Renames to-do `id` (isled's `Todo1.Rename`); whether it was.
pub fn rename_todo(list: &mut TodoList, id: u64, title: &str) -> bool {
    title.trim().chars().count() <= MAX_TITLE && list.rename(id, title)
}

/// What the page lists: those still to do, oldest first (tasks.js's `_update`).
pub fn open(list: &TodoList) -> Vec<TodoItem> {
    let mut open: Vec<TodoItem> = list
        .items()
        .iter()
        .filter(|i| !i.done)
        .map(|item| TodoItem {
            title: item.title.chars().take(MAX_TITLE).collect(),
            ..item.clone()
        })
        .collect();
    open.sort_by_key(|item| item.id);
    open
}

/// The words in the empty page's middle: "All done" while some were ticked off today, else "No reminders".
pub fn empty_words(list: &TodoList) -> &'static str {
    if list.items().iter().any(|item| item.done) {
        "All done"
    } else {
        "No reminders"
    }
}

/// Up to when the reminders of this computer's own tasks were looked at, kept, so that one that came due while the app
/// was off is told of as it starts.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Watch {
    until: i64,
    /// Each task's moment as last seen; none before the first look.
    #[serde(skip)]
    known: Option<Vec<(u32, i64)>>,
}

impl Watch {
    /// The tasks whose moment came since the last look, the earliest first, and whether this is to be kept. One given a
    /// time already past is not among them: only what was waited for rings.
    pub fn look(&mut self, mut moments: Vec<(u32, i64)>, now: i64) -> (Vec<(u32, i64)>, bool) {
        moments.sort_by_key(|(id, at)| (*at, *id));
        if self.until == 0 {
            self.until = now;
        }
        let waited = |one: &(u32, i64)| self.known.as_ref().is_none_or(|known| known.contains(one));
        let rang: Vec<_> = moments
            .iter()
            .filter(|one| one.1 > self.until && one.1 <= now && waited(one))
            .copied()
            .collect();
        let changed = !rang.is_empty() || self.known.as_ref() != Some(&moments);
        self.until = now;
        self.known = Some(moments);
        (rang, changed)
    }

    /// When the next one after `now` is.
    pub fn next(&self, now: i64) -> Option<i64> {
        let known = self.known.iter().flatten();
        known.map(|(_, at)| *at).filter(|at| *at > now).min()
    }
}

/// The timed reminders due at `now`, soonest first.
pub fn due(reminders: &Reminders, now: i64) -> impl Iterator<Item = &Reminder> {
    reminders.items().iter().filter(move |r| r.due_ms <= now)
}

/// When the next timed reminder after `now` is due.
pub fn next_due(reminders: &Reminders, now: i64) -> Option<i64> {
    reminders
        .items()
        .iter()
        .map(|r| r.due_ms)
        .find(|&due| due > now)
}

/// A timed reminder `delay_ms` from `now` (isled's `Reminders1.Add`); none when blank, longer than MAX_TEXT, full,
/// or more than a week away.
pub fn remind(reminders: &mut Reminders, text: &str, delay_ms: i64, now: i64) -> Option<u64> {
    if !(0..=MAX_DELAY_MS).contains(&delay_ms) || text.chars().count() > MAX_TEXT {
        return None;
    }
    reminders.add(text, now + delay_ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_of_this_computer_rings_once_also_after_a_start() {
        let mut watch = Watch::default();
        // The first look ever: what is long past is not told.
        assert_eq!(watch.look(vec![(1, 50), (2, 200)], 100), (vec![], true));
        assert_eq!(watch.next(100), Some(200));
        assert_eq!(watch.look(vec![(1, 50), (2, 200)], 150), (vec![], false));
        // Given a time already past.
        assert_eq!(
            watch.look(vec![(1, 50), (2, 200), (3, 160)], 170),
            (vec![], true)
        );
        assert_eq!(
            watch.look(vec![(1, 50), (2, 200), (3, 160)], 201),
            (vec![(2, 200)], true)
        );
        assert_eq!(watch.look(vec![(2, 200), (4, 300)], 202), (vec![], true));
        // Off as it came due; the tasks have other numbers after a start.
        let kept = serde_json::to_vec(&watch).unwrap();
        let mut watch: Watch = serde_json::from_slice(&kept).unwrap();
        assert_eq!(
            watch.look(vec![(7, 200), (8, 300), (9, 900)], 500),
            (vec![(8, 300)], true)
        );
        assert_eq!(watch.look(vec![(7, 200), (8, 300)], 501), (vec![], true));
    }

    #[test]
    fn to_dos_and_reminders_hold_what_isled_s_do() {
        let mut list = TodoList::default();
        assert!(add_todo(&mut list, &"\u{df}".repeat(MAX_TITLE + 1)).is_err());
        let id = add_todo(&mut list, &"\u{df}".repeat(MAX_TITLE)).unwrap();
        assert!(!rename_todo(&mut list, id, &"x".repeat(MAX_TITLE + 1)));
        assert!(add_todo(&mut list, " ").is_err());
        for n in 1..MAX_TASKS {
            add_todo(&mut list, &format!("task {n}")).unwrap();
        }
        assert_eq!(
            add_todo(&mut list, "one more").unwrap_err(),
            "the list holds 500 to-dos; remove one to add another"
        );
        // The page says why under its field, which keeps what was typed; room again, it says nothing.
        assert_eq!(
            add_refused(&list),
            Some("The list is full: remove one to add another")
        );
        assert!(list.remove(id));
        assert_eq!(add_refused(&list), None);
        // A longer title kept from before (an older Isle's file) loads, and shows cut.
        let old: TodoList = serde_json::from_str(&format!(
            r#"{{"items":[{{"id":1,"title":"{}","done":false}}],"next_id":1}}"#,
            "y".repeat(5000)
        ))
        .unwrap();
        assert_eq!(old.items()[0].title.len(), 5000);
        assert_eq!(open(&old)[0].title.chars().count(), MAX_TITLE);
        let mut reminders = Reminders::default();
        assert_eq!(
            remind(&mut reminders, &"z".repeat(MAX_TEXT + 1), 1000, 0),
            None
        );
        assert!(remind(&mut reminders, &"z".repeat(MAX_TEXT), 1000, 0).is_some());
    }

    #[test]
    fn another_person_s_list_is_put_aside_and_comes_back_with_them() {
        use crate::sync::{SentTasks, task_changes};
        let dir = scratch("turned-list");
        let (mut todo, mut shared) = load_todo(&dir);
        add_todo(&mut todo.value, "Before any account").unwrap();
        // The first to sign in has what was here.
        assert!(!turn_to(&dir, &mut todo, &mut shared, "anna").unwrap());
        assert!(!turn_to(&dir, &mut todo, &mut shared, "").unwrap());
        assert_eq!(todo.value.items().len(), 1);
        // The next has nothing of it to send.
        assert!(turn_to(&dir, &mut todo, &mut shared, "boris").unwrap());
        assert!(todo.value.items().is_empty());
        let out = task_changes(
            &mut todo.value,
            &shared.value,
            &mut SentTasks::new(),
            9,
            || unreachable!(),
        );
        assert!(out.is_empty(), "{out:?}");
        add_todo(&mut todo.value, "Of Boris").unwrap();
        // Started again, it is still Boris's; and Anna's comes back with her.
        todo.save().unwrap();
        let (mut todo, mut shared) = load_todo(&dir);
        assert!(!turn_to(&dir, &mut todo, &mut shared, "boris").unwrap());
        assert!(turn_to(&dir, &mut todo, &mut shared, "anna").unwrap());
        let titles: Vec<_> = todo
            .value
            .items()
            .iter()
            .map(|i| i.title.as_str())
            .collect();
        assert_eq!(titles, ["Before any account"]);
        assert!(turn_to(&dir, &mut todo, &mut shared, "boris").unwrap());
        assert_eq!(todo.value.items()[0].title, "Of Boris");
    }

    #[test]
    fn a_lost_list_deletes_nothing_for_the_others() {
        use crate::sync::{SentTasks, take_tasks, task_changes, task_of};
        let there = [
            task_of(&serde_json::json!({"id": "a", "title": "A", "done": false, "updated_ms": 5})),
            task_of(&serde_json::json!({"id": "b", "title": "B", "done": false, "updated_ms": 5})),
        ]
        .map(Option::unwrap);
        for damage in [None, Some(""), Some("{\"items\":[{\"id\"")] {
            let dir = scratch("lost-list");
            let (mut todo, mut shared) = load_todo(&dir);
            let mut sent = SentTasks::new();
            take_tasks(
                &mut todo.value,
                &there,
                true,
                &mut shared.value,
                &mut sent,
                0,
            );
            todo.save().unwrap();
            shared.save().unwrap();
            // The computer lost power as the list was written; or someone took the file away.
            match damage {
                None => std::fs::remove_file(dir.join("todo.json")).unwrap(),
                Some(text) => std::fs::write(dir.join("todo.json"), text).unwrap(),
            }
            let (mut todo, mut shared) = load_todo(&dir);
            assert!(todo.value.items().is_empty());
            take_tasks(
                &mut todo.value,
                &there,
                true,
                &mut shared.value,
                &mut sent,
                0,
            );
            assert_eq!(todo.value.items().len(), 2);
            let out = task_changes(
                &mut todo.value,
                &shared.value,
                &mut sent,
                9,
                || unreachable!(),
            );
            assert!(out.is_empty(), "{out:?}");
            // Emptied by the person, it is told.
            for id in todo.value.items().iter().map(|i| i.id).collect::<Vec<_>>() {
                todo.value.remove(id);
            }
            todo.save().unwrap();
            shared.save().unwrap();
            let (mut todo, shared) = load_todo(&dir);
            let out = task_changes(
                &mut todo.value,
                &shared.value,
                &mut sent,
                9,
                || unreachable!(),
            );
            assert_eq!(out.len(), 2);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A fresh, empty folder for one test.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "isle-windows-reminders-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_list_is_saved_and_read_back() {
        let dir = scratch("saved");
        let path = dir.join("todo.json");
        let mut kept = Kept::<TodoList>::load(path.clone());
        assert!(kept.value.items().is_empty());
        kept.value.add("Water the plants");
        kept.save().unwrap();
        // Nothing left beside it.
        assert!(!dir.join("todo.json.new").exists());
        let again = Kept::<TodoList>::load(path);
        assert_eq!(again.value.items()[0].title, "Water the plants");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn isled_s_files_read_as_they_are() {
        let dir = scratch("isled");
        let path = dir.join("reminders.json");
        std::fs::write(
            &path,
            r#"{"items":[{"id":4,"text":"Tea","due_ms":1000}],"next_id":4}"#,
        )
        .unwrap();
        let kept = Kept::<Reminders>::load(path);
        assert_eq!(kept.value.items()[0].text, "Tea");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_broken_file_is_put_aside_not_overwritten() {
        let dir = scratch("broken");
        let path = dir.join("todo.json");
        std::fs::write(&path, "{ not a list").unwrap();
        let mut kept = Kept::<TodoList>::load(path.clone());
        assert!(kept.value.items().is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.join("todo.json.corrupt")).unwrap(),
            "{ not a list"
        );
        // The bug report says so.
        assert!(crate::report::troubles().iter().any(|line| {
            line.ends_with("todo.json couldn\u{2019}t be read; Ondaero started without it")
        }));
        kept.value.add("New");
        kept.save().unwrap();
        assert_eq!(Kept::<TodoList>::load(path).value.items().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_page_lists_what_is_still_to_do_oldest_first() {
        let mut list = TodoList::default();
        let first = list.add("First").unwrap();
        let second = list.add("Second").unwrap();
        list.add("Third");
        assert_eq!(empty_words(&list), "No reminders");
        list.set_done(second, true, 5);
        let titles: Vec<String> = open(&list).into_iter().map(|i| i.title).collect();
        assert_eq!(titles, ["First", "Third"]);
        assert_eq!(empty_words(&list), "All done");
        list.remove(first);
        list.set_done(second, false, 6);
        assert_eq!(empty_words(&list), "No reminders");
    }

    #[test]
    fn timed_reminders_come_due_in_turn() {
        let mut reminders = Reminders::default();
        let now = 10_000;
        let tea = remind(&mut reminders, "Tea", 60_000, now).unwrap();
        let call = remind(&mut reminders, "Call", 0, now).unwrap();
        assert_eq!(remind(&mut reminders, "Later", MAX_DELAY_MS + 1, now), None);
        assert_eq!(remind(&mut reminders, "Before", -1, now), None);
        let due_now: Vec<u64> = due(&reminders, now).map(|r| r.id).collect();
        assert_eq!(due_now, [call]);
        assert_eq!(next_due(&reminders, now), Some(now + 60_000));
        reminders.dismiss(call);
        assert_eq!(
            due(&reminders, now + 60_000).next().map(|r| r.id),
            Some(tea)
        );
        assert_eq!(next_due(&reminders, now + 60_000), None);
    }
}
