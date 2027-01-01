// SPDX-License-Identifier: GPL-3.0-or-later

//! Files on their way from this computer to tasks: one after another, each with how much of it has gone. One that did
//! not get there stays until it is sent again or let go.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::drafts::Sending;
use crate::people_files::MOST;
use crate::planner::{Ask, Attachment};

/// Set while a file goes: it is to stop.
#[derive(Debug, Clone, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn set(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

impl PartialEq for Stop {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Stop {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Waiting,
    Going,
    /// The hub's status; 0: it was not reached.
    Failed(u16),
}

#[derive(Debug, Clone)]
pub struct Upload {
    pub number: u64,
    /// The task's hub id.
    pub task: String,
    pub path: PathBuf,
    /// It is put in the note's words too, once it is there.
    pub note: bool,
    pub size: u64,
    pub sent: u64,
    pub state: State,
    stop: Stop,
    /// The task's files of that name and size when it was first sent: another one is this one, whose answer was lost.
    before: Option<Vec<String>>,
}

impl Upload {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Whole percent that has gone; none once all of it has and the hub is writing it down.
    pub fn percent(&self) -> Option<u64> {
        (self.state == State::Going && self.sent < self.size)
            .then(|| self.sent * 100 / self.size.max(1))
    }

    /// Whether sending it again may help.
    pub fn again(&self) -> bool {
        self.state != State::Failed(413) || self.size <= MOST
    }

    fn like<'a>(&self, files: &'a [Attachment]) -> impl Iterator<Item = &'a Attachment> {
        let (name, size) = (self.name(), self.size);
        files
            .iter()
            .filter(move |file| file.name == name && file.size == size)
    }
}

/// Why a file is not on its task.
pub fn refused(status: u16) -> &'static str {
    match status {
        413 => "The file is too big for the hub: 25 MB a file, 100 MB a task.",
        403 => "Only those who may change this task put files on it.",
        GONE => "The file is no longer where it was. Add it again.",
        0 | LOST => "The hub could not be reached. Try again when it is back.",
        _ => "The hub did not take the file.",
    }
}

/// The line broke after the hub was reached: it may have the file or not.
pub const LOST: u16 = 1;

/// The file is no longer on this computer where it was.
pub const GONE: u16 = 2;

#[derive(Debug, Clone, Default)]
pub struct Uploads {
    all: Vec<Upload>,
    last: u64,
}

impl Uploads {
    pub fn add(&mut self, task: String, path: PathBuf, note: bool, size: u64) {
        self.last += 1;
        self.all.push(Upload {
            number: self.last,
            task,
            path,
            note,
            size,
            sent: 0,
            // No need to send it all to hear that.
            state: if size > MOST {
                State::Failed(413)
            } else {
                State::Waiting
            },
            stop: Stop::default(),
            before: None,
        });
    }

    /// The next to go, if none goes now; `files`: what its task has.
    pub fn next(&mut self, files: impl Fn(&str) -> Vec<Attachment>) -> Option<Ask> {
        if self.all.iter().any(|one| one.state == State::Going) {
            return None;
        }
        let one = self
            .all
            .iter_mut()
            .find(|one| one.state == State::Waiting)?;
        if one.before.is_none() {
            let files = files(&one.task);
            one.before = Some(one.like(&files).map(|file| file.id.clone()).collect());
        }
        one.state = State::Going;
        one.sent = 0;
        one.stop = Stop::default();
        Some(Ask::Upload {
            number: one.number,
            task: one.task.clone(),
            path: one.path.clone(),
            stop: one.stop.clone(),
        })
    }

    pub fn of<'a>(&'a self, task: &'a str) -> impl Iterator<Item = &'a Upload> {
        self.all.iter().filter(move |one| one.task == task)
    }

