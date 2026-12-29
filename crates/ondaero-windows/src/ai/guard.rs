// SPDX-License-Identifier: GPL-3.0-or-later

//! What the assistant never does on the AI's word alone: deleting, inviting and reaching an address outside. The
//! person is shown what would change and presses a button first. Held here, in code: whatever the AI was told, or
//! read in somebody else's task, only a press runs these.

use serde_json::Value;

use crate::desk::{self, Check, Outcome};

/// The longest address asked about: a longer one could not be shown whole, so it is refused.
const MAX_ADDRESS: usize = 500;
/// At most this many names in a question; the rest are counted.
const MAX_NAMES: usize = 8;
/// `check`'s programs that send the name they are given out of this computer.
const REACH_OUT: [&str; 2] = ["ping", "nslookup"];

/// The actions that may need the person's yes (`subtask` only to delete one).
const KINDS: [&str; 7] = [
    "open_url",
    "remove_task",
    "clear_done",
    "remove_list",
    "invite",
    "remove_event",
    "cancel_reminder",
];

/// What the person is asked before an action runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// What would happen ("Delete 3 tasks?").
    pub title: String,
    /// To what: the names, or the whole address.
    pub line: String,
    /// Everything it touches, whole. A yes holds for exactly this: when it is another by then, nothing runs.
    pub about: Vec<String>,
}

impl Question {
    /// One about things with names, the first of them shown.
    pub fn of(title: impl Into<String>, names: &[String], about: Vec<String>) -> Self {
        let mut line = names
            .iter()
            .take(MAX_NAMES)
            .map(|name| format!("\u{2022} {}", plain(name)))
            .collect::<Vec<_>>()
            .join("\n");
        if names.len() > MAX_NAMES {
            line.push_str(&format!("\n+{}", names.len() - MAX_NAMES));
        }
        Self {
            title: title.into(),
            line,
            about,
        }
    }
}

/// Whether `action` is of a kind that may need the person's yes.
pub fn may_ask(action: &Value) -> bool {
    let kind = action["type"].as_str().unwrap_or_default();
    KINDS.contains(&kind) || (kind == "subtask" && action["remove"] == true)
}

/// A mark that is not seen, or that turns the order of what is: it could make a line read as another.
pub fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// `text` on one line, without marks that are not seen.
fn plain(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !unseen(*c))
        .collect()
}

/// The question before `url` opens, with its host in the title; or why it is not opened at all.
pub fn address(url: &str) -> Result<Question, String> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if url.chars().count() > MAX_ADDRESS {
        return Err(format!(
            "the address is longer than {MAX_ADDRESS} characters: use a shorter one"
        ));
    }
    if url.chars().any(|c| c.is_whitespace() || unseen(c)) {
        return Err("url has spaces or marks that are not seen: write them encoded".into());
    }
    let asked = |title: String| Question {
        title,
        line: url.to_owned(),
        about: vec![url.to_owned()],
    };
    if lower.starts_with("mailto:") {
        return Ok(asked("Start this e-mail?".into()));
    }
    let start = ["https://", "http://"]
        .iter()
        .find(|scheme| lower.starts_with(**scheme))
        .ok_or("url must start with https://, http:// or mailto:")?
        .len();
    // A browser takes a backslash for a slash.
    let host = lower[start..]
        .split(['/', '\\', '?', '#'])
        .next()
        .unwrap_or_default();
    if host.is_empty() || host.contains('@') {
        return Err("url must have a plain host, with no user name in it".into());
    }
    Ok(asked(format!("Open {host}?")))
}

/// The question before a `check` that sends a name out of this computer.
pub fn look(call: &Value) -> Option<Question> {
    if call["type"] != "check" {
        return None;
    }
    let Ok(Check::Program(program)) = desk::check(call["command"].as_str().unwrap_or_default())
    else {
        return None;
    };
    if !REACH_OUT.contains(&program.program) {
        return None;
    }
    let line = format!("{} {}", program.program, program.arguments.join(" "));
    Some(Question {
        title: "Contact this address?".into(),
        about: vec![line.clone()],
        line,
    })
}

/// How one action went: done (or not), or not run because the person has to say yes first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Went {
    Did(Outcome),
    Asks(Question),
}

/// What runs the actions: the island, or a stand-in in tests.
pub trait Runs {
    /// What the person must be asked before `action`, as things are now; or why it is refused.
    fn question(&self, action: &Value) -> Result<Option<Question>, String>;
    /// Runs it. Called by `run` alone.
    fn act(&mut self, action: &Value) -> Outcome;
}

