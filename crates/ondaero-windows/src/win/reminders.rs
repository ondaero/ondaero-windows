// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::ffi::c_void;
use std::path::Path;

use ondaero_core::reminders::Reminders;
use ondaero_core::todo::TodoList;
use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, SYSTEMTIME, WPARAM};
use windows::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTSFreeMemory,
    WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    CloseThreadpoolTimer, CreateThreadpoolTimer, PTP_CALLBACK_INSTANCE, PTP_TIMER,
    SetThreadpoolTimer, WaitForThreadpoolTimerCallbacks,
};
use windows::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    TzSpecificLocalTimeToSystemTime,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer, WM_APP};
use windows::core::PWSTR;

use super::App;
use super::alert::{Alert, Lead};
use super::decision::{Button, Decision};
use super::field::Said;
use super::island::now_ms;
use super::pages::Kind;
use super::pages::reminders::{Ask, Listed, NEW, RENAME};
use crate::layout::State;
use crate::reminders::Kept;

/// What its work off the island's thread sends the island's window: itself as Isle starts (wParam 0), and its clock
/// timer when it rings (RANG).
pub const MESSAGE: u32 = WM_APP + 7;
const RANG: usize = 1;
/// Its timers' ids on the island's window: 12 and 13.
pub const TIMERS: [usize; 2] = [12, 13];
/// A due reminder waiting for the island to show it (open, showing another alert), and the page's (a ticked reminder
/// done lingering, or folded away).
const DUE_TIMER: usize = TIMERS[0];
const PAGE_TIMER: usize = TIMERS[1];
/// A reminder's alert shows this long (alerts.js's REMINDER_DURATION).
const REMINDER_MS: u32 = 8000;
/// A reminder told later than this says when it was.
const LATE_MS: i64 = 2 * 60_000;
/// A task's reminder put off comes back after this long.
const SNOOZE_MS: i64 = 10 * 60_000;
/// How late Windows may ring the clock timer, to ring it with others it has then.
const TIMER_SLACK_MS: u32 = 1000;
const NAP_MS: i64 = 30_000;
const DAY_NAP_MS: i64 = 10 * 60_000;
/// One due and waiting for the island (open, showing another alert) is looked at again this soon; while no one
/// could see it (the computer locked, a full-screen app in front), this often.
const RETRY_MS: i64 = 1_000;
const AWAY_RETRY_MS: i64 = 5_000;
/// A reminder's alert, its id the reminder's own, so two due together wait their turn instead of one replacing the
/// other (alerts.js's `reminder:${id}`). An event's (win/calendar.rs) waits for someone to see it the same way.
const KEY: &str = "reminder";
const STICKY: [&str; 2] = [KEY, "meeting"];
/// No one has touched the keyboard or the pointer for this long: away (controller.js's IDLE_MS). A reminder's
/// alert then stays, looked at again this often.
const IDLE_MS: u32 = 60_000;
const AWAY_LOOK_MS: u32 = 1_000;
/// FILETIME counts from 1601, in tenths of a microsecond; the Unix epoch is this far in.
const EPOCH_TICKS: u64 = 116_444_736_000_000_000;

/// The task of each timed reminder that is one's, by the reminder's id: its id on the hub, else here.
type Later = std::collections::HashMap<u64, (String, u32)>;

pub struct Service {
    first_snapshot: bool,
    /// The Reminders page's list (todo.json), and the timed reminders (reminders.json), beside Settings.
    pub(super) todo: Kept<TodoList>,
    /// The tasks as the server last had them (todo-shared.json): what of the list is still to tell, across restarts.
    pub(super) shared: Kept<crate::sync::Known>,
    /// The list could not be written last time: until it is, neither is what the server had of it.
    unsaved: std::cell::Cell<bool>,
    /// Where they are kept.
    dir: std::path::PathBuf,
    timed: Kept<Reminders>,
    /// Due reminders handed to the island as alerts and not yet seen on it.
    posted: Vec<u64>,
    /// The timed reminders that are a task's, put off: the task by its id on the hub, else here.
    later: Kept<Later>,
    /// Of those the hub told late: how many others were missed.
    more: std::collections::HashMap<u64, u64>,
    /// The reminders of this computer's own tasks, which no hub rings.
    watch: Kept<crate::reminders::Watch>,
    /// The day it is: its first millisecond.
    today: i64,
    /// A reminder's alert waited on screen while no one was there.
    waited: bool,
    /// The lists' next moment, on Windows' clock.
    clock: Option<ClockTimer>,
}

