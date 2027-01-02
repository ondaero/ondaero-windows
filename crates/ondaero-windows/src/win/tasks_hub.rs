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
use crate::people_files::{Item, not_answered, not_sent};
use crate::planner::{Ask, At, Board, Clock};

/// The local message a file thread sends back when the hub said no to it.
pub const FILE_REFUSED: &str = "tasks_file_refused";
/// The hub's answer to a task's marks sent (`change`; `status`, 0: not reached).
pub const MARKS_TOLD: &str = "tasks_marks_told";

/// The local message of a file put on a task, once the hub has it.
pub const FILE_UP: &str = "tasks_file_up";

/// How much of a file on its way to a task has gone.
const FILE_GOING: &str = "tasks_file_going";

/// The local message once a picture of a note is here, or cannot be.
pub const PICTURE: &str = "tasks_picture";

/// The local message once a task's file is in Downloads.
pub const FILE_SAVED: &str = "tasks_file_saved";

/// The local message a file thread sends back about a file between people.
pub const PEOPLE_FILE: &str = "people_file";

/// The offers of spaces read from the hub, told to the app's own thread.
const OFFERS: &str = "owner_offers_read";
const APPROVALS: &str = "approvals_read";
/// The island's timer for the next minute of a task's time.
pub const TIME_TIMER: usize = 991;
/// Marks the hub could not take just now are sent once more.
pub const MARKS_TIMER: usize = 994;
const WORK: &str = "task_work_read";
const TIME: &str = "my_time_read";
const PAST: &str = "task_past_read";
const SAID: &str = "said_found";
/// The last question of the search: one typed over meanwhile is not sent.
static LAST_SAID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const RULES: &str = "rules_read";
const NOT_FREED: &str = "task_not_freed";
const DECIDED: &str = "approval_decided";

pub(super) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

/// Who this person takes no files from, asked of the hub for the Files window.
fn blocks(dir: &std::path::Path) {
    if let Ok(answer) = people_request(dir, "GET", "/v1/transfer-blocks") {
        super::sync::tell(json!({"t": PEOPLE_FILE, "people": answer["people"]}));
    }
}

pub(super) fn at_of(ms: i64) -> Option<At> {
    let wall = super::calendar::wall_at_ms(ms)?;
    let (day, hour, minute, ..) = calendar::civil(wall);
    Some(At::new(day, hour, minute))
}

/// The day `ms` is on here.
pub(super) fn day_of(ms: i64) -> Option<calendar::Day> {
    at_of(ms).map(|at| at.day)
}

fn ms_of(at: At) -> Option<i64> {
    super::calendar::ms_at_wall(calendar::wall(at.day, at.minute / 60, at.minute % 60, 0, 0))
}