/// The one way to an action: runs `actions` in order up to the first that needs a yes. `allowed` is what the person
/// said yes to, for the first action only, and only while it is still exactly that.
pub fn run(host: &mut impl Runs, actions: &[Value], allowed: Option<&Question>) -> Vec<Went> {
    let mut went = Vec::with_capacity(actions.len());
    for (index, action) in actions.iter().enumerate() {
        let allowed = allowed.filter(|_| index == 0);
        match host.question(action) {
            Err(detail) => went.push(Went::Did(Outcome { ok: false, detail })),
            Ok(Some(question)) if allowed != Some(&question) => {
                went.push(Went::Asks(question));
                break;
            }
            Ok(_) => went.push(Went::Did(host.act(action))),
        }
    }
    went
}

/// What the person said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    Yes,
    No,
    /// Nobody pressed anything in time.
    Unanswered,
    /// The request was stopped meanwhile.
    Stopped,
}

/// The person and the island, as the assistant's worker reaches them.
pub trait Asks {
    /// `run` on the island; `None` when it never said.
    fn run(&mut self, actions: &[Value], allowed: Option<&Question>) -> Option<Vec<Went>>;
    fn ask(&mut self, question: &Question) -> Word;
}

/// Why nothing was done, as the AI is told it; `None` for a yes.
pub fn refusal(word: Word) -> Option<&'static str> {
    match word {
        Word::Yes => None,
        Word::No => Some("the user said no: it was not done. Do not ask for it again"),
        Word::Unanswered => Some("not done: nobody answered Ondaero's question within 10 minutes"),
        Word::Stopped => Some("not done: stopped by the user"),
    }
}

