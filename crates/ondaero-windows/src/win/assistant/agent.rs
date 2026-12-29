// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ondaero_assistant::answer::Answer;
use serde_json::Value;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::engine::{Engine, Out};
use super::{ACT, Acts, Asked, MESSAGE, OFFER, Offer, Request};
use crate::ai::files::{self, Kind};
use crate::ai::guard::{self, Question, Went, Word};
use crate::ai::think::{self, APPROVAL, ASK_TIMEOUT, Ask, Desk, Ended, TOO_LONG, path_of, strings};
use crate::ai::{self};
use crate::desk::{Command, Outcome};

/// The island says what actions did within this; after it, they count as not done.
const ACT_TIMEOUT: Duration = Duration::from_secs(20);

/// The AI, asked for one answer at a time.
pub struct Asker<'a> {
    pub engine: &'a mut dyn Engine,
    pub out: &'a Out<'a>,
    /// Its process, ended when an answer takes too long: the engine's read then ends too.
    pub child: &'a Arc<Mutex<Option<Child>>>,
}

impl Ask for Asker<'_> {
    fn ask(&mut self, prompt: &str) -> Result<Answer, String> {
        let (done, wait) = channel::<()>();
        let late = Arc::new(AtomicBool::new(false));
        let (child, timed_out) = (self.child.clone(), late.clone());
        // One short thread per answer: it sleeps until the answer is here (its channel closed), or the time is up.
        let watch = std::thread::Builder::new()
            .name("isle-assistant-time".into())
            .spawn(move || {
                if wait.recv_timeout(ASK_TIMEOUT) == Err(RecvTimeoutError::Timeout) {
                    timed_out.store(true, Ordering::Relaxed);
                    if let Ok(mut child) = child.lock()
                        && let Some(child) = child.as_mut()
                    {
                        let _ = child.kill();
                    }
                }
            });
        let answer = self.engine.ask(prompt, self.out);
        drop(done);
        if let Ok(watch) = watch {
            let _ = watch.join();
        }
        if late.load(Ordering::Relaxed) {
            return Err(TOO_LONG.into());
        }
        answer
    }
}

/// The computer and the island, for the request at work.
pub struct Hands<'a> {
    pub out: &'a Out<'a>,
    pub request: &'a Request,
    pub hwnd: HWND,
    /// Set when the user stops the request: a command running ends.
    pub stop: &'a Arc<AtomicBool>,
}

impl Hands<'_> {
    fn tell(&self, what: usize) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), MESSAGE, WPARAM(what), LPARAM(0));
        }
    }

    /// Puts `what` to the person, called `title`, and waits for their word.
    fn put(&self, what: Asked, title: &str) -> Word {
        let (send, receive) = channel();
        {
            let Ok(mut shared) = self.out.shared.lock() else {
                return Word::Unanswered;
            };
            shared.offer = Some(Offer { what, answer: send });
            shared.report.activity = format!("Waiting for you: {title}\u{2026}");
        }
        self.tell(OFFER);
        match receive.recv_timeout(APPROVAL) {
            Ok(true) => Word::Yes,
            Ok(false) => Word::No,
            // Stopped: the island let go of the offer.
            Err(RecvTimeoutError::Disconnected) => Word::Stopped,
            Err(RecvTimeoutError::Timeout) => {
                if let Ok(mut shared) = self.out.shared.lock() {
                    shared.offer = None;
                }
                self.tell(OFFER);
                Word::Unanswered
            }
        }
    }
}

impl guard::Asks for Hands<'_> {
    /// Hands `actions` to the island's thread and waits for how each went.
    fn run(&mut self, actions: &[Value], allowed: Option<&Question>) -> Option<Vec<Went>> {
        // Stopped between a yes and now: nothing more runs.
        if !(self.out.current)() {
            return None;
        }
        let (reply, receive) = channel();
        self.out.shared.lock().ok()?.acts = Some(Acts {
            actions: actions.to_vec(),
            allowed: allowed.cloned(),
            reply,
        });
        self.tell(ACT);
        receive.recv_timeout(ACT_TIMEOUT).ok()
    }

    fn ask(&mut self, question: &Question) -> Word {
        self.put(Asked::First(question.clone()), &question.title)
    }
}