/// The clock here, for the planner.
pub(super) fn clock() -> Clock<'static> {
    Clock {
        at_of: &at_of,
        ms_of: &ms_of,
        today: today(),
    }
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
        if matches!(message["t"].as_str(), Some("team_result" | "offline"))
            && let Some(window) = &mut self.tasks_window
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
        if text("t") == PICTURE {
            self.draw_tasks();
            return;
        }
        if text("t") == FILE_GOING {
            let sent = message["sent"].as_u64().unwrap_or(0);
            let number = message["number"].as_u64().unwrap_or(0);
            self.planner_mut().uploads.moved(number, sent);
            self.draw_tasks();
            return;
        }
        if text("t") == FILE_UP {
            let file = crate::planner::Attachment::of(&message["file"]);
            let number = message["number"].as_u64().unwrap_or(0);
            let one = self.planner_mut().uploads.take(number);
            if let Some(one) = one {
                sent_and_gone(&one.path);
                match &mut self.tasks_window {
                    Some(window) => window.file_came(&one, file),
                    None if one.note => super::tasks_window::TasksWindow::put_in_note(
                        self.planner_mut(),
                        &one.task,
                        file,
                    ),
                    None => {}
                }
            }
            self.planner_mut().send_files();
            self.tasks_tell();
            self.draw_tasks();
            return;
        }
        if text("t") == "welcome"
            && let Some(window) = &self.tasks_window
        {
            window.pictures_again();
        }
        let mut told: Option<(&'static str, String, String, String)> = None;
        let board = self.planner_mut();
        // Without the hub nothing is known to be answered.
        let awaited = match text("t").as_str() {
            "welcome" | "offline" => Vec::new(),
            _ => board.awaited(),
        };
        let mut refused = None;
        let mut offered = None;
        let mut came = None;
        let mut answered = None;
        let mut decided = None;
        let mut taken = None;
        match text("t").as_str() {
            "welcome" => {
                board.hub_welcome(message, &clock);
                board.hub_holders(message, now_ms());
                if board.private_planning() {
                    board.query_private_plans(new_id());
                }
                board.query_invites(new_id());
                board.query_approvals();
                board.query_time();
                board.ask_again();
            }
            "offline" => board.hub_gone(),
            // Left (or taken off) the hub: only this computer's own tasks stay.
            "removed" => board.hub_left(clock.today),
            "team_result" => {
                board.private_plan_reply(message, clock.today);
                if op == "visibility_set" && message["ok"] != true {
                    board.note(
                        super::ru::tr("Couldn\u{2019}t change what is shown. Try again.")
                            .into_owned(),
                        None,
                    );
                }
                if matches!(op.as_str(), "sort_set" | "day_rank_set") && message["ok"] != true {
                    board.note(
                        super::ru::tr("The hub did not keep the order: it is as it was.")
                            .into_owned(),
                        None,
                    );
                }
                taken = board.view_answered(&text("request_id"));
                if matches!(op.as_str(), "view_set" | "view_delete") && message["ok"] != true {
                    taken = None;
                    board.note(
                        super::ru::tr(
                            "The hub did not take the change of the view. It will be sent again.",
                        )
                        .into_owned(),
                        None,
                    );
                }
                answered = board.invites.heard(message);
            }
            OFFERS => {
                let me = board.me.0.clone();
                let number = message["number"].as_u64().unwrap_or_default();
                board.invites.offers_heard(number, &message["offers"], &me);
            }
            APPROVALS => {
                let number = message["number"].as_u64().unwrap_or_default();
                board.approvals.heard(number, &message["all"]);
            }
            DECIDED => {
                let result = match message["status"].as_u64() {
                    Some(status) => Err(u16::try_from(status).unwrap_or(0)),
                    None => Ok(&message["done"]),
                };
                let yes = message["yes"] == true;
                decided = board.approvals.answered(&text("id"), yes, result);
                board.query_approvals();
            }
            "approvals_changed" => board.query_approvals(),
            "rules_changed" => board.stir_rules(),
            "routine" => board.routine.hear(&message["state"]),
            "team_views_changed" => board.hear_views(message),
            "team_navigation_changed" => board.menu_changed(message),
            "team_visibility_changed" => board.seen_changed(message),
            "team_layout_changed" => board.layout_changed(&text("list_id"), &message["layout"]),
            "team_plan_changed" => board.private_plan_changed(message, clock.today),
            "team_order_changed" => board.order_changed(message),
            "team_invites_changed" => board.query_invites(new_id()),
            "assistant_chat_result" => {}
            "list" if op == "put" => board.hub_list(&message["list"]),
            "list" if op == "delete" => board.hub_list_gone(&text("id")),
            "list_result" => {
                if let Some(Err(error)) = board.hub_list_result(message) {
                    refused = Some(error);
                }
            }
            "task" => {
                let id = message["task"]["id"].as_str().map(str::to_owned);
                let id = id.unwrap_or_else(|| text("id"));
                let timed = board.time.on_task(&id).is_some();
                if op == "delete" {
                    board.hub_task_gone(&id);
                } else if message["refused"] == true {
                    board.hub_refused(&message["task"], &clock);
                } else if message["stale"] == true {
                    board.hub_stale(&message["task"], &clock);
                } else {
                    board.hub_task(&message["task"], &clock);
                }
                board.stir_past(&id);
                // Done or deleted, it is worked on no more: the hub says since when.
                let open = board.task_by_hub(&id).and_then(|id| board.task(id));
                if timed && open.is_none_or(|task| task.done) {
                    board.query_time();
                }
            }
            "space" if op == "put" => board.hub_space(&message["space"]),
            "member" if op == "delete" => {
                board.hub_member_gone(&text("space_id"), &text("person_id"))
            }
            "member" => board.hub_member(&message["member"]),
            "comment" if op == "delete" => board.hub_comment_gone(&text("task_id"), &text("id")),
            "comment" => {
                let comment = &message["comment"];
                if let Some((title, id)) = board.comment_news(comment) {
                    let by = comment["by_name"].as_str().unwrap_or_default();
                    let words = comment["text"].as_str().unwrap_or_default();
                    let words: String = words.split_whitespace().collect::<Vec<_>>().join(" ");
                    let words: String = words.chars().take(crate::reminders::MAX_TEXT).collect();
                    board.note(format!("{by}: {words} (\u{201C}{title}\u{201D})"), Some(id));
                    let task = comment["task_id"].as_str().unwrap_or_default();
                    told = Some((
                        "task-comment",
                        task.to_owned(),
                        title,
                        format!("{by}: {words}"),
                    ));
                }
                board.hub_comment(comment);
            }
            "task_work" => {
                board.hub_holder(message);
                let task = text("task_id");
                if board.work.about(&task)
                    && let Some(id) = board.task_by_hub(&task)
                {
                    board.query_work(id);
                }
            }
            WORK => {
                let number = message["number"].as_u64().unwrap_or_default();
                board.work.heard(number, &message["work"]);
            }
            SAID => {
                let number = message["number"].as_u64().unwrap_or_default();
                let status = message["status"].as_u64().unwrap_or_default();
                board.said.heard(number, status, &message["said"]);
            }
            PAST => {
                let number = message["number"].as_u64().unwrap_or_default();
                let status = message["status"].as_u64();
                let said = message.get("said").filter(|said| !said.is_null());
                if board.past.heard(number, said)
                    && let Some(status) = status
                {
                    let words = match status {
                        0 => "The hub could not be reached: nothing was put back.",
                        403 => "You may only look here: nothing was put back.",
                        404 => "It is gone for good or no longer open to you.",
                        409 | 412 => {
                            "The task changed meanwhile: look at it again and put it back."
                        }
                        _ => "Nothing was put back. Try again.",
                    };
                    board.note(super::ru::tr(words).into_owned(), None);
                }
            }
            RULES => {
                let number = message["number"].as_u64().unwrap_or_default();
                let said = message.get("said").filter(|said| !said.is_null());
                if board.automations.heard(number, said)
                    && let Some(status) = message["status"].as_u64()
                {
                    let words = match status {
                        0 => "The hub could not be reached: nothing was changed.",
                        409 | 412 => {
                            "It was changed on another device meanwhile: look at it again."
                        }
                        _ => "Nothing was changed. Try again.",
                    };
                    board.note(super::ru::tr(words).into_owned(), None);
                }
            }
            TIME => {
                let status = message["status"]
                    .as_u64()
                    .map(|status| u16::try_from(status).unwrap_or(0));
                let answer = status.map_or(Ok(&message["time"]), Err);
                let number = message["number"].as_u64().unwrap_or_default();
                board.time.heard(number, answer, now_ms());
                if message["pressed"] == true
                    && let Some(status) = status
                {
                    let words = match status {
                        0 => "The hub could not be reached: your time is as it was.",
                        404 => "It was stopped already, or the task is no longer open to you.",
                        _ => "Your time did not change. Try again.",
                    };
                    board.note(super::ru::tr(words).into_owned(), None);
                    // What was shown here may be old: another device stopped it.
                    board.query_time();
                }
            }
            NOT_FREED => {
                let words = match message["status"].as_u64() {
                    Some(403) => "Only those who may change this task take it back.",
                    _ => "The hub could not be reached: the assistant still has the task.",
                };
                board.note(super::ru::tr(words).into_owned(), None);
            }
            "comments" => board.hub_comments(&text("task_id"), &message["items"]),
            "people_transfer" => board.files.put(&message["transfer"]),
            PEOPLE_FILE => {
                offered = people_file(board, message);
                if let Some(words) = message["text"].as_str() {
                    came = Some((text("id"), words.to_owned()));
                }
            }
            FILE_SAVED => board.note(
                format!(
                    "{} \u{201C}{}\u{201D}",
                    super::ru::tr("Saved to Downloads:"),
                    text("name")
                ),
                None,
            ),
            MARKS_TOLD => {
                let status = message["status"].as_u64().unwrap_or_default();
                let status = u16::try_from(status).unwrap_or_default();
                if board.marks_told(
                    &text("task"),
                    &message["change"],
                    status,
                    super::sync::hub_now_ms(),
                ) {
                    let words = match status {
                        403 => "Only those who may change this task mark it.",
                        _ => "The hub did not take the mark: the task is as it was.",
                    };
                    board.note(super::ru::tr(words).into_owned(), None);
                }
            }
            FILE_REFUSED => {
                let status = message["status"]
                    .as_u64()
                    .and_then(|status| u16::try_from(status).ok())
                    .unwrap_or(0);
                if let Some(number) = message["number"].as_u64() {
                    // Let go meanwhile: nobody waits to hear of it.
                    let known = board.uploads.get(number).is_some();
                    board.uploads.failed(number, status);
                    board.send_files();
                    if !known {
                        return self.tasks_tell();
                    }
                }
                let words = crate::uploads::refused(status);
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
                told = Some((
                    "task-assigned",
                    args["task_id"].as_str().unwrap_or_default().to_owned(),
                    title.to_owned(),
                    super::ru::tr("New task from {name}").replace("{name}", by),
                ));
            }
            // How an offer of a space went, in this program's words; one made to this person is told of with the
            // invitations (`invite_came`).
            "event" if message["data"]["code"] == "owner_accepted" => {
                self.offer_answered(
                    message,
                    "{name} is now the owner of \u{201C}{place}\u{201D}",
                    "You are an editor there",
                );
            }
            "event" if message["data"]["code"] == "owner_declined" => {
                self.offer_answered(
                    message,
                    "{name} did not take \u{201C}{place}\u{201D}",
                    "You still own it",
                );
            }
            _ => return,
        }
        // Answered here or elsewhere, or taken back: the island asks for it no more.
        let still = self.planner_mut().awaited();
        for (key, id) in awaited.into_iter().filter(|one| !still.contains(one)) {
            self.notifications_unalert(key, &id);
        }
        if let Some((file, person)) = offered {
            let why = self.planner_mut().files.trouble;
            self.shelf_offered(&file, &person, why);
        }
        if let Some((id, words)) = came {
            self.text_came(id, words);
        }
        if let Some((key, task, title, words)) = told {
            self.task_news(key, task, title, words);
        }
        let offers = self.planner_mut().files.news();
        for offer in &offers {
            self.offer_came(offer);
        }
        for invite in self.planner_mut().invites.news() {
            self.invite_came(&invite);
        }
        for asked in self.planner_mut().approvals.news() {
            self.approval_came(&asked);
        }
        if let Some(said) = decided
            && let Some(window) = &mut self.tasks_window
        {
            window.approval_said(&said);
        }
        if let (Some(said), Some(window)) = (answered, &mut self.tasks_window) {
            window.invite_said(&said);
        }
        if let Some(window) = &mut self.tasks_window {
            window.hub_chat_message(message);
            window.lists_heard(refused.as_deref());
            window.arm_holder_timer();
        }
        if message["t"] == "removed" {
            if let Some(window) = &mut self.tasks_window {
                window.signed_out();
            }
            self.forget_news();
        }
        self.views_came(taken, message["t"] == "welcome");
        // Moving this computer's tasks waited for the hub's lists.
        if message["t"] == "welcome" && self.local_move {
            self.local_move_now();
        }
        if message["t"] == "welcome" {
            self.first_device_tasks();
            if let Some(window) = &mut self.tasks_window {
                window.menu_came();
                window.show_wanted();
            }
        }
        self.tasks_tell();
        self.draw_tasks();
    }

    /// Signed out: what the island says, or is to say, of that person's tasks goes.
    fn forget_news(&mut self) {
        let theirs = |alert: &super::alert::Alert| {
            use super::pages::Action;
            let hubs = match &alert.action {
                Some((_, Action::DeviceTask(hub, _) | Action::TaskDone(hub, ..))) => {
                    !hub.is_empty()
                }
                _ => false,
            };
            hubs || matches!(
                alert.key,
                "task-comment"
                    | "task-assigned"
                    | "task-rule"
                    | "invite"
                    | "approval"
                    | "people-file"
            )
        };
        let alerts = &mut self.island.alerts;
        alerts.keep_waiting(|alert| !theirs(alert));
        if alerts.shown.as_ref().is_some_and(theirs) {
            self.alert_done();
        }
    }

    /// What someone else did with a task of this person's, said on the island. One task's news replaces its last.
    fn task_news(&mut self, key: &'static str, task: String, title: String, subtitle: String) {
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        let before = self
            .shell
            .as_ref()
            .is_some_and(|shell| shell.hwnd == unsafe { GetForegroundWindow() });
        let read = before && self.tasks_window.as_ref().is_some_and(|w| w.reads(&task));
        if read || task.is_empty() || !self.settings.alert_tasks || self.quiet() {
            return;
        }
        self.post(task_alert(key, task, (title, subtitle)));
    }

    /// The views as the hub has them now, joined with this computer's; `taken`: what it took of one.
    fn views_came(&mut self, taken: Option<(String, Value)>, welcome: bool) {
        let board = self.planner_mut();
        let (heard, me) = (board.views_heard.take(), board.me.0.clone());
        if heard.is_none() && taken.is_none() {
            return;
        }
        let mut saved = match &self.tasks_window {
            Some(window) => window.saved.clone(),
            None => self.settings.window_views.clone(),
        };
        if let Some((id, view)) = taken {
            crate::views::told(&mut saved, &me, &id, &view);
        }
        if let Some(heard) = heard {
            let untold = crate::views::join(&mut saved, &heard, &me, &mut new_id);
            // Told once for each connection: were the hub to keep it otherwise, it would be told without an end.
            if untold && welcome {
                self.planner_mut().views_out = crate::views::untold(&saved, &me);
            }
        }
        if saved != self.settings.window_views {
            self.settings.window_views.clone_from(&saved);
            self.save_soon();
        }
        if let Some(window) = &mut self.tasks_window {
            window.views_came(saved);
        }
    }

    /// The person changed their views in the window: kept here, and told to a hub that keeps them.
    pub(super) fn views_changed(&mut self, mut saved: Vec<crate::planner::SavedView>) {
        let board = self.planner_mut();
        if board.keeps_views() {
            let me = board.me.0.clone();
            crate::views::name_new(&mut saved, &me, &mut new_id);
            board.views_out = crate::views::untold(&saved, &me);
        }
        if let Some(window) = &mut self.tasks_window {
            window.saved.clone_from(&saved);
        }
        self.settings.window_views = saved;
        self.save_soon();
        self.tasks_tell();
    }

    /// Someone invites this person: said on the island; the answer is given under the bell in Tasks.
    fn invite_came(&mut self, invite: &crate::invites::Invite) {
        self.post(super::alert::Alert {
            key: "invite",
            id: invite.id.clone(),
            lead: super::alert::Lead::Icon("isle-invite"),
            title: super::tasks_window::invite_words(invite),
            subtitle: super::ru::tr("Accept or decline it in Tasks").into_owned(),
            action: Some(("Show", super::pages::Action::Invites)),
            millis: 15_000,
            ..Default::default()
        });
    }

    /// An assistant asks for a yes: said on the island; what it wants to change is read, and answered, in Tasks.
    fn approval_came(&mut self, asked: &crate::approvals::Approval) {
        let title = super::ru::tr(asked.title()).into_owned();
        self.post(super::alert::Alert {
            key: "approval",
            id: asked.id.clone(),
            lead: super::alert::Lead::Icon("isle-bot"),
            title: super::ru::tr("{name} asks for your approval").replace("{name}", &asked.who),
            subtitle: match asked.about() {
                Some(about) => format!("{title}: {about}"),
                None => title,
            },
            action: Some(("Show", super::pages::Action::Approvals)),
            millis: 15_000,
            ..Default::default()
        });
    }

    /// Tasks with what the assistants ask to do.
    pub(super) fn open_approvals(&mut self) {
        self.open_tasks();
        if let Some(window) = &mut self.tasks_window {
            window.open_approvals();
        }
        self.tasks_tell();
        self.draw_tasks();
    }

    /// Whether an offered space has a new owner: said on the island and kept under the bell.
    fn offer_answered(&mut self, message: &Value, title: &str, subtitle: &str) {
        let args = &message["data"]["args"];
        let title = super::ru::tr(title)
            .replace("{name}", args["by"].as_str().unwrap_or_default())
            .replace("{place}", args["space"].as_str().unwrap_or_default());
        let subtitle = super::ru::tr(subtitle).into_owned();
        self.planner_mut()
            .note(format!("{title}. {subtitle}"), None);
        self.post(super::alert::Alert {
            key: "invite",
            id: args["space_id"].as_str().unwrap_or_default().to_owned(),
            lead: super::alert::Lead::Icon("isle-people"),
            title,
            subtitle,
            millis: 10_000,
            ..Default::default()
        });
    }

    /// Tasks with what waits under its bell.
    pub(super) fn open_invites(&mut self) {
        self.open_tasks();
        if let Some(window) = &mut self.tasks_window {
            window.show_feed();
        }
        self.draw_tasks();
    }

    /// Someone offers a file: said on the island, and kept in Tasks' notifications. Nothing is taken before a yes.
    fn offer_came(&mut self, offer: &Item) {
        if offer.is_text() {
            let title = super::ru::tr("{name} wants to send you text")
                .replace("{name}", &offer.person_name);
            self.planner_mut().note(title.clone(), None);
            self.post(super::alert::Alert {
                key: "people-file",
                id: offer.id.clone(),
                lead: super::alert::Lead::Icon("isle-text"),
                title,
                subtitle: super::ru::tr("Copy puts it on your clipboard").into_owned(),
                action: Some((
                    "Copy",
                    super::pages::Action::PeopleText(crate::people_files::key(&offer.id)),
                )),
                millis: 20_000,
                ..Default::default()
            });
            return;
        }
        let title =
            super::ru::tr("{name} wants to send you a file").replace("{name}", &offer.person_name);
        let mut subtitle = format!(
            "{} \u{b7} {}",
            offer.name,
            crate::transfers::size_text(offer.size)
        );
        if offer.executable {
            subtitle = format!(
                "{} \u{b7} {subtitle}",
                super::ru::tr("This file can run a program")
            );
        }
        self.planner_mut()
            .note(format!("{title}: \u{201C}{}\u{201D}", offer.name), None);
        self.post(super::alert::Alert {
            key: "people-file",
            id: offer.id.clone(),
            lead: super::alert::Lead::Icon("isle-save-symbolic"),
            title,
            subtitle,
            action: Some(("Show", super::pages::Action::PeopleFiles)),
            millis: 12_000,
            ..Default::default()
        });
    }

    /// Yes to the words someone offers, from the island or a notification.
    pub(super) fn take_text(&mut self, at: u64) {
        let board = self.planner_mut();
        if let Some(item) = board.files.by_key(at).cloned()
            && item.is_text()
        {
            board.take_offer(item);
        }
        self.tasks_tell();
        self.draw_tasks();
    }

    /// Someone's words are here: on the clipboard, and their beginning on the island.
    fn text_came(&mut self, id: String, words: String) {
        let copied = super::shelf::clipboard::put_text(self.island.hwnd, &words).is_some();
        let files = &mut self.planner_mut().files;
        let name = files
            .items
            .iter()
            .find(|item| item.id == id)
            .map(|item| item.person_name.clone())
            .unwrap_or_default();
        let subtitle = crate::people_files::glimpse(&words, 80);
        files.texts.insert(id.clone(), words);
        self.post(super::alert::Alert {
            key: "people-file",
            id,
            lead: super::alert::Lead::Icon("isle-check-symbolic"),
            title: super::ru::tr(if copied {
                "Text from {name} is on your clipboard"
            } else {
                "Text from {name}"
            })
            .replace("{name}", &name),
            subtitle,
            tone: Some(crate::look::GREEN),
            action: Some(("Show", super::pages::Action::PeopleFiles)),
            millis: 8000,
            ..Default::default()
        });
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
        if file == self.local_saved || !self.local_writable {
            return;
        }
        if let Some(dir) = super::sync::dir()
            && crate::local_tasks::save(&dir, file.as_ref()).is_ok()
        {
            self.local_saved = file;
        }
    }

    /// Changes the hub hasn't taken yet written to their file if they changed (removed once it has them all).
    fn unsent_save(&mut self, clock: &Clock) {
        let unsent = self.planner_mut().unsent(clock);
        self.planner_mut().unsent_count = unsent.as_ref().map_or(0, crate::unsent::Unsent::count);
        if unsent == self.unsent_saved || !self.unsent_writable {
            return;
        }
        if let Some(dir) = super::sync::dir()
            && crate::unsent::save(&dir, unsent.as_ref()).is_ok()
        {
            self.unsent_saved = unsent;
        }
    }

    /// What was typed and not added, and files still to go, written to their file if they changed.
    fn drafts_save(&mut self) {
        let drafts = self.planner_mut().drafts();
        if drafts == self.drafts_saved {
            return;
        }
        if let Some(dir) = super::sync::dir()
            && crate::drafts::save(&dir, &drafts).is_ok()
        {
            self.drafts_saved = drafts;
        }
    }

    /// The tasks agents have and the hot ones, told to the island.
    fn agents_told(&mut self) {
        let board = self.planner_mut();
        let (work, hot) = (board.agents_at_work(now_ms()), board.hot_work(today()));
        let twelve = super::twelve_hour(&self.settings);
        let news = self.island.reminders.set_work(work);
        if (self.island.reminders.set_hot(hot, twelve) || news)
            && self.island.shows_data(super::pages::Kind::Reminders)
        {
            self.redraw();
        }
    }

    /// What the planner has for the hub, sent; what it asks of files, done on threads.
    pub(super) fn tasks_tell(&mut self) {
        self.agents_told();
        for (id, theirs) in std::mem::take(&mut self.planner_mut().met) {
            self.met(id, theirs);
        }
        if let Some(window) = &mut self.tasks_window {
            window.say_unkept();
        }
        let clock = Clock {
            at_of: &at_of,
            ms_of: &ms_of,
            today: today(),
        };
        // By the hub's clock: it keeps the newer of two changes, and says when it took one.
        let now = super::sync::hub_now_ms();
        let board = self.planner_mut();
        let timed = board.time.current.as_ref().map(|one| one.task.clone());
        let timed = timed.and_then(|task| board.task_by_hub(&task));
        if timed.and_then(|id| board.task(id)).is_some_and(|t| t.done) {
            board.time.ended(now_ms());
        }
        let mut messages = board.changes(now, &clock, &mut new_id);
        messages.append(&mut board.outbox);
        let asks = std::mem::take(&mut board.asks);
        // On disk before it goes, and before tasks moved to the hub leave this computer's own file.
        self.unsent_save(&clock);
        for message in &messages {
            #[cfg(test)]
            super::assistant::asks::sent(message);
            send(message);
        }
        for ask in asks {
            files(ask);
        }
        self.marks_later(now);
        self.time_shown();
        self.local_save();
        self.drafts_save();
        self.local_awaited();
    }

    fn marks_later(&mut self, now: i64) {
        use windows::Win32::UI::WindowsAndMessaging::SetTimer;
        if let Some(at) = self.planner_mut().marks_again() {
            let wait = u32::try_from(at - now).unwrap_or(1).max(1);
            unsafe {
                SetTimer(Some(self.island.hwnd), MARKS_TIMER, wait, None);
            }
        }
    }

    /// This person's own time as the island shows it, and the wait for its next minute.
    fn time_shown(&mut self) {
        use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
        let board = self.planner_mut();
        let (time, online) = (board.time.clone(), board.online);
        let hwnd = self.island.hwnd;
        unsafe {
            match time.next_minute(now_ms()) {
                Some(ms) => {
                    SetTimer(Some(hwnd), TIME_TIMER, ms as u32 + 50, None);
                }
                None => {
                    let _ = KillTimer(Some(hwnd), TIME_TIMER);
                }
            }
        }
        if self.island.timer.set_work(&time, online, now_ms()) {
            self.island.changed(&self.graphics, &self.settings);
        }
    }

    /// Another minute of a task's time: asked of the hub, as another device may have stopped it.
    pub(super) fn time_minute(&mut self) {
        self.planner_mut().query_time();
        self.tasks_tell();
        self.draw_tasks();
    }

    /// A press on the island about the task worked on.
    pub(super) fn time_ask(&mut self, what: crate::my_time::Do) {
        use crate::my_time::Do;
        let time = &self.planner_mut().time;
        // The task itself, and the question of a forgotten timer, are in Tasks.
        if what == Do::Show || (time.running() && time.forgotten(now_ms()).is_some()) {
            self.open_tasks();
            if let Some(window) = &mut self.tasks_window {
                window.time_do(what);
            }
        } else if !time.busy && time.current.is_some() {
            let action = match what {
                Do::Stop => "stop",
                _ if time.running() => "pause",
                _ => "resume",
            };
            let board = self.planner_mut();
            let request = board.time.act(action, None, None);
            board.asks.push(Ask::Time(request));
        }
        self.tasks_tell();
        self.draw_tasks();
    }

    /// A task changed here and on another device while they were apart: what of the other's is not in sight.
    fn met(&mut self, id: u32, theirs: Option<String>) {
        let tr = super::ru::tr;
        let board = self.planner_mut();
        let Some(title) = board.task(id).map(|task| task.title.clone()) else {
            return;
        };
        let words = match theirs {
            Some(theirs) => tr(
                "\u{201C}{name}\u{201D} was renamed on another device too. Yours stays. The name there was \u{201C}{theirs}\u{201D}.",
            )
            .replace("{theirs}", &theirs),
            None => tr(
                "The note of \u{201C}{name}\u{201D} was changed on another device too. Both versions are in it.",
            )
            .into_owned(),
        };
        board.note(words.replace("{name}", &title), Some(id));
    }
}