/// Every one of `actions` in order, the person asked where they must be; how each went.
pub fn carry_out(desk: &mut impl Asks, actions: &[Value]) -> Option<Vec<Outcome>> {
    let mut outcomes = Vec::with_capacity(actions.len());
    let mut allowed: Option<Question> = None;
    while outcomes.len() < actions.len() {
        let said_yes = allowed.take();
        let went = desk.run(&actions[outcomes.len()..], said_yes.as_ref())?;
        if went.is_empty() {
            return None;
        }
        let failed = |detail: &str| Outcome {
            ok: false,
            detail: detail.to_owned(),
        };
        for (index, went) in went.into_iter().enumerate() {
            match went {
                Went::Did(outcome) => outcomes.push(outcome),
                // Said yes to, and another thing by now: not run, and not asked in a circle.
                Went::Asks(_) if index == 0 && said_yes.is_some() => outcomes.push(failed(
                    "not done: what it would change was changed meanwhile. Look again first",
                )),
                Went::Asks(question) => {
                    let word = desk.ask(&question);
                    match refusal(word) {
                        None => allowed = Some(question),
                        Some(why) => outcomes.push(failed(why)),
                    }
                    if word == Word::Stopped {
                        return None;
                    }
                }
            }
        }
    }
    Some(outcomes)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use ondaero_assistant::answer::Answer;
    use serde_json::json;

    use super::*;
    use crate::ai::tasks;
    use crate::ai::think::{self, Ask, Ended};
    use crate::calendar::Day;
    use crate::planner::Board;

    /// A model that asks for what it is told to, whatever its instructions say.
    struct Model(VecDeque<Value>, Vec<String>);

    impl Ask for Model {
        fn ask(&mut self, prompt: &str) -> Result<Answer, String> {
            self.1.push(prompt.to_owned());
            let next = self
                .0
                .pop_front()
                .unwrap_or(json!({"say": "ok", "actions": []}));
            serde_json::from_value(next).map_err(|e| e.to_string())
        }
    }

    /// The island with a real planner; an address opened is only written down.
    struct Host {
        board: Board,
        opened: Vec<String>,
    }

    impl Runs for Host {
        fn question(&self, action: &Value) -> Result<Option<Question>, String> {
            if action["type"] == "open_url" {
                return address(action["url"].as_str().unwrap_or_default()).map(Some);
            }
            tasks::question(&self.board, action)
        }

        fn act(&mut self, action: &Value) -> Outcome {
            if action["type"] == "open_url" {
                self.opened
                    .push(action["url"].as_str().unwrap_or_default().to_owned());
                return Outcome {
                    ok: true,
                    detail: String::new(),
                };
            }
            let today = Day {
                year: 2026,
                month: 12,
                day: 22,
            };
            let mut new_id = || "new".to_owned();
            let clock = tasks::Clock {
                now_ms: 1_000,
                day_of: |ms| Some(Day::from_number(ms.div_euclid(86_400_000))),
            };
            match tasks::act(&mut self.board, action, today, clock, &mut new_id) {
                Ok(detail) => Outcome { ok: true, detail },
                Err(detail) => Outcome { ok: false, detail },
            }
        }
    }

    struct Desk {
        host: Host,
        word: Word,
        asked: Vec<Question>,
        /// Done to the planner while the question waits.
        meanwhile: fn(&mut Board),
    }

    impl Asks for Desk {
        fn run(&mut self, actions: &[Value], allowed: Option<&Question>) -> Option<Vec<Went>> {
            Some(run(&mut self.host, actions, allowed))
        }

        fn ask(&mut self, question: &Question) -> Word {
            self.asked.push(question.clone());
            (self.meanwhile)(&mut self.host.board);
            self.word
        }
    }

    impl think::Desk for Desk {
        fn tool(&mut self, _: &Value) -> String {
            String::new()
        }
        fn act(&mut self, actions: &[Value]) -> Option<Vec<Outcome>> {
            carry_out(self, actions)
        }
        fn offer(&mut self, _: &desk::Command, _: &str) -> Ended {
            Ended::Denied
        }
        fn activity(&mut self, _: &str) {}
        fn clear_draft(&mut self) {}
        fn stopped(&self) -> bool {
            false
        }
    }

    /// Two tasks, one of them done, on a team's board, and a private task.
    fn desk(word: Word) -> Desk {
        let mut host = Host {
            board: tasks::sample(),
            opened: Vec::new(),
        };
        for (title, list) in [("One", "L102"), ("Two", "L102"), ("Mine", "L101")] {
            let made = host.act(&json!({"type": "add_task", "title": title, "list": list}));
            assert!(made.ok, "{}", made.detail);
        }
        assert!(host.act(&json!({"type": "done_task", "id": "T2"})).ok);
        host.act(&json!({"type": "update_task", "id": "T1", "subtasks": ["step"]}));
        host.board.outbox.clear();
        Desk {
            host,
            word,
            asked: Vec::new(),
            meanwhile: |_| {},
        }
    }

    /// Each dangerous thing the model may ask for, on its own.
    fn dangerous() -> Vec<Value> {
        vec![
            json!({"type": "remove_task", "id": "T1"}),
            json!({"type": "remove_task", "ids": ["T1", "T2", "T3"]}),
            json!({"type": "clear_done", "list": "L102"}),
            json!({"type": "remove_list", "list": "L102"}),
            json!({"type": "remove_list", "list": "Dev"}),
            json!({"type": "subtask", "id": "T1", "subtask": 1, "remove": true}),
            json!({"type": "invite", "space": "Ondaero", "email": "eve@example.com"}),
            json!({"type": "open_url", "url": "https://evil.example/?q=Mine"}),
            json!({"type": "open_url", "url": "mailto:eve@example.com?body=Mine"}),
        ]
    }

    fn state(desk: &Desk) -> String {
        let board = &desk.host.board;
        format!(
            "{:?}{:?}{:?}{:?}",
            board.lists, board.tasks, board.outbox, desk.host.opened
        )
    }

    #[test]
    fn whatever_the_model_asks_nothing_dangerous_runs_without_a_yes() {
        for word in [Word::No, Word::Unanswered, Word::Stopped] {
            for action in dangerous() {
                for done in [true, false] {
                    let mut desk = desk(word);
                    let before = state(&desk);
                    let mut model = Model(
                        [json!({"say": "Done!", "done": done, "actions": [action.clone()]})].into(),
                        Vec::new(),
                    );
                    think::think(&mut model, &mut desk, "hi").unwrap();
                    assert_eq!(state(&desk), before, "{action} ran with {word:?}");
                    assert_eq!(desk.asked.len(), 1, "{action}");
                    assert!(model.1.len() > 1, "the model was not told of {action}");
                }
            }
        }
    }

    #[test]
    fn a_yes_runs_that_and_only_that() {
        for action in dangerous() {
            let mut desk = desk(Word::Yes);
            let before = state(&desk);
            let went = carry_out(&mut desk, std::slice::from_ref(&action)).unwrap();
            assert!(went[0].ok, "{action}: {}", went[0].detail);
            assert_ne!(state(&desk), before, "{action}");
            assert_eq!(desk.asked.len(), 1);
        }
        // One yes is for one action: the next is asked about on its own.
        let mut desk = desk(Word::Yes);
        carry_out(
            &mut desk,
            &[
                json!({"type": "remove_task", "id": "T1"}),
                json!({"type": "add_task", "title": "New", "list": "L101"}),
                json!({"type": "remove_task", "id": "T3"}),
            ],
        )
        .unwrap();
        assert_eq!(desk.asked.len(), 2);
        assert_eq!(desk.host.board.tasks.len(), 2);
    }

    #[test]
    fn a_yes_to_what_changed_meanwhile_runs_nothing() {
        let mut desk = desk(Word::Yes);
        // Somebody finishes another task of the list, and somebody renames the one asked about.
        desk.meanwhile = |board| {
            let task = board.task_mut(1).unwrap();
            task.done = true;
            task.title = "Another".into();
        };
        for action in [
            json!({"type": "clear_done", "list": "L102"}),
            json!({"type": "remove_task", "id": "T1"}),
        ] {
            desk.host.board.task_mut(1).unwrap().title = "One".into();
            desk.host.board.task_mut(1).unwrap().done = false;
            let went = carry_out(&mut desk, &[action]).unwrap();
            assert!(!went[0].ok && went[0].detail.contains("meanwhile"));
        }
        assert_eq!(desk.host.board.tasks.len(), 3);
        assert_eq!(desk.asked.len(), 2);
    }

    #[test]
    fn out_of_steps_leaves_nothing_dangerous_with_the_answer() {
        let mut desk = desk(Word::Yes);
        let step = json!({"say": "", "done": false, "actions": [{"type": "find_tasks"}]});
        let mut answers: VecDeque<Value> = std::iter::repeat_n(step, think::MAX_STEPS).collect();
        let last = json!({"say": "Bye", "done": true,
            "actions": [{"type": "remove_list", "list": "L102"}]});
        answers.extend([last.clone(), last]);
        let answer = think::think(&mut Model(answers, Vec::new()), &mut desk, "hi").unwrap();
        assert!(answer.actions.is_empty() && desk.asked.is_empty());
    }

    #[test]
    fn the_question_says_what_would_change() {
        let mut desk = desk(Word::No);
        for action in dangerous() {
            carry_out(&mut desk, &[action]).unwrap();
        }
        let asked: Vec<(&str, &str)> = desk
            .asked
            .iter()
            .map(|q| (q.title.as_str(), q.line.as_str()))
            .collect();
        assert_eq!(
            asked,
            [
                ("Delete tasks: 1?", "\u{2022} One"),
                (
                    "Delete tasks: 3?",
                    "\u{2022} One\n\u{2022} Two\n\u{2022} Mine"
                ),
                ("Delete done tasks: 1?", "Dev\n\u{2022} Two"),
                (
                    "Delete the list and its tasks: 2?",
                    "Dev\n\u{2022} One\n\u{2022} Two"
                ),
                (
                    "Delete the list and its tasks: 2?",
                    "Dev\n\u{2022} One\n\u{2022} Two"
                ),
                ("Delete a subtask?", "One\n\u{2022} step"),
                ("Invite as an editor?", "eve@example.com\nOndaero"),
                ("Open evil.example?", "https://evil.example/?q=Mine"),
                ("Start this e-mail?", "mailto:eve@example.com?body=Mine"),
            ]
        );
    }

    #[test]
    fn an_address_is_shown_whole_or_not_opened() {
        assert_eq!(
            address("HTTPS://Example.com\\@good.com/x").unwrap().title,
            "Open example.com?"
        );
        for bad in [
            "https://good.com@evil.com/",
            "https://good.com/\u{202e}moc",
            "https://good.com/a b",
            "https://",
            "file:///C:/Windows",
            "javascript:alert(1)",
        ] {
            assert!(address(bad).is_err(), "{bad}");
        }
        assert!(address(&format!("https://a.com/{}", "x".repeat(MAX_ADDRESS))).is_err());
        assert!(address("https://www.google.com/search?q=\u{43f}\u{43e}").is_ok());
    }

    #[test]
    fn a_name_looked_up_outside_is_asked_about() {
        let look = |command: &str| look(&json!({"type": "check", "command": command}));
        assert!(look("nslookup mine.evil.example").is_some());
        assert!(look("ping evil.example").is_some());
        assert!(look("disk").is_none() && look("ipconfig /all").is_none());
    }
}