/// A timer of Windows' thread pool set to a time on Windows' clock, not to a wait: telling the island's window
/// MESSAGE with RANG.
struct ClockTimer(PTP_TIMER);

impl ClockTimer {
    fn new(hwnd: HWND) -> Option<Self> {
        unsafe { CreateThreadpoolTimer(Some(rang), Some(hwnd.0), None) }
            .ok()
            .map(Self)
    }

    /// Rings at `at` (epoch ms).
    fn set(&self, at: i64) {
        let ticks = (at.max(0) as u64) * 10_000 + EPOCH_TICKS;
        let due = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        unsafe { SetThreadpoolTimer(self.0, Some(&due), 0, Some(TIMER_SLACK_MS)) };
    }
}

impl Drop for ClockTimer {
    fn drop(&mut self) {
        unsafe {
            SetThreadpoolTimer(self.0, None, 0, None);
            WaitForThreadpoolTimerCallbacks(self.0, true);
            CloseThreadpoolTimer(self.0);
        }
    }
}

/// The clock timer rang, on a thread of the pool.
unsafe extern "system" fn rang(_: PTP_CALLBACK_INSTANCE, window: *mut c_void, _: PTP_TIMER) {
    unsafe {
        let _ = PostMessageW(Some(HWND(window)), MESSAGE, WPARAM(RANG), LPARAM(0));
    }
}

impl Service {
    /// Starts it for the island's window `hwnd`, its files in `dir` (beside Settings): the lists read, those
    /// ticked off before today gone (as isled drops them as it starts).
    pub fn start(hwnd: HWND, dir: &Path) -> Self {
        let today = start_of_day(now_ms());
        let (mut todo, mut shared) = crate::reminders::load_todo(dir);
        let timed: Kept<Reminders> = Kept::load(dir.join("reminders.json"));
        let mut later: Kept<Later> = Kept::load(dir.join("reminders-tasks.json"));
        // A task of this computer alone may have another number after a start: its reminder is then its words.
        let kept = timed.value.items();
        later
            .value
            .retain(|id, (hub, _)| !hub.is_empty() && kept.iter().any(|one| one.id == *id));
        let sent = &mut crate::sync::SentTasks::new();
        if crate::sync::drop_done_before(&mut todo.value, &mut shared.value, sent, today) {
            let _ = todo.save();
        }
        let _ = shared.save();
        // Shown once the island is up: the list on its page, and any reminder due while Isle was off.
        unsafe {
            let _ = PostMessageW(Some(hwnd), MESSAGE, WPARAM(0), LPARAM(0));
        }
        Self {
            first_snapshot: true,
            todo,
            shared,
            unsaved: std::cell::Cell::new(false),
            dir: dir.to_owned(),
            timed,
            posted: Vec::new(),
            later,
            more: std::collections::HashMap::new(),
            watch: Kept::load(dir.join("reminders-local.json")),
            today,
            waited: false,
            clock: ClockTimer::new(hwnd),
        }
    }
}

impl App {
    /// A click on its page.
    pub(super) fn reminders_ask(&mut self, ask: Ask) {
        match ask {
            // The press already put the caret where it landed (`win::field`).
            Ask::Field(NEW) => self.island.reminders.reveal_new(),
            Ask::Field(_) => self.island.reminders.reveal_renamed(),
            Ask::New => {
                self.island.reminders.show(Listed::Mine);
                self.focus_field((Kind::Reminders, NEW));
                self.island.reminders.reveal_new();
                self.redraw();
            }
            Ask::Tick(id) => {
                if self.island.reminders.tick(id) {
                    self.reminders_page_timer();
                    self.redraw();
                }
            }
            Ask::Open(id) => {
                if let Some(hub) = self.reminders.todo.value.shared_id(id).map(str::to_owned) {
                    self.open_task_window(Some(&hub));
                    return;
                }
                // Island-only reminders have no planner ID. Keep inline editing for those.
                // Windows keeping the keyboard elsewhere, the title stays as it is.
                if self.island.reminders.start_rename(id)
                    && !self.focus_field((Kind::Reminders, RENAME))
                {
                    self.island.reminders.rename = None;
                }
                self.redraw();
            }
            Ask::Remove(id) => {
                // Once: a double click would ask to delete what is gone already.
                if self.reminders.todo.value.remove(id) {
                    self.reminders_saved();
                }
            }
            Ask::All => self.open_task_window(None),
            Ask::Agents => {
                self.island.reminders.turn(Listed::Agents);
                self.redraw();
            }
            Ask::Hot => {
                self.island.reminders.turn(Listed::Hot);
                self.redraw();
            }
            Ask::Work(hub) => self.open_task_window(Some(&hub)),
        }
    }