/// What someone did with a task: its button and a press on it open the task.
pub(super) fn task_alert(
    key: &'static str,
    task: String,
    (title, subtitle): (String, String),
) -> super::alert::Alert {
    super::alert::Alert {
        key,
        id: task.clone(),
        lead: super::alert::Lead::Icon(if key == "task-comment" {
            "isle-chat"
        } else {
            "isle-user"
        }),
        title,
        title_lines: 2,
        subtitle,
        action: Some(("Open", super::pages::Action::DeviceTask(task, 0))),
        millis: 8_000,
        ..Default::default()
    }
}

/// What an automation says: its words first, its own name under them. A press opens the task they are about.
pub(super) fn rule_alert(data: &Value) -> Option<super::alert::Alert> {
    let text = |key: &str| -> String {
        let text = data[key].as_str().unwrap_or_default().trim();
        text.chars().take(crate::reminders::MAX_TEXT).collect()
    };
    let (name, words) = (text("title"), text("text"));
    let (title, subtitle) = if words.is_empty() {
        (name, words)
    } else {
        (words, name)
    };
    if title.is_empty() {
        return None;
    }
    let args = &data["args"];
    let task = args["task_id"].as_str().filter(|id| !id.is_empty());
    let one = args["run"].as_str().or(args["rule_id"].as_str());
    Some(super::alert::Alert {
        key: "task-rule",
        id: one.unwrap_or_default().to_owned(),
        lead: super::alert::Lead::Icon("isle-bell"),
        motion: Some(crate::motion::IconMotion::Ring),
        title,
        title_lines: 2,
        subtitle,
        action: task.map(|id| {
            let open = super::pages::Action::DeviceTask(id.to_owned(), 0);
            ("Open", open)
        }),
        millis: 8_000,
        ..Default::default()
    })
}

