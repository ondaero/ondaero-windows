// SPDX-License-Identifier: GPL-3.0-or-later

//! The Tasks window's "Give to Claude Code or Codex": the row on a task, the dialog that shows all the agent will be
//! told before anything starts, and what it said at its end, put on the task when the person presses for it.

use std::cell::Cell;
use std::path::PathBuf;

use super::{Dialog, Edit, Errors, Hit, Over, Painter, RADIUS, Side, TasksWindow, pick_folder, tr};
use crate::agents::{Agent, agent_icon};
use crate::handoff::{self, Run, Stands};
use crate::planner;
use crate::win::handoff as runs;

/// Its last words on the task's panel, in characters; the comment has them all.
const SHOWN: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Press {
    /// The dialog opened: given for the first time, or again.
    Give,
    Folder,
    /// Its words, as a comment.
    Write,
    GoOn,
}

#[derive(Default)]
pub(super) struct State {
    folder: Option<PathBuf>,
    pub scroll: f64,
    pub limit: Cell<f64>,
}

const COLUMN_DOING: [&str; 4] = ["in progress", "doing", "в работе", "в процессе"];
const COLUMN_REVIEW: [&str; 5] = ["review", "in review", "ревью", "на проверке", "проверка"];

/// The one to start with: first the one that can start now.
fn first() -> usize {
    let ready = Agent::ALL.map(runs::ready);
    ready
        .iter()
        .position(|r| r.installed && r.signed_in)
        .or_else(|| ready.iter().position(|r| r.installed))
        .unwrap_or(0)
}

impl TasksWindow {
    fn run_of(&self, id: u32) -> Option<Run> {
        let hub = &self.board.task(id)?.hub;
        runs::with(|store| store.of(hub).cloned())
    }

    /// The hooks left something, or an agent's window closed.
    pub fn runs_heard(&self) -> bool {
        matches!(self.side, Side::Task(id) if self.run_of(id).is_some())
    }

    /// The panel's part, from `y`; where it ends. Nothing where no agent is installed and none was given the task.
    pub(super) fn draw_given(&self, p: &Painter, id: u32, x: f64, mut y: f64, inner: f64) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let Some(task) = self.board.task(id) else {
            return y;
        };
        let Some(run) = self.run_of(id) else {
            let any = Agent::ALL.iter().any(|a| runs::ready(*a).installed);
            if !any || task.hub.is_empty() || task.done || !self.board.task_writable(id) {
                return y;
            }
            let hit = Hit::Given(Press::Give);
            let r = [x - 6.0 * s, y, inner + 12.0 * s, 30.0 * s];
            if p.lit(hit) {
                p.fill(r, 4.0 * s, ui.nav_hover);
            }
            p.icon("isle-play-symbolic", x, y + 7.0 * s, 16.0 * s, ui.accent);
            p.text_mid(
                "Give to Claude Code or Codex",
                &p.f.body,
                x + 26.0 * s,
                r,
                ui.accent,
                inner - 26.0 * s,
            );
            p.hit(r, hit);
            p.ring_if(hit, r, 4.0 * s);
            return y + 40.0 * s;
        };
        let open = runs::open(&run);
        let stands = run.stands(open);
        let agent = run.agent();
        p.icon(agent_icon(agent.id()), x, y + 3.0 * s, 16.0 * s, ui.accent);
        // The agents' marks are drawn wider than the size asked for.
        let text = 34.0 * s;
        let (line, about) = match stands {
            Stands::Working => (
                "{who} is working on it",
                "It asks in its window when it needs you",
            ),
            Stands::Finished => ("{who} finished", ""),
            Stands::Closed => (
                "{who} was closed before it finished",
                "What it changed in the folder is still there",
            ),
        };
        let line = format!(
            "{} \u{b7} {}",
            tr(line).replace("{who}", agent.name()),
            run.project()
        );
        y += p.wrapped(&line, &p.f.body, x + text, y, inner - text, ui.text) + 2.0 * s;
        if !about.is_empty() {
            y += p.wrapped(
                &tr(about),
                &p.f.small,
                x + text,
                y,
                inner - text,
                ui.secondary,
            );
        }
        y += 6.0 * s;
        if stands == Stands::Working {
            return y + 8.0 * s;
        }
        if stands == Stands::Finished {
            let mut said: String = run.said.chars().take(SHOWN).collect();
            if said.len() < run.said.len() {
                said.push('\u{2026}');
            }
            y += p.wrapped(&said, &p.f.small, x + text, y, inner - text, ui.secondary) + 8.0 * s;
            if open {
                let words = tr("To add something, write to it in its window, which is still open");
                y += p.wrapped(&words, &p.f.small, x + text, y, inner - text, ui.text) + 8.0 * s;
            }
        }
        if !self.board.task_writable(id) {
            return y;
        }
        let mut buttons: Vec<(&'static str, &str, Press, bool)> = Vec::new();
        if stands == Stands::Finished && !run.written {
            buttons.push(("isle-chat", "Add to comments", Press::Write, true));
        }
        if stands == Stands::Finished && !open {
            // Written on the task or not, the conversation goes on where it was.
            buttons.push(("isle-play-symbolic", "Continue", Press::GoOn, false));
        }
        if !open && (stands == Stands::Closed || run.written) {
            buttons.push(("isle-reset", "Give again", Press::Give, false));
        }
        if run.written {
            y += p.wrapped(
                &tr("Its words are in the comments. Check the work before you mark it done"),
                &p.f.small,
                x + text,
                y,
                inner - text,
                ui.text,
            ) + 8.0 * s;
        }
        let across = if inner >= 300.0 * s { 2.0 } else { 1.0 };
        let width = (inner - (across - 1.0) * 8.0 * s) / across;
        for (i, (icon, label, press, on)) in buttons.iter().enumerate() {
            let column = i as f64 % across;
            let r = [x + column * (width + 8.0 * s), y, width, 34.0 * s];
            p.pill_button(r, icon, label, Hit::Given(*press), *on);
            if column + 1.0 == across || i + 1 == buttons.len() {
                y += 42.0 * s;
            }
        }
        y + 6.0 * s
    }