    /// Its MESSAGE came: Isle has started, or its clock timer rang.
    pub(super) fn reminders_message(&mut self, wparam: WPARAM, _lparam: LPARAM) {
        if wparam.0 != RANG {
            self.reminders_show();
            self.device_tasks(false);
        }
        self.reminders_tick();
    }

    /// One of its TIMERS fired.
    pub(super) fn reminders_timer(&mut self, id: usize) {
        if id == DUE_TIMER {
            self.reminders_tick();
        } else {
            self.reminders_folded();
        }
    }

    /// What one of its fields said; whether typing in it goes on (tasks.js's `_add`, `_stopAdding` and the
    /// rename's `finish`).
    pub(super) fn reminders_field(&mut self, which: u8, said: Said) -> bool {
        match (which, said) {
            // Enter adds it and leaves the field ready for the next.
            (NEW, Said::Enter) => {
                let title = self.island.reminders.new.edit.text().trim().to_owned();
                if title.is_empty() {
                    return true;
                }
                if crate::reminders::add_todo(&mut self.reminders.todo.value, &title).is_ok() {
                    self.island.reminders.new.edit.clear();
                    self.reminders_saved();
                    self.island.reminders.reveal_new();
                } else {
                    // Not added (the list full): what was typed stays, to add once there is room, and the page
                    // says why.
                    self.island.reminders.refused =
                        crate::reminders::add_refused(&self.reminders.todo.value);
                    self.island.reminders.reveal_new();
                }
                true
            }
            // Esc clears it and gives the keyboard back; a press elsewhere leaves what is typed.
            (NEW, Said::Escape) => {
                self.island.reminders.new.edit.clear();
                self.island.reminders.refused = None;
                false
            }
            (RENAME, said) => {
                let Some((id, field)) = self.island.reminders.rename.take() else {
                    return false;
                };
                // Enter or a press elsewhere keeps the new name (as in Files); Esc, the old. Left as it was, it does
                // not undo a name given elsewhere meanwhile.
                let title = field.edit.text().trim().to_owned();
                let renamed = said != Said::Escape
                    && !title.is_empty()
                    && title != self.island.reminders.renamed_from.trim()
                    && self
                        .reminders
                        .todo
                        .value
                        .items()
                        .iter()
                        .any(|item| item.id == id && item.title != title)
                    && crate::reminders::rename_todo(&mut self.reminders.todo.value, id, &title);
                if renamed {
                    self.reminders.save_todo();
                }
                self.reminders_show();
                false
            }
            _ => false,
        }
    }

    /// A reminder added from elsewhere (a copy on the Shelf); whether it was (not one without words).
    pub(super) fn reminders_add(&mut self, title: &str) -> bool {
        let added = crate::reminders::add_todo(&mut self.reminders.todo.value, title).is_ok();
        if added {
            self.reminders_saved();
        }
        added
    }

    /// The page came on screen.
    pub(super) fn reminders_shown(&mut self) {
        self.island.reminders.shown();
    }

    /// The page went (another tab, the island closed): those ticked are done now, nothing left half way.
    pub(super) fn reminders_left(&mut self) {
        let done = self.island.reminders.leave();
        unsafe {
            let _ = KillTimer(Some(self.island.hwnd), PAGE_TIMER);
        }
        let now = now_ms();
        let mut changed = false;
        for id in done {
            changed |= self.reminders.todo.value.set_done(id, true, now);
        }
        if changed {
            self.reminders_saved();
        }
    }

    /// A timed reminder `delay_ms` from now: "remind me in ten minutes to…", as the assistant asks isled
    /// (`Reminders1.Add`). Nothing else sets one, on GNOME as here.
    pub(super) fn remind(&mut self, text: &str, delay_ms: i64) -> Option<u64> {
        let id =
            crate::reminders::remind(&mut self.reminders.timed.value, text, delay_ms, now_ms())?;
        let _ = self.reminders.timed.save();
        self.reminders_tick();
        Some(id)
    }

    /// The assistant cancels a timed reminder; whether it was there.
    pub(super) fn reminder_cancel(&mut self, id: u64) -> bool {
        if !self.reminders.timed.value.dismiss(id) {
            return false;
        }
        let _ = self.reminders.timed.save();
        self.reminders_tick();
        true
    }

