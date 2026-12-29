// SPDX-License-Identifier: GPL-3.0-or-later

//! A task given to Claude Code or Codex on this computer: which program, in which folder, what it was told, and what it
//! said when it was done. The program runs in a window of its own and asks there (and on the island, through its hooks)
//! for what it may not do by itself. Its hook, run by it, leaves its last words in a file by the run's id, so nothing is
//! lost while Ondaero is closed. They reach the task only when the person presses for it: a program that stopped is not
//! work accepted.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::agents::Agent;
use crate::planner::Task;

/// The variable that tells the hook which run it belongs to.
pub const VARIABLE: &str = "ONDAERO_RUN";
/// A run is forgotten this long after it started.
const KEPT_MS: i64 = 30 * 86_400_000;
/// The most of a note that is told, and of what an agent said that is kept, in characters.
const MAX_NOTE: usize = 12_000;
pub const MAX_SAID: usize = 8_000;
const MAX_STEPS: usize = 50;

/// One task given to one agent. A task has at most one: giving it again takes its place.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    pub id: String,
    /// The task's id on the hub.
    pub task: String,
    pub agent: String,
    pub folder: PathBuf,
    pub started_ms: i64,
    /// Its window's process, and when Windows says that one began: a number used again is not taken for it.
    pub pid: u32,
    pub began: u64,
    /// Its conversation, to go on with it.
    pub session: String,
    pub said: String,
    /// What it said is on the task already.
    pub written: bool,
}

impl Run {
    pub fn agent(&self) -> Agent {
        if self.agent == Agent::Codex.id() {
            Agent::Codex
        } else {
            Agent::Claude
        }
    }

    pub fn project(&self) -> String {
        project(&self.folder)
    }
}

/// How a run stands, `open` being whether its window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stands {
    Working,
    /// It said its last word; what comes next is the person's.
    Finished,
    /// Its window was closed before it said any.
    Closed,
}

impl Run {
    pub fn stands(&self, open: bool) -> Stands {
        match (self.said.is_empty(), open) {
            (false, _) => Stands::Finished,
            (true, true) => Stands::Working,
            (true, false) => Stands::Closed,
        }
    }
}

/// What its hook leaves of a run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Said {
    pub session: String,
    pub text: String,
}

/// The runs and the folder last used for each list, kept in `folder`.
#[derive(Debug, Default)]
pub struct Store {
    folder: PathBuf,
    kept: Kept,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    runs: Vec<Run>,
    folders: HashMap<String, PathBuf>,
}