    /// The dialog for a task; the assistant opens it too, with the agent the person named.
    pub fn open_give(&mut self, id: u32, agent: Option<Agent>) {
        let Some(task) = self.board.task(id) else {
            return;
        };
        if self
            .run_of(id)
            .is_some_and(|run| run.stands(runs::open(&run)) == Stands::Working)
        {
            self.toast = Some(tr("It is being worked on already"));
            return;
        }
        let list = self
            .board
            .list(task.list)
            .map(|l| l.hub.clone())
            .unwrap_or_default();
        let folder = self
            .run_of(id)
            .map(|run| run.folder)
            .or_else(|| runs::with(|store| store.folder_of(&list).cloned()));
        self.give = State {
            folder,
            ..State::default()
        };
        self.dialog_pick = agent.map_or_else(first, |agent| agent as usize);
        self.error = None;
        self.dialog = Some(Dialog::Give(id));
        self.over = Some(Over::Dialog);
        self.focus = Some(if self.give.folder.is_some() {
            Hit::DialogYes
        } else {
            Hit::Given(Press::Folder)
        });
    }

    pub(super) fn draw_give(
        &self,
        p: &Painter,
        id: u32,
        x: f64,
        mut y: f64,
        inner: f64,
        foot: f64,
    ) {
        let (s, ui) = (p.s, p.ui);
        let half = (inner - 8.0 * s) / 2.0;
        for (i, agent) in Agent::ALL.into_iter().enumerate() {
            let c = [x + i as f64 * (half + 8.0 * s), y, half, 48.0 * s];
            let on = self.dialog_pick == i;
            p.fill(c, RADIUS * s, if on { ui.nav_on } else { ui.control });
            if on {
                p.stroke(c, RADIUS * s, ui.accent);
            }
            let ready = runs::ready(agent);
            let about = if !ready.installed {
                "Not on this computer"
            } else if !ready.signed_in {
                "Will ask you to sign in"
            } else {
                "On this computer"
            };
            p.icon(
                agent_icon(agent.id()),
                c[0] + 12.0 * s,
                y + 10.0 * s,
                18.0 * s,
                ui.accent,
            );
            p.text(
                agent.name(),
                &p.f.body,
                c[0] + 50.0 * s,
                y + 6.0 * s,
                ui.text,
                half - 60.0 * s,
            );
            p.text(
                about,
                &p.f.small,
                c[0] + 50.0 * s,
                y + 26.0 * s,
                ui.secondary,
                half - 60.0 * s,
            );
            p.hit(c, Hit::DialogPick(i));
            p.ring_if(Hit::DialogPick(i), c, RADIUS * s);
        }
        y += 58.0 * s;
        let hit = Hit::Given(Press::Folder);
        let r = [x, y, inner, 36.0 * s];
        p.fill(
            r,
            RADIUS * s,
            if p.lit(hit) {
                ui.card_hover
            } else {
                ui.control
            },
        );
        p.icon("isle-file", x + 10.0 * s, y + 10.0 * s, 16.0 * s, ui.accent);
        let folder = match &self.give.folder {
            // The name first: a long path is cut at its end.
            Some(folder) => format!(
                "{} {} \u{b7} {}",
                tr("Folder:"),
                folder.file_name().unwrap_or_default().to_string_lossy(),
                folder.display()
            ),
            None => tr("Choose the project's folder"),
        };
        p.text_mid(
            &folder,
            &p.f.body,
            x + 36.0 * s,
            r,
            ui.text,
            inner - 46.0 * s,
        );
        p.hit(r, hit);
        p.ring_if(hit, r, RADIUS * s);
        y += 42.0 * s;
        let agent = Agent::ALL[self.dialog_pick.min(1)];
        if let Some((Edit::Dialog, words)) = self.error {
            y += p.wrapped(&tr(words), &p.f.small, x, y, inner, ui.accent_error());
        } else {
            let hint = if runs::hooked(agent) {
                "It may change files in this folder. Its window opens, and it asks you there and on the island"
            } else {
                "It may change files in this folder. Turn on its alerts in Settings, or Ondaero will not hear when it is done"
            };
            y += p.wrapped(&tr(hint), &p.f.small, x, y, inner, ui.secondary);
        }
        y += 10.0 * s;
        p.text("It will be told:", &p.f.small, x, y, ui.text, inner);
        y += 20.0 * s;
        let r = [x, y, inner, foot - 12.0 * s - y];
        if r[3] < 20.0 * s {
            return;
        }
        p.fill(r, RADIUS * s, ui.control);
        p.clip([r[0], r[1] + 4.0 * s, r[2], r[3] - 8.0 * s]);
        let told = self
            .board
            .task(id)
            .map(|t| handoff::told(t, tr))
            .unwrap_or_default();
        let height = p.wrapped(
            told.trim_end(),
            &p.f.small,
            x + 12.0 * s,
            y + 8.0 * s - self.give.scroll,
            inner - 28.0 * s,
            ui.text,
        );
        p.unclip();
        let over = (height + 16.0 * s - r[3]).max(0.0);
        self.give.limit.set(over);
        if over > 0.0 {
            let track = r[3] - 12.0 * s;
            let thumb = (track * r[3] / (r[3] + over)).max(16.0 * s);
            let at = (track - thumb) * (self.give.scroll / over).min(1.0);
            p.fill(
                [r[0] + r[2] - 7.0 * s, r[1] + 6.0 * s + at, 3.0 * s, thumb],
                1.5 * s,
                ui.secondary,
            );
        }
    }