    /// The assistant adds a to-do; its id, or why not.
    pub(super) fn todo_add(&mut self, title: &str) -> Result<u64, String> {
        let id = crate::reminders::add_todo(&mut self.reminders.todo.value, title)?;
        self.reminders_saved();
        Ok(id)
    }

    /// The assistant ticks a to-do off; whether it was there, and open.
    pub(super) fn todo_done(&mut self, id: u64) -> bool {
        let done = self.reminders.todo.value.set_done(id, true, now_ms());
        if done {
            self.reminders_saved();
        }
        done
    }

    /// A to-do named otherwise than on the island, for a test.
    #[cfg(test)]
    pub(super) fn todo_rename(&mut self, id: u64, title: &str) {
        assert!(crate::reminders::rename_todo(
            &mut self.reminders.todo.value,
            id,
            title
        ));
        self.reminders_saved();
    }

    /// The assistant deletes a to-do; whether it was there.
    pub(super) fn todo_remove(&mut self, id: u64) -> bool {
        let removed = self.reminders.todo.value.remove(id);
        if removed {
            self.reminders_saved();
        }
        removed
    }

    /// The alert on show is a reminder and no one is there to see it: it stays, its time not running (alerts.js's
    /// `sticky`, controller.js's `_timeAlert`), looked at again in a moment; once someone is back.
    pub(super) fn reminder_waits(&mut self) -> Option<u32> {
        let reminder = self.island.state == State::Alert
            && self
                .island
                .alerts
                .shown
                .as_ref()
                .is_some_and(|alert| STICKY.contains(&alert.key));
        if !reminder {
            self.reminders.waited = false;
            return None;
        }
        if away() {
            self.reminders.waited = true;
            return Some(AWAY_LOOK_MS);
        }
        std::mem::take(&mut self.reminders.waited).then_some(REMINDER_MS)
    }

    /// The list changed: saved, and shown.
    pub(super) fn reminders_saved(&mut self) {
        self.reminders.save_todo();
        self.reminders_show();
    }

    fn reminders_show(&mut self) {
        self.island.reminders.set_list(&self.reminders.todo.value);
        self.island.changed(&self.graphics, &self.settings);
        // The other devices told of what changed (Isle Sync).
        self.sync_tasks();
    }

    /// Those ticked that folded away are done (tasks.js's SetDone after LEAVE_MS); the next one awaited.
    fn reminders_folded(&mut self) {
        let gone = self.island.reminders.folded_away();
        let now = now_ms();
        let mut changed = false;
        for id in gone {
            changed |= self.reminders.todo.value.set_done(id, true, now);
        }
        if changed {
            self.reminders_saved();
        }
        self.reminders_page_timer();
    }

    /// The page's timer for the next ticked reminder to fold away or be gone (frames are drawn meanwhile).
    fn reminders_page_timer(&mut self) {
        let hwnd = self.island.hwnd;
        unsafe {
            match self.island.reminders.next_moment() {
                Some(wait) => {
                    SetTimer(
                        Some(hwnd),
                        PAGE_TIMER,
                        (wait.as_millis() as u32).max(10),
                        None,
                    );
                }
                None => {
                    let _ = KillTimer(Some(hwnd), PAGE_TIMER);
                }
            }
        }
    }

    /// The lists' time came: a new day drops yesterday's ticked ones (isled's midnight), a timed reminder due shows.
    pub(super) fn reminders_tick(&mut self) {
        let now = now_ms();
        let today = start_of_day(now);
        if today != self.reminders.today {
            self.reminders.today = today;
            let dropped = crate::sync::drop_done_before(
                &mut self.reminders.todo.value,
                &mut self.reminders.shared.value,
                &mut self.sync.sent_tasks,
                today,
            );
            if dropped {
                self.reminders_saved();
            }
            self.reminders.save_shared();
            // My day is another day's now, with a hub or without one.
            self.tasks_tell();
            self.draw_tasks();
        }
        self.local_alerts(now);
        self.reminders_alerts(now);
        self.reminders_wake(now);
    }