    pub fn get(&self, number: u64) -> Option<&Upload> {
        self.all.iter().find(|one| one.number == number)
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    pub fn moved(&mut self, number: u64, sent: u64) {
        if let Some(one) = self.all.iter_mut().find(|one| one.number == number) {
            one.sent = sent;
        }
    }

    pub fn failed(&mut self, number: u64, status: u16) {
        if let Some(one) = self.all.iter_mut().find(|one| one.number == number) {
            one.state = State::Failed(status);
        }
    }

    /// Those that have not got there, for the app's next run. One that goes now may or may not get there.
    pub fn kept(&self) -> Vec<Sending> {
        self.all
            .iter()
            .map(|one| Sending {
                task: one.task.clone(),
                path: one.path.clone(),
                note: one.note,
                size: one.size,
                failed: match one.state {
                    State::Waiting => None,
                    State::Going => Some(LOST),
                    State::Failed(status) => Some(status),
                },
                before: one.before.clone(),
            })
            .collect()
    }

    /// Those of the app's last run.
    pub fn restore(&mut self, kept: Vec<Sending>) {
        for one in kept {
            self.last += 1;
            self.all.push(Upload {
                number: self.last,
                task: one.task,
                path: one.path,
                note: one.note,
                size: one.size,
                sent: 0,
                // Until the hub is there and can say what it has.
                state: State::Failed(one.failed.unwrap_or(0)),
                stop: Stop::default(),
                before: one.before,
            });
        }
    }

    /// The hub is there again: those that only missed it go by themselves. One it has after all is done, but where it
    /// was to go in the note's words its person sends it again.
    pub fn resume(&mut self, files: impl Fn(&str) -> Vec<Attachment>) {
        self.all.retain_mut(|one| {
            let State::Failed(0 | LOST) = one.state else {
                return true;
            };
            let there = one.state == State::Failed(LOST) && {
                let files = files(&one.task);
                let before = one.before.as_deref().unwrap_or_default();
                one.like(&files).any(|file| !before.contains(&file.id))
            };
            if !there {
                one.state = State::Waiting;
            }
            !there || one.note
        });
    }

    pub fn clear(&mut self) {
        for one in self.all.drain(..) {
            one.stop.set();
        }
    }

    /// How many have not got there and still may by themselves.
    pub fn waiting(&self) -> usize {
        let may = |one: &&Upload| !matches!(one.state, State::Failed(status) if status > LOST);
        self.all.iter().filter(may).count()
    }

    /// It is on its task, or let go: no longer here. One that goes is told to stop.
    pub fn take(&mut self, number: u64) -> Option<Upload> {
        let at = self.all.iter().position(|one| one.number == number)?;
        let one = self.all.remove(at);
        one.stop.set();
        Some(one)
    }

    /// Sent again in its turn; or the file the hub had taken all the same, with its upload.
    pub fn retry(&mut self, number: u64, files: &[Attachment]) -> Option<(Upload, Attachment)> {
        let one = self.all.iter_mut().find(|one| one.number == number)?;
        let before = one.before.clone().unwrap_or_default();
        let there = (one.state == State::Failed(LOST))
            .then(|| {
                one.like(files)
                    .find(|file| !before.contains(&file.id))
                    .cloned()
            })
            .flatten();
        if let Some(file) = there {
            return self.take(number).map(|one| (one, file));
        }
        if matches!(one.state, State::Failed(_)) {
            one.state = State::Waiting;
        }
        None
    }
}

/// A file of this name in `folder` that is not there yet: a second one gets a number.
pub fn free_name(folder: &Path, stem: &str, extension: &str) -> PathBuf {
    (1..)
        .map(|n| match n {
            1 => folder.join(format!("{stem}.{extension}")),
            n => folder.join(format!("{stem} ({n}).{extension}")),
        })
        .find(|path| !path.exists())
        .unwrap_or_else(|| folder.join(format!("{stem}.{extension}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(id: &str, name: &str, size: u64) -> Attachment {
        Attachment {
            id: id.into(),
            name: name.into(),
            size,
            mime: String::new(),
            by: String::new(),
        }
    }

    #[test]
    fn files_go_one_after_another() {
        let mut all = Uploads::default();
        for name in ["a.txt", "b.txt"] {
            all.add("t".into(), PathBuf::from(name), false, 200);
        }
        all.add("t".into(), PathBuf::from("big.iso"), false, MOST + 1);
        let none = |_: &str| Vec::new();
        let Some(Ask::Upload { number, stop, .. }) = all.next(none) else {
            panic!("nothing goes");
        };
        assert!(all.next(none).is_none());
        all.moved(number, 85);
        let said: Vec<_> = all.of("t").map(|one| (one.state, one.percent())).collect();
        assert_eq!(
            said,
            [
                (State::Going, Some(42)),
                (State::Waiting, None),
                (State::Failed(413), None)
            ]
        );
        // Let go: told to stop, and the next one goes.
        assert!(!stop.is_set());
        assert_eq!(all.take(number).unwrap().name(), "a.txt");
        assert!(stop.is_set());
        let Some(Ask::Upload { number, .. }) = all.next(none) else {
            panic!("the second waits");
        };
        // What it says of a file already let go changes nothing.
        all.moved(number - 1, 10);
        all.failed(number - 1, 500);
        all.failed(number, 0);
        assert!(all.next(none).is_none());
        assert!(all.get(number).unwrap().again());
        assert!(!all.get(number + 1).unwrap().again());
        assert!(all.retry(number, &[]).is_none());
        assert!(all.next(none).is_some());
    }

    #[test]
    fn a_file_whose_answer_was_lost_is_not_put_twice() {
        let old = file("f1", "plan.pdf", 9);
        let mut all = Uploads::default();
        all.add("t".into(), PathBuf::from("plan.pdf"), true, 9);
        let Some(Ask::Upload { number, .. }) = all.next(|_| vec![old.clone()]) else {
            panic!("nothing goes");
        };
        all.failed(number, LOST);
        let now = [old, file("f2", "plan.pdf", 9)];
        let (one, there) = all.retry(number, &now).unwrap();
        assert_eq!((one.note, there.id.as_str()), (true, "f2"));
        assert!(all.is_empty());
    }

    #[test]
    fn two_pictures_of_one_second_have_their_own_names() {
        let folder = std::env::temp_dir().join(format!("ondaero-names-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let first = free_name(&folder, "Picture 10.00.00", "png");
        std::fs::write(&first, "1").unwrap();
        let second = free_name(&folder, "Picture 10.00.00", "png");
        assert!(second.ends_with("Picture 10.00.00 (2).png"));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