    /// Start pressed.
    pub(super) fn give_yes(&mut self, id: u32) {
        let agent = Agent::ALL[self.dialog_pick.min(1)];
        let mut trouble = |words: &'static str| self.error = Some((Edit::Dialog, words));
        if !runs::ready(agent).installed {
            return trouble("It is not on this computer. Install it or choose the other one");
        }
        let Some(folder) = self.give.folder.clone() else {
            return trouble("Choose the project's folder first");
        };
        if let Some(why) = runs::refused(&folder) {
            return trouble(why);
        }
        let Some(task) = self.board.task(id).filter(|t| !t.hub.is_empty()) else {
            return trouble("Connect to your hub first");
        };
        let list = self
            .board
            .list(task.list)
            .map(|l| l.hub.clone())
            .unwrap_or_default();
        let told = handoff::told(task, tr);
        if let Err(why) = runs::give(&task.hub.clone(), &list, agent, &folder, &told) {
            self.error = Some((Edit::Dialog, why));
            return;
        }
        self.board.move_to_stage(id, &COLUMN_DOING);
        self.close_over(false);
    }

    pub(super) fn given(&mut self, press: Press) {
        if press == Press::Folder {
            if let Some(folder) = pick_folder(self.hwnd) {
                self.error = runs::refused(&folder).map(|why| (Edit::Dialog, why));
                self.give.folder = Some(folder);
            }
            return;
        }
        let Side::Task(id) = self.side else {
            return;
        };
        match press {
            Press::Give => self.open_give(id, None),
            Press::Write => self.write_given(id),
            Press::GoOn => {
                if let Some(task) = self.board.task(id).map(|t| t.hub.clone())
                    && let Err(why) = runs::go_on(&task)
                {
                    self.toast = Some(tr(why));
                }
            }
            Press::Folder => {}
        }
    }