    /// Each due reminder handed to the island as an alert, and kept until it was on screen (isled keeps it until the
    /// island says so: reminders.js's `done`), so one that couldn't show.
    fn reminders_alerts(&mut self, now: i64) {
        // One handed over is on show: seen now, with GNOME's chime (its `onShown`).
        if let Some(id) = self.reminder_on_show()
            && let Some(at) = self
                .reminders
                .posted
                .iter()
                .position(|posted| *posted == id)
        {
            self.reminders.posted.remove(at);
            self.reminder_seen(id);
        }
        // Open, the island let go of the alerts waiting; closed, it had none left to show: those handed to it
        // are handed again.
        if self.island.state != State::Alert {
            self.reminders.posted.clear();
        }
        // Open, the page is there to see; the computer locked, or a full-screen app in front with Settings
        // keeping alerts off it, no one would see it.
        if self.island.state == State::Open || self.unseen() {
            return;
        }
        let due: Vec<(u64, String, i64)> = crate::reminders::due(&self.reminders.timed.value, now)
            .filter(|r| !self.reminders.posted.contains(&r.id))
            .map(|r| {
                (
                    r.id,
                    r.text.chars().take(crate::reminders::MAX_TEXT).collect(),
                    r.due_ms,
                )
            })
            .collect();
        for (id, text, at) in due {
            let target = self.reminders.later.value.get(&id).cloned();
            // Ticked off or deleted since: nothing to tell of.
            if let (Some((hub, task)), Some(_)) = (&target, self.planner_now())
                && self.reminded(hub, *task).is_none_or(|(_, done, _)| done)
            {
                self.reminders.seen(id);
                continue;
            }
            self.post(Alert {
                key: KEY,
                id: id.to_string(),
                lead: Lead::Icon("isle-bell"),
                // A bell ringing (alerts.js's `reminder`).
                motion: Some(crate::motion::IconMotion::Ring),
                title: text,
                // Its words are the point: two lines, as a meeting's title.
                title_lines: 2,
                subtitle: self.reminder_words(at, now, self.reminders.more.get(&id).copied()),
                tone: None,
                decision: self.reminder_buttons(target.as_ref()),
                action: target.map(opens),
                millis: REMINDER_MS,
                page: None,
                trail: super::osd::Trail::None,
                ..Default::default()
            });
            if self.reminder_on_show() == Some(id) {
                self.reminder_seen(id);
            } else {
                self.reminders.posted.push(id);
            }
        }
    }

    /// A shared task's reminder from the hub, shown as the island shows its own: a bell, the task's title.
    pub(super) fn first_device_tasks(&mut self) {
        if std::mem::take(&mut self.reminders.first_snapshot) {
            self.device_tasks(true);
        }
    }

    pub(super) fn device_tasks(&mut self, synced_only: bool) {
        if locked() {
            return;
        }
        let Some(board) = self.planner_now() else {
            return;
        };
        let due: Vec<_> = board
            .tasks
            .iter()
            .filter(|t| (!synced_only || !t.hub.is_empty()) && t.pc_reminder(&board.me.0))
            .map(|t| (t.title.clone(), t.hub.clone(), t.id))
            .collect();
        for (title, hub, id) in due {
            let key = if hub.is_empty() {
                format!("local-{id}")
            } else {
                hub.clone()
            };
            self.task_notice(&title, &key, Some((hub, id)));
        }
    }

    /// A task's reminder from the hub, due at `at`, or now; `more` others were missed. Told as a timed one is: it waits
    /// for someone to see it, also over a start.
    pub(super) fn task_reminder(
        &mut self,
        title: &str,
        task_id: &str,
        at: Option<i64>,
        more: Option<u64>,
    ) {
        let now = now_ms();
        let here = (self.planner_now()).is_some_and(|board| board.task_by_hub(task_id).is_some());
        let target = (task_id.to_owned(), 0);
        if here && self.ring(title, target.clone(), at.unwrap_or(now).min(now), more) {
            self.reminders_tick();
            return;
        }
        // Not among the tasks here (a space kept out of sight), or too many wait: told at once, and gone by itself.
        self.task_notice(title, task_id, (!task_id.is_empty()).then_some(target));
    }

    /// A task's reminder among the timed ones, due; whether there was room.
    fn ring(&mut self, title: &str, target: (String, u32), at: i64, more: Option<u64>) -> bool {
        let text: String = title
            .trim()
            .chars()
            .take(crate::reminders::MAX_TEXT)
            .collect();
        let Some(id) = self.reminders.timed.value.add(&text, at) else {
            return false;
        };
        let _ = self.reminders.timed.save();
        self.reminders.later.value.insert(id, target);
        let _ = self.reminders.later.save();
        self.reminders.more.extend(more.map(|more| (id, more)));
        true
    }