/// How something asked of a file between people went, from its thread. Returns the file and the person of an offer made from the Shelf, which the island tells of.
fn people_file(board: &mut Board, message: &Value) -> Option<(String, String)> {
    let mut offered = None;
    let book = &mut board.files;
    let status = message["status"]
        .as_u64()
        .and_then(|status| u16::try_from(status).ok());
    if let Some(number) = message["number"].as_u64() {
        if let Some(at) = book.sending.iter().position(|(known, ..)| *known == number) {
            let (_, file, person) = book.sending.remove(at);
            offered = book.aloud.remove(&number).then_some((file, person));
        }
        book.trouble = status.map(not_sent);
    } else if let Some(id) = message["id"].as_str() {
        book.busy.remove(id);
        book.trouble = if message["broken"] == true {
            Some("The file arrived damaged and was not saved. Try downloading it again.")
        } else {
            status.map(not_answered)
        };
    } else if status.is_some() {
        book.trouble = status.map(not_answered);
    }
    if message["transfer"].is_object() {
        book.put(&message["transfer"]);
    }
    if message["people"].is_array() {
        book.blocks(&message["people"]);
    }
    offered
}

type Line<'a> = (&'a str, u16, &'a std::sync::Arc<crate::line::Pin>, &'a str);

/// One request about files between people: its answer, or the hub's status if it said no (0: not reached).
fn people_ask((host, port, pin, token): Line, method: &str, path: &str) -> Result<Value, u16> {
    let wait = std::time::Duration::from_secs(20);
    match crate::line::request(host, port, pin, method, path, Some(token), None, wait) {
        Ok((status, body)) if (200..300).contains(&status) => Ok(body),
        Ok((status, _)) => Err(status),
        Err(_) => Err(0),
    }
}

