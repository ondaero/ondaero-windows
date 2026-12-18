// SPDX-License-Identifier: GPL-3.0-or-later

//! The Tasks window and the hub: what the hub says about spaces, lists, tasks and comments taken into the planner
//! (the window's while it is open, the app's while it is closed), and what changed here told back. Files go over
//! HTTP on threads of their own, as the shelf's do.

use std::path::PathBuf;
use std::thread;

use serde_json::{Value, json};

use super::App;
use super::sync::{send, with_hub};
use crate::calendar;
use crate::planner::{Ask, At, Board, Clock};

/// The local message a file thread sends back when the hub said no to it.
pub const FILE_REFUSED: &str = "tasks_file_refused";

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

fn at_of(ms: i64) -> Option<At> {
    let wall = super::calendar::wall_at_ms(ms)?;
    let (day, hour, minute, ..) = calendar::civil(wall);
    Some(At::new(day, hour, minute))
}

fn ms_of(at: At) -> Option<i64> {
    super::calendar::ms_at_wall(calendar::wall(at.day, at.minute / 60, at.minute % 60, 0, 0))
}

pub(super) fn today() -> calendar::Day {
    calendar::civil(super::calendar::now_wall()).0
}

/// A new id for the hub: a UUID's form, from the system's random source.
pub(super) fn new_id() -> String {
    let mut bytes = [0u8; 16];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

impl App {
    /// The planner: the open window's, else the app's own.
    pub(super) fn planner_mut(&mut self) -> &mut Board {
        if let Some(window) = &mut self.tasks_window {
            return window.board_mut();
        }
        self.planner.get_or_insert_with(Board::empty)
    }

    /// A message from the hub, taken in if it is about tasks; drawn again if the window is open.
    pub(super) fn tasks_heard(&mut self, message: &Value) {
        let clock = Clock {
            at_of: &at_of,
            ms_of: &ms_of,
            today: today(),
        };
        let text = |key: &str| message[key].as_str().unwrap_or_default().to_owned();
        let op = text("op");
        if matches!(
            message["t"].as_str(),
            Some("team_result" | "team_invites_changed" | "offline")
        ) && let Some(window) = &mut self.tasks_window
        {
            window.team_result(message);
        }
        if matches!(message["t"].as_str(), Some("welcome" | "offline")) {
            // Only a hub that announces its team features (an older one has no mail invitations at all).
            let team = crate::planner::TeamCapabilities::of(message).filter(|team| team.team);
            let ready = message["t"] == "welcome" && team.is_some_and(|team| team.invite_email);
            let admin =
                message["t"] == "welcome" && team.is_some() && message["you"]["role"] == "owner";
            let account = message["t"] == "welcome"
                && crate::planner::TeamCapabilities::of(message).is_some_and(|team| team.account);
            if crate::panel::note_hub(|note| {
                note.email_invites = ready;
                note.mail_admin = admin;
                // An account's hub by its own word, as well as by hub.json (sync_note).
                note.said_account = account;
                note.cloud |= account;
            }) {
                self.draw_settings();
            }
        }
        let board = self.planner_mut();
        let mut refused = None;
        match text("t").as_str() {
            "welcome" => {
                board.hub_welcome(message, &clock);
                if board.private_planning() {
                    board.query_private_plans(new_id());
                }
            }
            "offline" => board.hub_gone(),
            // Left (or taken off) the hub: only this computer's own tasks stay.
            "removed" => board.hub_left(clock.today),
            "team_result" => board.private_plan_reply(message, clock.today),
            "team_layout_changed" => board.layout_changed(&text("list_id"), &message["layout"]),
            "team_plan_changed" => board.private_plan_changed(message, clock.today),
            "team_invites_changed" | "assistant_chat_result" => {}
            "list" if op == "put" => board.hub_list(&message["list"]),
            "list" if op == "delete" => board.hub_list_gone(&text("id")),
            "list_result" => {
                if let Some(Err(error)) = board.hub_list_result(message) {
                    refused = Some(error);
                }
            }
            "task" if op == "delete" => board.hub_task_gone(&text("id")),
            "task" => board.hub_task(&message["task"], &clock),
            "space" if op == "put" => board.hub_space(&message["space"]),
            "member" if op == "delete" => {
                board.hub_member_gone(&text("space_id"), &text("person_id"))
            }
            "member" => board.hub_member(&message["member"]),
            "comment" if op == "delete" => board.hub_comment_gone(&text("task_id"), &text("id")),
            "comment" => board.hub_comment(&message["comment"]),
            "comments" => board.hub_comments(&text("task_id"), &message["items"]),
            FILE_REFUSED => {
                let words = match message["status"].as_u64() {
                    Some(413) => "The file is too big for the hub: 25 MB a file, 100 MB a task.",
                    Some(403) => "Only those who may change this task put files on it.",
                    Some(0) | None => "The hub could not be reached. Try again when it is back.",
                    _ => "The hub did not take the file.",
                };
                let name = text("name");
                board.note(
                    format!("{} \u{201C}{name}\u{201D}", super::ru::tr(words)),
                    None,
                );
            }
            "event" if message["kind"] == "note" && message["data"]["code"] == "assigned" => {
                let args = &message["data"]["args"];
                let task = board.task_by_hub(args["task_id"].as_str().unwrap_or_default());
                let by = args["by"].as_str().unwrap_or_default();
                let title = args["title"].as_str().unwrap_or_default();
                board.note(
                    format!(
                        "{} \u{201C}{title}\u{201D} ({by})",
                        super::ru::tr("Assigned to you:")
                    ),
                    task,
                );
            }
            _ => return,
        }
        if let Some(window) = &mut self.tasks_window {
            window.hub_chat_message(message);
            window.lists_heard(refused.as_deref());
        }
        // Moving this computer's tasks waited for the hub's lists.
        if message["t"] == "welcome" && self.local_move {
            self.local_move_now();
        }
        if message["t"] == "welcome" {
            self.first_device_tasks();
        }
        self.tasks_tell();
        self.draw_tasks();
    }

    /// The planner as it is (the open window's, else the app's own).
    pub(super) fn planner_now(&self) -> Option<&Board> {
        match &self.tasks_window {
            Some(window) => Some(window.board()),
            None => self.planner.as_ref(),
        }
    }

    /// This computer's tasks moved to the hub (asked on the Devices page): now if the hub's lists are here, else
    /// once they come.
    pub(super) fn local_move_now(&mut self) {
        self.local_move = true;
        if self.planner_mut().move_local().is_some() {
            self.local_move = false;
            self.tasks_tell();
            self.draw_tasks();
        }
    }

    /// This computer's tasks kept beside the hub's, in a list of their own.
    pub(super) fn local_keep(&mut self) {
        self.local_move = false;
        self.planner_mut().keep_local();
        self.tasks_tell();
        self.draw_tasks();
    }

    /// This computer's own tasks written to their file if they changed (removed once there are none).
    fn local_save(&mut self) {
        let file = self.planner_mut().local_file(today());
        if file == self.local_saved {
            return;
        }
        if let Some(dir) = super::sync::dir()
            && crate::local_tasks::save(&dir, file.as_ref()).is_ok()
        {
            self.local_saved = file;
        }
    }

    /// What the planner has for the hub, sent; what it asks of files, done on threads.
    pub(super) fn tasks_tell(&mut self) {
        let clock = Clock {
            at_of: &at_of,
            ms_of: &ms_of,
            today: today(),
        };
        let board = self.planner_mut();
        let mut messages = board.changes(now_ms(), &clock, &mut new_id);
        messages.append(&mut board.outbox);
        let asks = std::mem::take(&mut board.asks);
        for message in &messages {
            send(message);
        }
        for ask in asks {
            files(ask);
        }
        self.local_save();
    }
}

/// A file put on a task, opened or taken off, on a thread of its own.
fn files(ask: Ask) {
    let Some(dir) = super::sync::dir() else {
        return;
    };
    let _ = thread::Builder::new()
        .name("ondaero-task-file".into())
        .spawn(move || match ask {
            Ask::Upload { task, path } => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let answer = with_hub(&dir, |host, port, pin, token| {
                    match super::remote::attach(host, port, pin, token, &task, &path) {
                        Err(0) => None,
                        other => Some(other),
                    }
                });
                // The hub tells every device of the task's space (this one too) once the file is on it.
                match answer {
                    Some(Ok(_)) => {}
                    Some(Err(status)) => super::sync::tell(
                        json!({"t": FILE_REFUSED, "status": status, "name": name}),
                    ),
                    None => {
                        super::sync::tell(json!({"t": FILE_REFUSED, "status": 0, "name": name}))
                    }
                }
            }
            Ask::Open { id, name } => {
                let folder = std::env::temp_dir().join("Ondaero").join("Tasks");
                let path: Option<PathBuf> = with_hub(&dir, |host, port, pin, token| {
                    super::remote::fetch(
                        host,
                        port,
                        pin,
                        token,
                        "attachments",
                        &id,
                        &folder,
                        &name,
                        &|_, _| {},
                    )
                });
                match path {
                    Some(path) => super::remote::reveal(&path),
                    None => {
                        super::sync::tell(json!({"t": FILE_REFUSED, "status": 0, "name": name}))
                    }
                }
            }
            Ask::Remove { id } => {
                let done = with_hub(&dir, |host, port, pin, token| {
                    super::remote::detach(host, port, pin, token, &id)
                });
                if done != Some(true) {
                    super::sync::tell(json!({"t": FILE_REFUSED, "status": 0, "name": ""}));
                }
            }
        });
}