    /// The reminders of this computer's own tasks that came due, also while the app was off.
    fn local_alerts(&mut self, now: i64) {
        let Some(board) = self.planner_now() else {
            return;
        };
        let moments = board.local_moments(&super::tasks_hub::clock());
        let (rang, changed) = self.reminders.watch.value.look(moments, now);
        for (id, at) in &rang {
            let board = self.planner_mut();
            let Some(title) = board.task(*id).map(|task| task.title.clone()) else {
                continue;
            };
            board.local_rang(*id, &super::tasks_hub::clock(), now);
            self.ring(&title, (String::new(), *id), *at, None);
        }
        if changed {
            let _ = self.reminders.watch.save();
        }
        if !rang.is_empty() {
            self.tasks_tell();
            self.draw_tasks();
        }
    }

    /// This computer's own tasks may have changed: the next of them awaited.
    pub(super) fn local_awaited(&mut self) {
        let now = now_ms();
        self.local_alerts(now);
        self.reminders_wake(now);
    }

    /// What stands under a reminder: when it was, if it is late, and how many others were missed.
    fn reminder_words(&self, at: i64, now: i64, more: Option<u64>) -> String {
        let when = (now - at > LATE_MS)
            .then(|| super::tasks_hub::at_of(at))
            .flatten();
        let Some(when) = when else {
            return "Reminder".to_owned();
        };
        let twelve = super::twelve_hour(&self.settings);
        let when = crate::planner::at_words(
            when,
            super::tasks_hub::today(),
            super::tasks_window::lang(),
            twelve,
        );
        let mut words = format!("{} \u{b7} {when}", super::ru::tr("Reminder"));
        if let Some(more) = more {
            let more = super::ru::tr("more missed: {n}").replace("{n}", &more.to_string());
            words = format!("{words} \u{b7} {more}");
        }
        words
    }

    /// A task's reminder now, and those put off due at once, for a test.
    #[cfg(test)]
    pub(super) fn device_notice(&mut self, id: u32) {
        let title = self.planner_mut().task(id).unwrap().title.clone();
        self.task_notice(&title, &format!("local-{id}"), Some((String::new(), id)));
    }

    #[cfg(test)]
    pub(super) fn later_now(&mut self) {
        self.reminders_alerts(now_ms() + SNOOZE_MS);
    }

    /// The task a reminder is of: its id here, whether it is done, and whether it may be ticked.
    fn reminded(&self, hub: &str, id: u32) -> Option<(u32, bool, bool)> {
        let board = self.planner_now()?;
        let id = if hub.is_empty() {
            id
        } else {
            board.task_by_hub(hub)?
        };
        let task = board.task(id)?;
        Some((id, task.done, board.task_writable(id)))
    }

    /// What a task's reminder can be answered with; only what can really be done.
    fn reminder_buttons(&self, target: Option<&(String, u32)>) -> Option<Box<Decision>> {
        use super::pages::Action;
        let (hub, id) = target?.clone();
        let (word, open) = opens((hub.clone(), id));
        let mut buttons = vec![Button {
            primary: true,
            ..Button::new(word, open)
        }];
        if let Some((_, false, writable)) = self.reminded(&hub, id) {
            if writable {
                buttons.push(Button::new("Done", Action::TaskDone(hub.clone(), id, true)));
            }
            buttons.push(Button::new("In 10 minutes", Action::TaskLater(hub, id)));
        }
        Some(Box::new(Decision {
            buttons,
            ..Decision::default()
        }))
    }

    /// Done on a task's reminder, or its Undo: as its tick in the Tasks window.
    pub(super) fn reminder_done(&mut self, hub: &str, id: u32, done: bool) {
        let today = super::tasks_hub::today();
        let found = self.reminded(hub, id).filter(|(.., writable)| *writable);
        let task = found.and_then(|(id, ..)| {
            let task = self.planner_mut().task_mut(id)?;
            task.done = done;
            Some((task.title.clone(), task.next_due(today).is_some()))
        });
        if self.island.state == State::Alert {
            self.alert_done();
        }
        let Some((title, repeats)) = task else {
            return;
        };
        self.tasks_tell();
        self.draw_tasks();
        if !done {
            return;
        }
        // One that repeats is another by the time it could be taken back.
        let undo = super::pages::Action::TaskDone(hub.to_owned(), id, false);
        self.post(Alert {
            key: "task-done",
            id: format!("{hub}{id}"),
            lead: Lead::Icon("isle-check-symbolic"),
            title,
            subtitle: "Completed".to_owned(),
            action: (!repeats).then_some(("Undo", undo)),
            millis: 5000,
            ..Default::default()
        });
    }