fn people_request(dir: &std::path::Path, method: &str, path: &str) -> Result<Value, u16> {
    with_hub(dir, |host, port, pin, token| {
        match people_ask((host, port, pin, token), method, path) {
            Err(0) => None,
            answer => Some(answer),
        }
    })
    .unwrap_or(Err(0))
}

/// `item` said yes to if it still waits, fetched into Downloads and checked; only then the hub hears it was received.
fn take(dir: &std::path::Path, item: &Item) -> Value {
    let path = |what: &str| format!("/v1/transfers/{}/{what}", item.id);
    if item.waits()
        && let Err(status) = people_request(dir, "POST", &path("accept"))
    {
        return json!({"t": PEOPLE_FILE, "id": item.id, "status": status});
    }
    if item.is_text() {
        let words = with_hub(dir, |host, port, pin, token| {
            super::remote::take_text(host, port, pin, token, &item.id, &item.sha256)
        });
        return match words {
            Some(Some(words)) => {
                let _ = people_request(dir, "POST", &path("received"));
                json!({"t": PEOPLE_FILE, "id": item.id, "text": words})
            }
            Some(None) => json!({"t": PEOPLE_FILE, "id": item.id, "broken": true}),
            None => json!({"t": PEOPLE_FILE, "id": item.id, "status": 0}),
        };
    }
    let reporter = super::sync::Reporter::new("in", &item.name, &item.person_name);
    reporter.tell("going", 0, item.size, "");
    let saved = with_hub(dir, |host, port, pin, token| {
        super::remote::take_offer(
            host,
            port,
            pin,
            token,
            &item.id,
            &item.name,
            &item.sha256,
            &|done, size| reporter.progress(done, size),
        )
    });
    match saved {
        Some(Some(file)) => {
            reporter.tell("done", item.size, item.size, &file.to_string_lossy());
            // The file is here: the hub only keeps its copy a day longer if it does not hear.
            let _ = people_request(dir, "POST", &path("received"));
            json!({"t": PEOPLE_FILE, "id": item.id})
        }
        Some(None) => {
            reporter.tell("failed", item.size, item.size, "");
            json!({"t": PEOPLE_FILE, "id": item.id, "broken": true})
        }
        None => {
            reporter.tell("failed", 0, item.size, "");
            json!({"t": PEOPLE_FILE, "id": item.id, "status": 0})
        }
    }
}