impl Desk for Hands<'_> {
    fn tool(&mut self, call: &Value) -> String {
        if let Some(question) = guard::look(call)
            && let Some(why) = guard::refusal(guard::Asks::ask(self, &question))
        {
            return format!("check: {why}.");
        }
        let places = &self.request.places;
        match call["type"].as_str().unwrap_or_default() {
            "find_files" => match files::root(call["in"].as_str().unwrap_or(""), places) {
                Ok(root) => files::find(
                    &strings(&call["terms"]),
                    &root,
                    Kind::parse(call["kind"].as_str().unwrap_or("")),
                    places,
                ),
                Err(why) => format!("find_files: {why}."),
            },
            "list_folder" => match files::root(path_of(call), places) {
                Ok(folder) => files::list_folder(&folder, places),
                Err(why) => format!("list_folder: {why}."),
            },
            "recent_files" => files::recent_files(&super::context::recent(), places),
            "read_text" => match files::root(path_of(call), places) {
                Ok(path) => files::read_text(&path, places),
                Err(why) => format!("read_text: {why}."),
            },
            _ => super::super::desk::tool(call),
        }
    }

    fn act(&mut self, actions: &[Value]) -> Option<Vec<Outcome>> {
        let mut outcomes = Vec::with_capacity(actions.len());
        // The island's own go to it together, in order; what `win::desk` does runs here in between.
        let mut own: Vec<Value> = Vec::new();
        for action in actions {
            let kind = action["type"].as_str().unwrap_or_default();
            if ai::island_runs(action) {
                own.push(action.clone());
                continue;
            }
            if !own.is_empty() {
                outcomes.extend(guard::carry_out(self, &std::mem::take(&mut own))?);
            }
            outcomes.push(if crate::desk::takes(action) {
                super::super::desk::act(action)
            } else {
                Outcome {
                    ok: false,
                    detail: format!(
                        "Ondaero on Windows has no action called \u{201c}{kind}\u{201d}."
                    ),
                }
            });
        }
        if !own.is_empty() {
            outcomes.extend(guard::carry_out(self, &own)?);
        }
        Some(outcomes)
    }

    fn offer(&mut self, command: &Command, _detail: &str) -> Ended {
        match self.put(Asked::Run(command.clone()), &command.title) {
            Word::Yes => {}
            Word::No => return Ended::Denied,
            Word::Unanswered => return Ended::Unanswered,
            Word::Stopped => return Ended::Stopped(String::new()),
        }
        self.out
            .activity(format!("Running: {}\u{2026}", command.title));
        let outcome = run(command, self.stop);
        // The island held the keys while it ran: they go back.
        self.tell(OFFER);
        if self.stop.load(Ordering::Relaxed) {
            return Ended::Stopped(outcome.detail);
        }
        Ended::Ran(outcome)
    }

    fn activity(&mut self, step: &str) {
        self.out.activity(step);
    }

    fn clear_draft(&mut self) {
        self.out.draft("");
    }

    fn stopped(&self) -> bool {
        !(self.out.current)()
    }
}

/// Runs `command`, allowed by the user.
fn run(command: &Command, stop: &AtomicBool) -> Outcome {
    // The whole app in a test: what would run is written down, and nothing is installed or turned off.
    #[cfg(test)]
    if std::env::var_os("ONDAERO_TEST_HOME").is_some() {
        return super::asks::ran(command);
    }
    super::super::desk::run(command, stop)
}

/// The answer to `request` from `engine`, by the agent loop.
pub fn answer(
    engine: &mut dyn Engine,
    request: &Request,
    out: &Out,
    child: &Arc<Mutex<Option<Child>>>,
    hwnd: HWND,
) -> Result<Answer, String> {
    let mut asker = Asker { engine, out, child };
    let mut hands = Hands {
        out,
        request,
        hwnd,
        stop: &request.halt,
    };
    think::think(&mut asker, &mut hands, &request.prompt)
}