    /// A task's reminder put off: told again in SNOOZE_MS, as a timed reminder is.
    pub(super) fn reminder_later(&mut self, hub: String, id: u32) {
        let title = self
            .reminded(&hub, id)
            .and_then(|(id, ..)| self.planner_now()?.task(id))
            .map(|task| {
                let title = task.title.trim().chars();
                title.take(crate::reminders::MAX_TEXT).collect::<String>()
            });
        // No longer there, or as many put off as there may be: the reminder stays to be answered otherwise.
        let Some(timer) = title.and_then(|title| self.remind(&title, SNOOZE_MS)) else {
            return;
        };
        self.reminders.later.value.insert(timer, (hub, id));
        let _ = self.reminders.later.save();
        if self.island.state == State::Alert {
            self.alert_done();
        }
    }

    fn task_notice(&mut self, title: &str, task_id: &str, target: Option<(String, u32)>) {
        let title: String = title
            .trim()
            .chars()
            .take(crate::reminders::MAX_TEXT)
            .collect();
        if title.is_empty() {
            return;
        }
        self.post(Alert {
            key: "task-reminder",
            id: task_id.to_owned(),
            lead: Lead::Icon("isle-bell"),
            motion: Some(crate::motion::IconMotion::Ring),
            title,
            title_lines: 2,
            subtitle: "Reminder".to_owned(),
            tone: None,
            decision: self.reminder_buttons(target.as_ref()),
            action: target.map(opens),
            millis: REMINDER_MS,
            page: None,
            trail: super::osd::Trail::None,
            ..Default::default()
        });
    }

    /// The words of an automation; a press opens the task they are about. The person asked for it, so it is not among
    /// the news of tasks that a setting turns off.
    pub(super) fn rule_said(&mut self, data: &serde_json::Value) {
        if self.quiet() {
            return;
        }
        if let Some(alert) = super::tasks_hub::rule_alert(data) {
            self.post(alert);
        }
    }

    /// The timed reminder whose alert is on show, if one is.
    fn reminder_on_show(&self) -> Option<u64> {
        (self.island.state == State::Alert)
            .then_some(self.island.alerts.shown.as_ref())
            .flatten()
            .filter(|alert| alert.key == KEY)
            .and_then(|alert| alert.id.parse().ok())
    }

    /// A timed reminder's alert came on screen: kept no longer, and GNOME's chime (`chimes`) plays.
    fn reminder_seen(&mut self, id: u64) {
        self.reminders.seen(id);
        self.chime();
    }

    /// Whether no one could see an alert now: the computer locked, or a full-screen app in front of the island
    /// with Settings keeping alerts off it.
    fn unseen(&self) -> bool {
        (self.island.hidden && !self.settings.alerts_over_fullscreen) || locked()
    }

    /// Its times: the clock timer for the lists' next moment (the next reminder due, the day's end), and while one
    /// due waits for the island, a look again in a moment.
    fn reminders_wake(&mut self, now: i64) {
        let timed = &self.reminders.timed.value;
        let next_day = next_day(self.reminders.today);
        let next = [
            crate::reminders::next_due(timed, now),
            self.reminders.watch.value.next(now),
        ];
        let next = next.into_iter().flatten().min();
        let at = next.map_or(next_day, |due| due.min(next_day));
        let waiting =
            !self.reminders.posted.is_empty() || crate::reminders::due(timed, now).next().is_some();
        let retry = waiting.then(|| {
            if self.unseen() {
                AWAY_RETRY_MS
            } else {
                RETRY_MS
            }
        });
        let nap = match &self.reminders.clock {
            Some(clock) => {
                clock.set(at);
                None
            }
            None => Some(match next {
                Some(_) => (at - now + 50).min(NAP_MS),
                None => (at - now).min(DAY_NAP_MS),
            }),
        };
        let wait = retry.into_iter().chain(nap).min();
        unsafe {
            match wait {
                Some(wait) => {
                    SetTimer(
                        Some(self.island.hwnd),
                        DUE_TIMER,
                        wait.clamp(10, i64::from(u32::MAX)) as u32,
                        None,
                    );
                }
                None => {
                    let _ = KillTimer(Some(self.island.hwnd), DUE_TIMER);
                }
            }
        }
    }
}

impl Service {
    /// The to-dos and the timed reminders, for the assistant to tell the AI of.
    pub(super) fn lists(&self) -> (&TodoList, &Reminders) {
        (&self.todo.value, &self.timed.value)
    }

    fn save_todo(&self) {
        self.unsaved.set(self.todo.save().is_err());
    }

    /// What the server had, written only after the list it speaks of: else, started again, this computer would take
    /// tasks missing from an old list for ones deleted here, and delete them for everyone.
    pub(super) fn save_shared(&self) {
        if self.unsaved.get() {
            self.save_todo();
        }
        if !self.unsaved.get() {
            let _ = self.shared.save();
        }
    }