/// How an offer went, told to the app's own thread.
fn offered(number: u64, send: impl FnOnce() -> Option<Result<Value, u16>>) {
    super::sync::tell(match send().unwrap_or(Err(0)) {
        Ok(transfer) => json!({"t": PEOPLE_FILE, "number": number, "transfer": transfer}),
        Err(status) => json!({"t": PEOPLE_FILE, "number": number, "status": status}),
    });
}

/// `work` with the clock here and today.
pub(super) fn with_clock<T>(work: impl FnOnce(&Clock) -> T) -> T {
    work(&Clock {
        at_of: &at_of,
        ms_of: &ms_of,
        today: today(),
    })
}

/// A picture from the clipboard was written only to be sent: it is on its task, or let go.
pub(super) fn sent_and_gone(path: &std::path::Path) {
    if path.starts_with(super::shelf::clipboard::pasted_dir()) {
        let _ = std::fs::remove_file(path);
    }
}

/// For the tests that play an assistant: one request with a body, by this device or with a token of its own.
#[cfg(test)]
pub(super) fn ask_hub(method: &str, path: &str, token: Option<&str>, body: &Value) -> Value {
    let dir = super::sync::dir().unwrap();
    with_hub(&dir, |host, port, pin, own| {
        let (token, wait) = (token.unwrap_or(own), std::time::Duration::from_secs(20));
        crate::line::request(host, port, pin, method, path, Some(token), Some(body), wait).ok()
    })
    .map(|(status, answer)| {
        assert!((200..300).contains(&status), "{path} {status} {answer}");
        answer
    })
    .unwrap()
}

/// Changes the work on a task; the hub's status, 0 if it was not reached.
fn change_work(dir: &std::path::Path, task: &str, body: &Value) -> u16 {
    let path = format!("/api/v1/tasks/{task}/work");
    let wait = std::time::Duration::from_secs(20);
    with_hub(dir, |host, port, pin, token| {
        let (token, body) = (Some(token), Some(body));
        crate::line::request(host, port, pin, "PATCH", &path, token, body, wait)
            .ok()
            .map(|(status, _)| status)
    })
    .unwrap_or(0)
}