    /// Its last words as this person's comment, once; the card goes to its board's review, not to done.
    fn write_given(&mut self, id: u32) {
        let Some(run) = self
            .run_of(id)
            .filter(|run| !run.said.is_empty() && !run.written)
        else {
            return;
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64);
        let words = handoff::comment(&run, tr);
        match self.board.comment(
            id,
            &words,
            now_ms,
            format!("c{now_ms:x}{}", &run.id[run.id.len() - 6..]),
        ) {
            Some(message) => {
                self.board.outbox.push(message);
                runs::with(|store| store.change(&run.task, |run| run.written = true));
                self.board.move_to_stage(id, &COLUMN_REVIEW);
            }
            None => self.toast = Some(tr("Connect to your hub first")),
        }
    }

    pub(super) fn give_wheel(&mut self, step: f64) -> bool {
        let before = self.give.scroll;
        self.give.scroll = (before - step).clamp(0.0, self.give.limit.get());
        before != self.give.scroll
    }
}

/// The task's title for an alert, its first line.
pub fn title_of(board: &planner::Board, hub: &str) -> Option<(u32, String)> {
    let task = board
        .tasks
        .iter()
        .find(|t| !hub.is_empty() && t.hub == hub)?;
    Some((
        task.id,
        task.title
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::super::super::shelf::tests::{picture, run_for};
    use super::super::super::{App, with_app};
    use super::*;
    use serde_json::json;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP};

    /// A task given to an agent in the whole app, its data in `ONDAERO_TEST_HOME` and a stand-in for Codex first on the
    /// PATH: it writes what it was told into its folder and stays until a file `leave` is there. The way to it by mouse,
    /// a double press, its last words, the comment, going on with it. With `ONDAERO_TEST_SHOTS`, pictures are asked for.
    #[test]
    #[ignore = "needs a desktop: ONDAERO_TEST_HOME"]
    fn a_task_is_given_and_its_result_comes_back() {
        let home = PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap());
        let dir = crate::win::paths::roaming();
        assert!(dir.starts_with(&home) && runs::folder().starts_with(&home));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            r#"{"language": "russian", "check_updates": false, "voice_assistant": false, "clipboard_history": false}"#,
        )
        .unwrap();
        let project = home.join("bakery");
        std::fs::create_dir_all(&project).unwrap();
        unsafe {
            crate::win::RoInitialize(crate::win::RO_INIT_SINGLETHREADED).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let app = crate::win::start().unwrap();
            crate::win::APP.with(|slot| *slot.borrow_mut() = Some(app));
        }
        crate::ai::lookup::found_now();
        assert!(runs::ready(Agent::Codex).installed);
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
        };
        let mut id = 0;
        with_app(App::open_tasks);
        window(&mut |w| {
            let b = w.board_mut();
            b.online = true;
            b.me = ("anna".into(), "Анна".into());
            b.hub_space(&json!({"id": "s", "name": "Пекарня", "role": "owner"}));
            b.hub_list(&json!({"id": "b", "name": "Сайт", "space_id": "s"}));
            let list = b.lists.iter().find(|l| l.hub == "b").unwrap().id;
            for name in ["К выполнению", "В работе", "На проверке", "Готово"]
            {
                assert!(b.add_column(list, name));
            }
            id = b
                .add("Исправить кнопку заказа на телефоне", list, 0, None, false)
                .unwrap();
            let task = b.task_mut(id).unwrap();
            task.hub = "t1".into();
            task.note = "На узком экране кнопка «Заказать» уезжает под фото.\nНужно, чтобы её было видно сразу.".into();
            w.show_task_id(id);
        });
        with_app(App::draw_tasks);
        let hwnd = with_app(|app| app.tasks_window.as_ref().unwrap().hwnd).unwrap();
        let island = with_app(|app| app.island.hwnd).unwrap();
        let shot = |name: &str| {
            run_for(600);
            picture(name, hwnd);
        };
        let press = |hit: Hit| {
            let r = with_app(|app| app.tasks_window.as_ref().unwrap().rect_of(hit)).unwrap();
            assert!(r[2] > 1.0, "{hit:?} is not on show");
            let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
            let at = LPARAM((x as isize & 0xffff) | ((y as isize & 0xffff) << 16));
            unsafe {
                SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(at));
                SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(at));
            }
            run_for(200);
        };
        let run = || runs::with(|store| store.of("t1").cloned());
        let column =
            || with_app(|app| app.planner_now().unwrap().task(id).unwrap().column).unwrap();
        shot("g1-task");
        press(Hit::Given(Press::Give));
        shot("g2-dialog");
        // No folder yet: nothing starts, and it says why. Nor does anything after Cancel.
        press(Hit::DialogYes);
        shot("g3-no-folder");
        assert!(run().is_none());
        press(Hit::DialogNo);
        assert!(run().is_none() && column() == 0);
        press(Hit::Given(Press::Give));
        window(&mut |w| w.give.folder = Some(project.clone()));
        with_app(App::draw_tasks);
        shot("g4-ready");
        press(Hit::DialogYes);
        let first = run().unwrap();
        assert!(runs::open(&first) && column() == 1);
        // Pressed again, by any way: still one.
        window(&mut |w| w.give_yes(id));
        window(&mut |w| w.open_give(id, None));
        assert_eq!(run().unwrap(), first);
        shot("g5-working");
        let told = std::fs::read_to_string(project.join("told.txt")).unwrap();
        assert!(told.starts_with(&format!("{}\n", first.id)), "{told}");
        assert!(told.contains("Исправить кнопку заказа на телефоне\n\nНа узком экране"));
        // Its hook at the end of its turn.
        let stop = json!({"hook_event_name": "Stop", "session_id": "0199f0aa-1111-7222-8333-444455556666",
            "last_assistant_message": "Кнопка теперь видна сразу: поправил отступы в order.css.\n\nПроверил на ширине 375 и 1366. Осталось посмотреть на настоящем телефоне."});
        handoff::leave(&runs::folder(), &first.id, &stop);
        with_app(|app| {
            app.agents_message();
            app.show_agent_event(&ondaero_core::agents::Event {
                provider: "codex".into(),
                kind: "done".into(),
                project: "bakery".into(),
                message: "Кнопка теперь видна сразу: поправил отступы в order.css.".into(),
                session: "0199f0aa-1111-7222-8333-444455556666".into(),
                ..Default::default()
            });
        });
        run_for(900);
        picture("g6-island", island);
        shot("g7-finished");
        press(Hit::Given(Press::Write));
        assert!(run().unwrap().written && column() == 2);
        window(&mut |w| w.write_given(id));
        let comments = with_app(|app| app.planner_now().unwrap().comments[&id].clone()).unwrap();
        assert_eq!(comments.len(), 1);
        std::fs::write(project.join("leave"), "").unwrap();
        run_for(1500);
        assert!(!runs::open(&run().unwrap()));
        shot("g8-written");
        // Gone on with: the same conversation, the same run.
        std::fs::remove_file(project.join("leave")).unwrap();
        press(Hit::Given(Press::GoOn));
        run_for(700);
        assert!(runs::open(&run().unwrap()) && run().unwrap().id == first.id);
        let told = std::fs::read_to_string(project.join("told.txt")).unwrap();
        assert!(
            told.ends_with("resume\n0199f0aa-1111-7222-8333-444455556666"),
            "{told}"
        );
        std::fs::write(project.join("leave"), "").unwrap();
        run_for(1000);
        with_app(App::finish);
        crate::win::APP.with(|slot| slot.borrow_mut().take());
    }
}