    /// Another person signed in here: their own list (`reminders::turn_to`). Whether it is another one now; none if
    /// this one may not be told to the server.
    pub(super) fn turn_to(&mut self, person: &str) -> Option<bool> {
        crate::reminders::turn_to(&self.dir, &mut self.todo, &mut self.shared, person).ok()
    }

    /// Saved now (the shared ids just given).
    pub(super) fn save_todo_now(&self) {
        self.save_todo();
    }

    /// A timed reminder was on screen: kept no longer (isled's `Dismiss`).
    fn seen(&mut self, id: u64) {
        if self.timed.value.dismiss(id) {
            let _ = self.timed.save();
        }
        self.more.remove(&id);
        if self.later.value.remove(&id).is_some() {
            let _ = self.later.save();
        }
    }
}

/// A task's reminder's Open.
fn opens((hub, id): (String, u32)) -> (&'static str, super::pages::Action) {
    ("Open", super::pages::Action::DeviceTask(hub, id))
}

/// Whether no one is there: nothing touched for IDLE_MS, or the computer locked.
fn away() -> bool {
    let mut input = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    let idle = unsafe {
        GetLastInputInfo(&mut input).as_bool()
            && GetTickCount().wrapping_sub(input.dwTime) >= IDLE_MS
    };
    idle || locked()
}

/// Whether the computer is locked, as Windows' session says.
fn locked() -> bool {
    let mut buffer = PWSTR::null();
    let mut bytes = 0u32;
    unsafe {
        if WTSQuerySessionInformationW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buffer,
            &mut bytes,
        )
        .is_err()
            || buffer.is_null()
        {
            return false;
        }
        let info = buffer.0 as *const WTSINFOEXW;
        let locked = bytes as usize >= size_of::<WTSINFOEXW>()
            && (*info).Level == 1
            && (*info).Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_LOCK as i32;
        WTSFreeMemory(buffer.0.cast());
        locked
    }
}

/// The first millisecond of the day `at` (epoch ms) falls on, by Windows' time zone and its summer time rules (as
/// isled's `start_of_today`); the day in UTC should Windows not say.
pub(super) fn start_of_day(at: i64) -> i64 {
    let fallback = at - at.rem_euclid(86_400_000);
    let ticks = (at.max(0) as u64) * 10_000 + EPOCH_TICKS;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut utc, mut local, mut back) = (
        SYSTEMTIME::default(),
        SYSTEMTIME::default(),
        SYSTEMTIME::default(),
    );
    let mut midnight = FILETIME::default();
    unsafe {
        if FileTimeToSystemTime(&file, &mut utc).is_err()
            || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err()
        {
            return fallback;
        }
        local.wHour = 0;
        local.wMinute = 0;
        local.wSecond = 0;
        local.wMilliseconds = 0;
        if TzSpecificLocalTimeToSystemTime(None, &local, &mut back).is_err()
            || SystemTimeToFileTime(&back, &mut midnight).is_err()
        {
            return fallback;
        }
    }
    let ticks = (u64::from(midnight.dwHighDateTime) << 32) | u64::from(midnight.dwLowDateTime);
    (ticks.saturating_sub(EPOCH_TICKS) / 10_000) as i64
}

/// The day after the one starting at `today`: a day is 23 to 25 hours long, so 25 hours on is always in it.
fn next_day(today: i64) -> i64 {
    start_of_day(today + 25 * 3_600_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reminder_put_off_knows_its_task_after_a_start() {
        let dir = std::env::temp_dir().join(format!("ondaero-later-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut service = Service::start(HWND::default(), &dir);
        let mut put_off = |text: &str, hub: &str| {
            let id = service.timed.value.add(text, now_ms() + SNOOZE_MS).unwrap();
            service.later.value.insert(id, (hub.to_owned(), 7));
            id
        };
        let (hubs, own) = (put_off("Банк", "t1"), put_off("Дом", ""));
        service.timed.save().unwrap();
        service.later.save().unwrap();
        drop(service);

        let mut service = Service::start(HWND::default(), &dir);
        assert_eq!(service.later.value.get(&hubs), Some(&("t1".to_owned(), 7)));
        assert!(!service.later.value.contains_key(&own));
        service.seen(hubs);
        drop(service);
        let service = Service::start(HWND::default(), &dir);
        assert!(service.later.value.is_empty());
        assert_eq!(service.timed.value.items().len(), 1);
        drop(service);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