/// A file put on a task, opened or taken off, or one between people, on a thread of its own.
pub(super) fn files(ask: Ask) {
    let Some(dir) = super::sync::dir() else {
        return;
    };
    if let Ask::Said(request) = &ask {
        LAST_SAID.store(request.number, std::sync::atomic::Ordering::SeqCst);
    }
    let _ = thread::Builder::new()
        .name("ondaero-task-file".into())
        .spawn(move || match ask {
            Ask::Offers(number) => {
                if let Ok(team) = people_request(&dir, "GET", "/api/v1/spaces") {
                    super::sync::tell(
                        json!({"t": OFFERS, "number": number, "offers": team["owner_offers"]}),
                    );
                }
            }
            Ask::Approvals(number) => {
                let all = match people_request(&dir, "GET", "/api/v1/approvals") {
                    Ok(all) => all,
                    // An older hub, where assistants never ask.
                    Err(404) => json!({}),
                    Err(_) => Value::Null,
                };
                super::sync::tell(json!({"t": APPROVALS, "number": number, "all": all}));
            }
            Ask::Work { number, task } => {
                let path = format!("/api/v1/tasks/{task}");
                if let Ok(task) = people_request(&dir, "GET", &path) {
                    let work = &task["work"];
                    super::sync::tell(json!({"t": WORK, "number": number, "work": work}));
                }
            }
            Ask::Routine(message) => super::sync::send(&message),
            Ask::Said(request) => {
                // Once the typing rests.
                thread::sleep(std::time::Duration::from_millis(400));
                if LAST_SAID.load(std::sync::atomic::Ordering::SeqCst) != request.number {
                    return;
                }
                let wait = std::time::Duration::from_secs(10);
                let answer = with_hub(&dir, |host, port, pin, token| {
                    let path = &request.path;
                    crate::line::request(host, port, pin, "GET", path, Some(token), None, wait).ok()
                });
                let (status, said) = answer.unwrap_or_default();
                let told =
                    json!({"t": SAID, "number": request.number, "status": status, "said": said});
                super::sync::tell(told);
            }
            Ask::Past(request) => {
                use crate::past::Of;
                let call = |method: &str, path: &str, body: Option<&Value>| {
                    let wait = std::time::Duration::from_secs(20);
                    let answer = with_hub(&dir, |host, port, pin, token| {
                        crate::line::request(host, port, pin, method, path, Some(token), body, wait)
                            .ok()
                    });
                    match answer {
                        Some((200..300, said)) => Ok(said),
                        other => Err(other.map_or(0, |(status, _)| status)),
                    }
                };
                let mut told = json!({"t": PAST, "number": request.number});
                for step in &request.steps {
                    if let Err(status) = call(step.method, &step.path, step.body.as_ref()) {
                        told["status"] = json!(status);
                        break;
                    }
                }
                told["said"] = match &request.of {
                    Of::Bin => call("GET", "/api/v1/bin", None).unwrap_or_default(),
                    Of::Task(id) => {
                        let path = format!("/api/v1/tasks/{id}");
                        let past = call("GET", &format!("{path}/past"), None);
                        match (call("GET", &path, None), past) {
                            (Ok(task), Ok(mut past)) => {
                                past["task"] = task;
                                past
                            }
                            _ => Value::Null,
                        }
                    }
                };
                super::sync::tell(told);
            }
            Ask::Rules(request) => {
                let call = |method: &str, path: &str, body: Option<&Value>| {
                    let wait = std::time::Duration::from_secs(20);
                    let answer = with_hub(&dir, |host, port, pin, token| {
                        crate::line::request(host, port, pin, method, path, Some(token), body, wait)
                            .ok()
                    });
                    match answer {
                        Some((200..300, said)) => Ok(said),
                        other => Err(other.map_or(0, |(status, _)| status)),
                    }
                };
                let mut told = json!({"t": RULES, "number": request.number});
                for step in &request.steps {
                    if let Err(status) = call(step.method, &step.path, step.body.as_ref()) {
                        told["status"] = json!(status);
                        break;
                    }
                }
                told["said"] = call("GET", "/api/v1/rules", None).unwrap_or_default();
                super::sync::tell(told);
            }
            Ask::Time(request) => {
                let wait = std::time::Duration::from_secs(20);
                let answer = with_hub(&dir, |host, port, pin, token| {
                    let (method, path) = (request.method, &request.path);
                    let (token, body) = (Some(token), request.body.as_ref());
                    crate::line::request(host, port, pin, method, path, token, body, wait).ok()
                });
                let mut told = json!({"t": TIME, "number": request.number,
                                      "pressed": request.method != "GET"});
                match answer {
                    Some((200..300, time)) => told["time"] = time,
                    Some((status, _)) => told["status"] = json!(status),
                    None => told["status"] = json!(0),
                }
                super::sync::tell(told);
            }
            Ask::Free { task } => {
                let status = change_work(&dir, &task, &json!({"agent_id": null}));
                // The hub tells every device once it is so.
                if !(200..300).contains(&status) {
                    super::sync::tell(json!({"t": NOT_FREED, "status": status}));
                }
            }
            Ask::Web(url) => super::remote::open(&url),
            Ask::Decide { id, yes } => {
                let what = if yes { "approve" } else { "reject" };
                let path = format!("/api/v1/approvals/{id}/{what}");
                let mut told = json!({"t": DECIDED, "id": id, "yes": yes});
                match people_request(&dir, "POST", &path) {
                    Ok(done) => told["done"] = done,
                    Err(status) => told["status"] = json!(status),
                }
                super::sync::tell(told);
            }
            Ask::Upload {
                number,
                task,
                path,
                stop,
            } => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let told = std::cell::Cell::new(None::<std::time::Instant>);
                let going = |sent: u64, size: u64| {
                    let now = std::time::Instant::now();
                    let soon = std::time::Duration::from_millis(150);
                    if sent < size && told.get().is_some_and(|at| now - at < soon) {
                        return;
                    }
                    told.set(Some(now));
                    super::sync::tell(json!({"t": FILE_GOING, "number": number, "sent": sent}));
                };
                let answer = with_hub(&dir, |host, port, pin, token| {
                    match super::remote::attach(host, port, pin, token, &task, &path, &going, &stop)
                    {
                        Err(0) => None,
                        other => Some(other),
                    }
                });
                // The hub tells every device of the task's space (this one too) once the file is on it.
                match answer {
                    Some(Ok(file)) => {
                        // Let go after all of it went: it is taken off again.
                        if stop.is_set()
                            && let Some(id) = file["id"].as_str()
                        {
                            with_hub(&dir, |host, port, pin, token| {
                                super::remote::detach(host, port, pin, token, id)
                            });
                        }
                        super::sync::tell(json!({"t": FILE_UP, "number": number, "file": file}));
                    }
                    refused => {
                        let status = refused.and_then(Result::err).unwrap_or(0);
                        super::sync::tell(json!({
                            "t": FILE_REFUSED, "number": number, "status": status, "name": name
                        }));
                    }
                }
            }
            Ask::Picture { id, name } => {
                let folder = std::env::temp_dir().join("Ondaero").join("Pictures");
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
                let bytes = path.as_ref().and_then(|path| std::fs::read(path).ok());
                // Only its pixels are kept, and in memory.
                if let Some(path) = &path {
                    let _ = std::fs::remove_file(path);
                }
                super::note_pictures::came(&id, bytes.as_deref());
                super::sync::tell(json!({"t": PICTURE}));
            }
            Ask::Save { id, name } => {
                let path: Option<PathBuf> = with_hub(&dir, |host, port, pin, token| {
                    let folder = PathBuf::from(std::env::var_os("USERPROFILE")?).join("Downloads");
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
                super::sync::tell(match path {
                    Some(_) => json!({"t": FILE_SAVED, "name": name}),
                    None => json!({"t": FILE_REFUSED, "status": 0, "name": name}),
                });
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
            Ask::Offer { number, to, path } => offered(number, || {
                with_hub(&dir, |host, port, pin, token| {
                    match super::remote::offer(host, port, pin, token, &to, &path) {
                        Err(0) => None,
                        other => Some(other),
                    }
                })
            }),
            Ask::OfferText { number, to, text } => offered(number, || {
                with_hub(
                    &dir,
                    |host, port, pin, token| match super::remote::offer_text(
                        host, port, pin, token, &to, &text,
                    ) {
                        Err(0) => None,
                        other => Some(other),
                    },
                )
            }),
            Ask::Take { item } => super::sync::tell(take(&dir, &item)),
            Ask::Answer { id, answer } => {
                let path = format!("/v1/transfers/{id}/{}", answer.path());
                super::sync::tell(match people_request(&dir, "POST", &path) {
                    Ok(_) => json!({"t": PEOPLE_FILE, "id": id}),
                    Err(status) => json!({"t": PEOPLE_FILE, "id": id, "status": status}),
                });
                if answer == crate::people_files::Answer::Block {
                    blocks(&dir);
                }
            }
            Ask::Blocks => blocks(&dir),
            Ask::Unblock { person } => {
                let path = format!("/v1/transfer-blocks/{person}");
                match people_request(&dir, "DELETE", &path) {
                    Ok(_) | Err(404) => blocks(&dir),
                    Err(status) => super::sync::tell(json!({"t": PEOPLE_FILE, "status": status})),
                }
            }
            Ask::Marks { task, change } => {
                let status = change_work(&dir, &task, &change);
                // The hub tells every device once it has it.
                super::sync::tell(
                    json!({"t": MARKS_TOLD, "status": status, "task": task, "change": change}),
                );
            }
            Ask::Remove { id, name } => {
                let done = with_hub(&dir, |host, port, pin, token| {
                    super::remote::detach(host, port, pin, token, &id)
                });
                if done != Some(true) {
                    super::sync::tell(json!({"t": FILE_REFUSED, "status": 0, "name": name}));
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::people_files::{Answer, Book, Status};

    #[test]
    fn an_automation_says_its_words_and_opens_its_task() {
        use crate::win::pages::Action;
        let said = |data: serde_json::Value| super::rule_alert(&data);
        let data = json!({"title": "Late", "text": "Flour is late", "args": {"task_id": "t1", "run": "r1", "rule_id": "a"}});
        let alert = said(data).unwrap();
        assert_eq!(
            (alert.title.as_str(), alert.subtitle.as_str()),
            ("Flour is late", "Late")
        );
        assert_eq!(alert.id, "r1");
        assert!(matches!(alert.action, Some((_, Action::DeviceTask(id, 0))) if id == "t1"));
        // At an hour, or stopped: there is no task to open.
        let alert =
            said(json!({"title": "Morning", "text": "", "args": {"rule_id": "a"}})).unwrap();
        assert_eq!((alert.title.as_str(), alert.id.as_str()), ("Morning", "a"));
        assert!(alert.action.is_none());
        assert!(said(json!({"text": " "})).is_none());
    }

    #[test]
    fn a_file_not_sent_says_why_and_leaves_its_row() {
        let mut board = Board::empty();
        board.files.sending = vec![
            (0, "a".into(), "Olga".into()),
            (1, "b".into(), "Olga".into()),
        ];
        people_file(
            &mut board,
            &json!({"t": PEOPLE_FILE, "number": 0, "status": 403}),
        );
        assert_eq!(board.files.sending.len(), 1);
        assert_eq!(board.files.trouble, Some(not_sent(403)));
        people_file(
            &mut board,
            &json!({"t": PEOPLE_FILE, "number": 1, "transfer": {"id": "t", "incoming": false, "status": "offered"}}),
        );
        assert!(board.files.sending.is_empty() && board.files.trouble.is_none());
        assert_eq!(board.files.items[0].id, "t");
    }

    #[test]
    fn an_answer_that_fails_can_be_tried_again() {
        let mut board = Board::empty();
        board.files.busy.insert("t".into());
        people_file(
            &mut board,
            &json!({"t": PEOPLE_FILE, "id": "t", "broken": true}),
        );
        assert!(board.files.busy.is_empty());
        assert!(board.files.trouble.unwrap().contains("damaged"));
        people_file(
            &mut board,
            &json!({"t": PEOPLE_FILE, "people": [{"person_id": "o", "name": "Olga"}]}),
        );
        assert_eq!(board.files.blocked, [("o".to_owned(), "Olga".to_owned())]);
    }

    /// Against a test hub with two people who share a space: its address in `ONDAERO_TEST_CLOUD`, their devices'
    /// tokens in `ONDAERO_TEST_TOKEN` and `ONDAERO_TEST_OTHER`, and `USERPROFILE` somewhere to download to.
    #[test]
    #[ignore = "needs a test hub: ONDAERO_TEST_CLOUD, ONDAERO_TEST_TOKEN, ONDAERO_TEST_OTHER"]
    fn a_real_hub_passes_a_file_from_one_person_to_another() {
        let var = |name: &str| std::env::var(name).unwrap();
        let at = crate::cloud::Endpoint::parse(&var("ONDAERO_TEST_CLOUD")).unwrap();
        let base = std::env::temp_dir().join(format!("ondaero-people-{}", std::process::id()));
        let home = |token: &str, name: &str| {
            let dir = base.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            at.hub("", "", "").save(&dir).unwrap();
            assert!(super::super::secret::keep(&dir, &var(token)));
            dir
        };
        let (mine, other) = (
            home("ONDAERO_TEST_TOKEN", "a"),
            home("ONDAERO_TEST_OTHER", "b"),
        );
        let list = |dir: &std::path::Path| {
            let mut book = Book::default();
            let found = people_request(dir, "GET", "/v1/transfers").unwrap();
            for transfer in found["transfers"].as_array().unwrap() {
                book.put(transfer);
            }
            book.items
        };
        let send = |name: &str, words: &str| {
            let file = base.join(name);
            std::fs::write(&file, words).unwrap();
            with_hub(&mine, |host, port, pin, token| {
                Some(super::super::remote::offer(
                    host, port, pin, token, "u2", &file,
                ))
            })
            .unwrap()
        };
        people_request(&other, "DELETE", "/v1/transfer-blocks/u1").ok();

        let id = send("План & co.txt", "hello").unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let item = list(&other).into_iter().find(|i| i.id == id).unwrap();
        assert!(item.waits() && item.name == "План & co.txt" && item.person_name == "Test");
        // A file that is not what the hub took in is not kept, and can be fetched again.
        let wrong = Item {
            sha256: "00".into(),
            ..item.clone()
        };
        assert_eq!(take(&other, &wrong)["broken"], true);
        let item = list(&other).into_iter().find(|i| i.id == id).unwrap();
        assert_eq!(item.status, Status::Accepted);
        let done = take(&other, &item);
        assert!(
            done["status"].is_null() && done["broken"].is_null(),
            "{done}"
        );
        let saved = PathBuf::from(var("USERPROFILE"))
            .join("Downloads")
            .join("План & co.txt");
        assert_eq!(std::fs::read_to_string(&saved).unwrap(), "hello");
        assert!(
            std::fs::read_to_string(format!("{}:Zone.Identifier", saved.display()))
                .unwrap()
                .contains("ZoneId=3")
        );
        assert_eq!(
            list(&mine).into_iter().find(|i| i.id == id).unwrap().status,
            Status::Done
        );
        assert_eq!(
            take(
                &other,
                &Item {
                    status: Status::Offered,
                    ..item
                }
            )["status"],
            409
        );

        // Words: offered as a file of their own, read by the other, and left on neither disk.
        let words = "Привет \u{1F680}\nsecond line";
        let sent = with_hub(&mine, |host, port, pin, token| {
            Some(super::super::remote::offer_text(
                host, port, pin, token, "u2", words,
            ))
        })
        .unwrap()
        .unwrap();
        let item = list(&other)
            .into_iter()
            .find(|i| i.id == sent["id"].as_str().unwrap())
            .unwrap();
        assert!(item.waits() && item.is_text());
        assert_eq!(take(&other, &item)["text"], words);
        let done = list(&mine).into_iter().find(|i| i.id == item.id).unwrap();
        assert_eq!(done.status, Status::Done);
        let left = std::fs::read_dir(std::env::temp_dir().join("Ondaero"))
            .map(|found| {
                found
                    .flatten()
                    .filter(|f| f.file_name().to_string_lossy().starts_with("text-"))
                    .count()
            })
            .unwrap_or(0);
        assert_eq!(left, 0);

        let id = send("b.txt", "x").unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        people_request(
            &other,
            "POST",
            &format!("/v1/transfers/{id}/{}", Answer::Block.path()),
        )
        .unwrap();
        assert_eq!(send("c.txt", "x"), Err(403));
        people_request(&other, "DELETE", "/v1/transfer-blocks/u1").unwrap();
        let id = send("c.txt", "x").unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        people_request(
            &mine,
            "POST",
            &format!("/v1/transfers/{id}/{}", Answer::Cancel.path()),
        )
        .unwrap();
        assert_eq!(
            list(&other)
                .into_iter()
                .find(|i| i.id == id)
                .unwrap()
                .status,
            Status::Cancelled
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