impl Store {
    pub fn open(folder: PathBuf, now_ms: i64) -> Self {
        let mut kept: Kept = std::fs::read(folder.join("runs.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let old = |run: &Run| run.started_ms + KEPT_MS < now_ms;
        for run in kept.runs.iter().filter(|run| old(run)) {
            let _ = std::fs::remove_file(said_file(&folder, &run.id));
        }
        kept.runs.retain(|run| !old(run));
        let mut store = Self { folder, kept };
        store.hear();
        store
    }

    pub fn of(&self, task: &str) -> Option<&Run> {
        self.kept
            .runs
            .iter()
            .find(|run| !task.is_empty() && run.task == task)
    }

    /// The run a conversation belongs to.
    pub fn of_session(&self, session: &str) -> Option<&Run> {
        self.kept
            .runs
            .iter()
            .find(|run| !session.is_empty() && run.session == session)
    }

    pub fn runs(&self) -> &[Run] {
        &self.kept.runs
    }

    pub fn folder_of(&self, list: &str) -> Option<&PathBuf> {
        self.kept.folders.get(list)
    }

    /// A new run, in place of the task's one before; `list`'s folder is this one from now on.
    pub fn add(&mut self, run: Run, list: &str) {
        self.kept.runs.retain(|other| {
            let gone = other.task == run.task;
            if gone {
                let _ = std::fs::remove_file(said_file(&self.folder, &other.id));
            }
            !gone
        });
        if !list.is_empty() {
            self.kept
                .folders
                .insert(list.to_owned(), run.folder.clone());
        }
        self.kept.runs.push(run);
        self.save();
    }

    /// The task's run changed (its window opened again, its words written on the task).
    pub fn change(&mut self, task: &str, change: impl FnOnce(&mut Run)) {
        if let Some(run) = self.kept.runs.iter_mut().find(|run| run.task == task) {
            change(run);
            self.save();
        }
    }

    /// Takes in what the hooks left since; whether anything was new. Words of a run no task has any more are nobody's.
    pub fn hear(&mut self) -> bool {
        let mut heard = false;
        for run in &mut self.kept.runs {
            let Some(said) = read_said(&self.folder, &run.id) else {
                continue;
            };
            if said.text != run.said || said.session != run.session {
                // More was said in the same window: that is not on the task yet.
                run.written &= said.text == run.said;
                run.said = said.text;
                run.session = said.session;
                heard = true;
            }
        }
        if heard {
            self.save();
        }
        heard
    }

    fn save(&self) {
        if let Ok(bytes) = serde_json::to_vec(&self.kept) {
            put(&self.folder.join("runs.json"), &bytes);
        }
    }
}

/// Written beside and put in its place whole.
fn put(path: &Path, bytes: &[u8]) {
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let beside = path.with_extension(format!("{}.tmp", std::process::id()));
    if std::fs::write(&beside, bytes).is_ok() && std::fs::rename(&beside, path).is_err() {
        let _ = std::fs::remove_file(&beside);
    }
}

fn said_file(folder: &Path, run: &str) -> PathBuf {
    folder.join(format!("{run}.said.json"))
}

/// In the hook, where the program did not pass the variable on: the run whose process is one of the hook's `parents`.
pub fn run_of(folder: &Path, parents: &[u32]) -> Option<String> {
    let kept: Kept = serde_json::from_slice(&std::fs::read(folder.join("runs.json")).ok()?).ok()?;
    let runs = kept.runs.into_iter().rev();
    runs.filter(|run| run.pid != 0 && parents.contains(&run.pid))
        .map(|run| run.id)
        .next()
}

/// A run's id is ours: letters of a hexadecimal number. Anything else in the variable names no file.
pub fn is_id(id: &str) -> bool {
    (8..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn read_said(folder: &Path, run: &str) -> Option<Said> {
    let bytes = std::fs::read(said_file(folder, run)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// In the hook: `payload` is what the agent says as its turn ends. Only the run's own conversation is kept: another
/// agent started inside it has the same variable, and its words are not this task's.
pub fn leave(folder: &Path, run: &str, payload: &serde_json::Value) {
    let text = |key: &str| payload[key].as_str().unwrap_or_default();
    if !is_id(run) || text("hook_event_name") != "Stop" {
        return;
    }
    let (session, words) = (text("session_id"), text("last_assistant_message").trim());
    if session.is_empty() || words.is_empty() {
        return;
    }
    if read_said(folder, run).is_some_and(|before| before.session != session) {
        return;
    }
    let said = Said {
        session: session.to_owned(),
        text: hide_secrets(&cut(words, MAX_SAID)),
    };
    if let Ok(bytes) = serde_json::to_vec(&said) {
        put(&said_file(folder, run), &bytes);
    }
}

fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(most).collect();
    short.push('\u{2026}');
    short
}

/// Words that look like a key or a token, by how the usual ones begin, are not kept.
fn hide_secrets(text: &str) -> String {
    const BEGIN: [&str; 14] = [
        "sk-",
        "ghp_",
        "gho_",
        "ghs_",
        "ghu_",
        "github_pat_",
        "glpat-",
        "xoxb-",
        "xoxp-",
        "AKIA",
        "ASIA",
        "AIza",
        "eyJ",
        "npm_",
    ];
    let part = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let end = rest.find(|c| !part(c)).unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        if word.len() >= 20 && BEGIN.iter().any(|begin| word.starts_with(begin)) {
            out.push_str("[\u{2026}]");
        } else {
            out.push_str(word);
        }
        let next = after.find(part).unwrap_or(after.len());
        out.push_str(&after[..next]);
        rest = &after[next..];
    }
    out
}

pub fn project(folder: &Path) -> String {
    folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Why an agent is not started in `folder`: it may change what is there, so a whole disk or the person's own folder is
/// too much.
pub fn refused(folder: &Path, home: &Path, exists: impl Fn(&Path) -> bool) -> Option<&'static str> {
    let below = folder
        .components()
        .filter(|part| matches!(part, Component::Normal(_)))
        .count();
    if !folder.is_absolute() || !exists(folder) {
        Some("This folder is not there any more. Choose another")
    } else if below == 0 || home.starts_with(folder) {
        Some("Choose the project's own folder, not the whole disk")
    } else {
        None
    }
}

/// What the agent is told, all of it: the dialog shows the same words. `tr` puts Ondaero's own into the person's
/// language.
pub fn told(task: &Task, tr: impl Fn(&str) -> String) -> String {
    let mut text = format!(
        "{}\n\n{}\n",
        tr("Do this task in this folder."),
        task.title.trim()
    );
    let note = task.note.trim();
    if !note.is_empty() {
        text.push_str(&format!("\n{}\n", cut(note, MAX_NOTE)));
    }
    if !task.subtasks.is_empty() {
        text.push_str(&format!("\n{}\n", tr("Steps:")));
        for step in task.subtasks.iter().take(MAX_STEPS) {
            let done = if step.done { "x" } else { " " };
            text.push_str(&format!("- [{done}] {}\n", step.title.trim()));
        }
    }
    text.push_str(&format!(
        "\n{}\n",
        tr(
            "Ask before you publish, send or delete anything, or change anything outside this folder. End with a short \
             summary: what changed, what you checked and how, what is left. A person will check it."
        )
    ));
    // Nothing a program would read as the end of its argument.
    text.replace('\0', "")
}

/// The comment its words become.
pub fn comment(run: &Run, tr: impl Fn(&str) -> String) -> String {
    format!(
        "{} \u{b7} {}\n\n{}",
        tr("{who} finished").replace("{who}", run.agent().name()),
        run.project(),
        run.said
    )
}

/// What follows the program's name: a new conversation with `told`, or the one of `session` again.
pub fn arguments(agent: Agent, told: &str, session: Option<&str>) -> Vec<String> {
    match (agent, session) {
        (_, None) => vec![told.to_owned()],
        (Agent::Claude, Some(session)) => vec!["--resume".into(), session.to_owned()],
        (Agent::Codex, Some(session)) => vec!["resume".into(), session.to_owned()],
    }
}

/// A conversation's id as both programs make them; one that is not is never put on a command line.
pub fn is_session(id: &str) -> bool {
    (8..=64).contains(&id.len())
        && !id.starts_with('-')
        && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("ondaero-handoff-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder
    }

    fn run(id: &str, task: &str) -> Run {
        Run {
            id: id.into(),
            task: task.into(),
            agent: "codex".into(),
            folder: PathBuf::from("bakery"),
            started_ms: 1000,
            ..Run::default()
        }
    }

    fn stop(session: &str, words: &str) -> serde_json::Value {
        json!({"hook_event_name": "Stop", "session_id": session, "last_assistant_message": words})
    }

    #[test]
    fn its_last_words_wait_for_the_island_and_come_once() {
        let folder = folder("words");
        let mut store = Store::open(folder.clone(), 1000);
        store.add(run("aaaaaaaa", "t1"), "l1");
        assert_eq!(store.of("t1").unwrap().stands(true), Stands::Working);
        assert_eq!(store.of("t1").unwrap().stands(false), Stands::Closed);
        assert!(!store.hear());
        leave(&folder, "aaaaaaaa", &stop("s-1", "Done: 3 files."));
        // Ondaero was closed meanwhile.
        drop(store);
        let mut store = Store::open(folder.clone(), 2000);
        let kept = store.of("t1").unwrap();
        assert_eq!(
            (kept.said.as_str(), kept.stands(false)),
            ("Done: 3 files.", Stands::Finished)
        );
        assert_eq!(store.of_session("s-1").unwrap().task, "t1");
        assert_eq!(store.folder_of("l1").unwrap(), &PathBuf::from("bakery"));
        assert!(!store.hear(), "the same words twice are one result");
        store.change("t1", |run| run.written = true);
        // The person asked for more in the same window: new words, not on the task yet.
        leave(&folder, "aaaaaaaa", &stop("s-1", "And the test."));
        assert!(store.hear());
        assert!(!store.of("t1").unwrap().written);
        // Another agent started inside the run says nothing for it.
        leave(&folder, "aaaaaaaa", &stop("s-2", "Not this one"));
        assert!(!store.hear());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_late_answer_of_an_older_run_changes_nothing() {
        let folder = folder("late");
        let mut store = Store::open(folder.clone(), 1000);
        store.add(run("aaaaaaaa", "t1"), "");
        store.add(run("bbbbbbbb", "t1"), "");
        store.add(run("cccccccc", "t2"), "");
        leave(&folder, "aaaaaaaa", &stop("old", "Late"));
        assert!(!store.hear());
        assert_eq!(store.runs().len(), 2);
        // A program that keeps the variable to itself is known by its process.
        store.change("t2", |run| run.pid = 77);
        assert_eq!(run_of(&folder, &[5, 77]).as_deref(), Some("cccccccc"));
        assert_eq!(run_of(&folder, &[5]), None);
        assert_eq!(run_of(&folder, &[0]), None);
        assert!(store.of("t1").unwrap().said.is_empty());
        // And in a month it is forgotten.
        assert!(
            Store::open(folder.clone(), 1001 + KEPT_MS)
                .runs()
                .is_empty()
        );
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn only_a_run_of_ours_and_a_finished_turn_leave_words() {
        let folder = folder("ours");
        leave(&folder, "../../evil", &stop("s", "x"));
        leave(
            &folder,
            "aaaaaaaa",
            &json!({"hook_event_name": "Notification", "session_id": "s", "message": "x"}),
        );
        leave(&folder, "aaaaaaaa", &stop("s", "  "));
        assert!(!folder.exists());
        assert!(is_session("0199f0aa-1111-7222-8333-444455556666"));
        assert!(!is_session("--dangerously") && !is_session("a b") && !is_session(""));
    }

    #[test]
    fn keys_in_its_words_are_not_kept() {
        let text = "Set KEY=sk-abcdefghijklmnopqrstuv, then ran `npm test`. ghp_short stays, \u{433}\u{43e}\u{442}\u{43e}\u{432}\u{43e}.";
        assert_eq!(
            hide_secrets(text),
            "Set KEY=[\u{2026}], then ran `npm test`. ghp_short stays, \u{433}\u{43e}\u{442}\u{43e}\u{432}\u{43e}."
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_whole_disk_is_no_project() {
        let home = Path::new(r"C:\Users\anna");
        let there = |_: &Path| true;
        assert!(refused(Path::new(r"C:\"), home, there).is_some());
        assert!(refused(Path::new(r"C:\Users"), home, there).is_some());
        assert!(refused(home, home, there).is_some());
        assert!(refused(Path::new("bakery"), home, there).is_some());
        assert!(refused(Path::new(r"C:\Users\anna\bakery"), home, |_| false).is_some());
        assert_eq!(
            refused(Path::new(r"C:\Users\anna\bakery"), home, there),
            None
        );
    }

    #[test]
    fn it_is_told_the_task_and_no_more() {
        let mut board = crate::planner::Board::empty();
        board.hub_space(&json!({"id": "s", "name": "Bakery", "role": "owner"}));
        board.hub_list(&json!({"id": "l", "name": "Site", "space_id": "s"}));
        let list = board.lists.iter().find(|l| l.hub == "l").unwrap().id;
        let id = board.add("Fix the button", list, 0, None, false).unwrap();
        let task = board.task_mut(id).unwrap();
        task.note = "It is grey.\0".into();
        let told = told(task, str::to_owned);
        assert!(
            told.starts_with("Do this task in this folder.\n\nFix the button\n\nIt is grey.\n")
        );
        assert!(told.contains("Ask before you publish") && !told.contains('\0'));
        assert_eq!(arguments(Agent::Codex, &told, None), [told.as_str()]);
        assert_eq!(arguments(Agent::Claude, "", Some("s1")), ["--resume", "s1"]);
        let mut run = run("aaaaaaaa", "t");
        run.said = "Done.".into();
        assert_eq!(
            comment(&run, str::to_owned),
            "Codex finished \u{b7} bakery\n\nDone."
        );
    }
}
