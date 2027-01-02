// SPDX-License-Identifier: GPL-3.0-or-later

//! Several tasks changed at once, as on the web: "Select several" in a task's menu, or Ctrl and a click (Ctrl and
//! Space), then the bar under the tasks. Undo takes the whole change back.

use super::*;

/// What the bar does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Act {
    All,
    Stop,
    Done,
    MyDay,
    Due,
    Priority,
    Hot,
    Move,
    Delete,
}

/// Where the picked ones may go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum To {
    /// Another column of the one list they are all in.
    Column(usize),
    List(u32),
}

/// The bar's place for its words and buttons, one after another, over as many lines as they need.
struct Bar {
    rect: [f64; 4],
    words: String,
    line: [f64; 4],
    /// Why some buttons are not there.
    why: Option<[f64; 4]>,
    buttons: Vec<([f64; 4], &'static str, &'static str, Act)>,
}

const TALL: f64 = 36.0;
const ROUND: f64 = 12.0;

impl TasksWindow {
    /// Whether the page in sight is one tasks are picked on: in a calendar they stand by hours.
    pub(super) fn pickable(&self) -> bool {
        match self.view {
            View::Calendar => false,
            View::List(id) => self.look(id) != BoardLook::Calendar,
            _ => true,
        }
    }

    pub(super) fn picking(&self) -> bool {
        self.picked.is_some() && self.pickable()
    }

    /// The tasks of the page in sight, its filter on.
    fn on_page(&self) -> Vec<u32> {
        let today = now().day;
        if self.view == View::Next7 {
            let days = (0..7).flat_map(|n| self.board.due_on(today.add(n), today));
            let days = days.filter(|t| self.visible_task(t, today));
            return days.map(|t| t.id).collect();
        }
        let tasks = self.board.tasks_for_filter(self.view, today, &self.filter);
        let tasks = tasks.into_iter().filter(|t| self.matches_scope(t));
        tasks.map(|t| t.id).collect()
    }

    /// The picked ones still in sight: what a filter hides, or is gone, is not changed unseen.
    pub(super) fn picks(&self) -> Vec<u32> {
        let Some(picked) = self.picked.as_ref().filter(|_| self.pickable()) else {
            return Vec::new();
        };
        let mut ids = self.on_page();
        ids.retain(|id| picked.contains(id));
        ids
    }

    pub(super) fn is_picked(&self, id: u32) -> bool {
        self.picking() && self.picked.as_ref().is_some_and(|p| p.contains(&id))
    }

    /// A task picked, or no longer; whether it can be here.
    pub(super) fn toggle_pick(&mut self, id: u32) -> bool {
        if !self.pickable() {
            return false;
        }
        self.finish_edit(true);
        if self.side_open() {
            self.close_side(false);
        }
        let picked = self.picked.get_or_insert_default();
        if !picked.remove(&id) {
            picked.insert(id);
        }
        self.focus = Some(Hit::Row(id));
        true
    }

    /// Picked by its menu: one that is picked already stays so.
    pub(super) fn start_picking(&mut self, id: u32) {
        if !self.is_picked(id) {
            self.toggle_pick(id);
        }
    }

    pub(super) fn may_pick(&self) -> bool {
        self.pickable() && !self.picking()
    }

    pub(super) fn pick_act(&mut self, act: Act) {
        let hit = Hit::Pick(act);
        let under = self.rect_of(hit);
        match act {
            Act::All => self.picked = Some(self.on_page().into_iter().collect()),
            Act::Stop => self.stop_picking(),
            Act::Done => {
                let done = !self.all_picks(|t| t.done);
                self.change_picks(|w, id| {
                    if let Some(task) = w.board.task_mut(id) {
                        task.done = done;
                    }
                });
            }
            Act::MyDay => {
                // A pinned task is in My day every day.
                let on = !self.all_picks(|t| t.my_day || t.pinned);
                self.change_picks(|w, id| {
                    if w.board.task(id).is_some_and(|t| !t.pinned) {
                        w.change_my_day(id, Some(on));
                    }
                });
            }
            Act::Due => self.open_pop(PopKind::PickDue, under, Some(hit)),
            Act::Priority => self.open_pop(PopKind::PickPriority, under, Some(hit)),
            Act::Hot => {
                let on = !self.all_picks(|t| self.board.is_hot(t));
                self.change_picks(|w, id| w.board.heat(id, on));
            }
            Act::Move => self.open_pop(PopKind::PickMove, under, Some(hit)),
            Act::Delete => {
                let ids = self.picks();
                self.stop_picking();
                self.delete_tasks(&ids, "Task deleted");
            }
        }
    }

    pub(super) fn stop_picking(&mut self) {
        let first = self.picks().first().map(|id| Hit::Row(*id));
        self.picked = None;
        self.focus = first.or(Some(Hit::Quick));
    }

    fn all_picks(&self, says: impl Fn(&planner::Task) -> bool) -> bool {
        let picks = self.picks();
        let mut tasks = picks.iter().filter_map(|id| self.board.task(*id));
        !picks.is_empty() && tasks.all(says)
    }

    /// The same done to each picked task, said once with an Undo for them all; then none is picked.
    fn change_picks(&mut self, change: impl Fn(&mut Self, u32)) {
        let mut moved = Vec::new();
        for id in self.picks() {
            let was = self.board.placed(id);
            change(self, id);
            if let (Some(was), Some(is)) = (was, self.board.placed(id))
                && was != is
            {
                moved.push((was, is));
            }
        }
        self.stop_picking();
        if moved.is_empty() {
            // Why not may be said already.
            let same = || tr("These tasks are like that already");
            self.toast = Some(self.toast.take().unwrap_or_else(same));
            return;
        }
        self.toast = None;
        let words = format!("{} {}", tr("Tasks changed:"), moved.len());
        self.undos.push_move(words, moved, Instant::now());
        self.arm_undo_timer();
    }

    pub(super) fn pick_due(&mut self, index: usize) {
        let today = now().day;
        let day = match index {
            0 => Some(today),
            1 => Some(today.add(1)),
            2 => Some(planner::next_weekday(today, 1)),
            _ => None,
        };
        self.change_picks(|w, id| {
            if let Some(task) = w.board.task_mut(id) {
                // Each keeps its hour.
                let minute = task.due.and_then(|due| due.minute);
                task.set_due(day.map(|day| Due { day, minute }));
            }
        });
    }

    pub(super) fn pick_priority(&mut self, index: usize) {
        if let Some((priority, _)) = PRIORITIES.get(index) {
            self.change_picks(|w, id| w.board.prioritize(id, *priority));
        }
    }

    /// The places all the picked ones may go to: their list's columns, then the other lists.
    pub(super) fn pick_places(&self) -> Vec<To> {
        let picks = self.picks();
        let tasks = picks.iter().filter_map(|id| self.board.task(*id));
        let from: std::collections::BTreeSet<u32> = tasks.map(|t| t.list).collect();
        let only = (from.len() == 1).then(|| from.first().copied()).flatten();
        let columns = only
            .and_then(|id| self.board.list(id))
            .map_or(0, |l| l.columns.len());
        // Never between this computer's own lists and a hub's (`Board::move_to`).
        let local = self.board.local_lists();
        let mut kinds = from.iter().map(|id| local.contains(id));
        let here = kinds.next().unwrap_or_default();
        let lists = if kinds.all(|kind| kind == here) {
            self.lists_to(here)
        } else {
            Vec::new()
        };
        let lists = lists.into_iter().filter(|l| Some(l.id) != only);
        (0..columns)
            .map(To::Column)
            .chain(lists.map(|l| To::List(l.id)))
            .collect()
    }

    /// Their names, and which space a list is in.
    pub(super) fn pick_place_words(&self) -> Vec<(String, String, bool)> {
        let first = self.picks().first().copied();
        let list = first.and_then(|id| self.board.list(self.board.task(id)?.list));
        let words = |to: &To| match to {
            To::Column(i) => {
                let name = list.and_then(|l| l.columns.get(*i)).map(|c| c.name.clone());
                (name.unwrap_or_default(), tr("Column"), false)
            }
            To::List(id) => {
                let list = self.board.list(*id);
                let of = list.filter(|l| l.kind == Kind::Board);
                let of = of.map(|l| self.board.space_name(&l.space));
                let name = list.map(|l| super::super::ru::list_name(&l.name));
                (name.unwrap_or_default(), of.unwrap_or_default(), false)
            }
        };
        self.pick_places().iter().map(words).collect()
    }

    pub(super) fn pick_move(&mut self, index: usize) {
        match self.pick_places().get(index).copied() {
            Some(To::Column(column)) => self.change_picks(|w, id| {
                w.board.put_in_column(id, column);
            }),
            Some(To::List(list)) => self.change_picks(|w, id| {
                if w.board.task(id).is_some_and(|t| t.list != list) {
                    w.board.move_to(id, list);
                }
            }),
            None => {}
        }
    }

    fn pick_bar(&self, p: &Painter, x: f64, width: f64) -> Bar {
        let s = p.s;
        let picks = self.picks();
        let words = if picks.is_empty() {
            tr("Tick the tasks")
        } else {
            format!("{} {}", tr("Selected:"), picks.len())
        };
        let mut acts = vec![("isle-check-symbolic", "Select all", Act::All)];
        let writable = picks.iter().all(|id| self.board.task_writable(*id));
        if !picks.is_empty() {
            let done = self.all_picks(|t| t.done);
            if writable {
                let words = if done {
                    "Mark as not done"
                } else {
                    "Mark as done"
                };
                acts.push(("isle-check-symbolic", words, Act::Done));
            }
            if !self.all_picks(|t| t.pinned) {
                let on = self.all_picks(|t| t.my_day || t.pinned);
                let words = if on { "Remove from My day" } else { "My day" };
                acts.push(("isle-sun-symbolic", words, Act::MyDay));
            }
            if writable {
                acts.push(("isle-calendar", "Due", Act::Due));
                let may = |may: fn(&planner::Board, &planner::Task) -> bool| {
                    let mut tasks = picks.iter().filter_map(|id| self.board.task(*id));
                    tasks.all(|t| may(&self.board, t))
                };
                if may(planner::Board::may_prioritize) {
                    acts.push(("isle-flag", "Task priority", Act::Priority));
                }
                if may(planner::Board::may_heat) {
                    let hot = self.all_picks(|t| self.board.is_hot(t));
                    let words = if hot { "Not hot any more" } else { "Hot task" };
                    acts.push(("isle-flame", words, Act::Hot));
                }
                if !self.pick_places().is_empty() {
                    acts.push(("isle-board", "Move", Act::Move));
                }
                acts.push(("isle-trash", "Delete", Act::Delete));
            }
        }
        acts.push(("", "Cancel", Act::Stop));
        let (gap, side) = (5.0 * s, 12.0 * s);
        let (from, to) = (x + side, x + width - side);
        let mut at = [from + 6.0 * s, 10.0 * s];
        // As wide for any number, so that the buttons stay under the pointer.
        let wide = p
            .measure(&format!("{} 00", tr("Selected:")), &p.f.head)
            .max(p.measure(&words, &p.f.head));
        let line = [at[0], at[1], wide, TALL * s];
        at[0] += wide + gap;
        let mut buttons = Vec::new();
        for (icon, words, act) in acts {
            // The first two have no picture: they are about the picking itself.
            let icon = if act == Act::All { "" } else { icon };
            let wide = p.ink().capsule_width(!icon.is_empty(), &tr(words));
            if at[0] + wide > to && at[0] > from {
                at = [from, at[1] + TALL * s + gap];
            }
            buttons.push((
                [at[0], at[1], wide.min(to - from), TALL * s],
                icon,
                words,
                act,
            ));
            at[0] += wide + gap;
        }
        let mut why = None;
        if !writable {
            at[1] += TALL * s + 2.0 * s;
            why = Some([line[0], at[1], to - line[0], 24.0 * s]);
            at[1] += (24.0 - TALL) * s;
        }
        let height = at[1] + TALL * s + 10.0 * s;
        let bottom = f64::from(self.size.1) - ROUND * s;
        let rect = [x, bottom - height, width, height];
        let down = |r: [f64; 4]| [r[0], r[1] + rect[1], r[2], r[3]];
        for (r, ..) in &mut buttons {
            *r = down(*r);
        }
        Bar {
            rect,
            words,
            line: down(line),
            why: why.map(down),
            buttons,
        }
    }

    /// How much of the page's foot the bar takes.
    pub(super) fn pick_room(&self, p: &Painter, x: f64, width: f64) -> f64 {
        if !self.picking() || self.waiting() {
            return 0.0;
        }
        self.pick_bar(p, x, width).rect[3] + 2.0 * ROUND * p.s
    }

    pub(super) fn draw_picks(&self, page: &Painter, x: f64, width: f64) {
        let s = page.s;
        let room = self.pick_room(page, x, width);
        if room == 0.0 {
            return;
        }
        let bar = self.pick_bar(page, x, width);
        let h = f64::from(self.size.1);
        let foot = [x, h - room, width, room];
        page.fill(foot, 0.0, page.ui.background);
        page.hit(foot, Hit::Scrim.not_scrim());
        page.ink().black(bar.rect);
        let p = &page.on_island();
        p.text_mid(
            &bar.words,
            &p.f.head,
            bar.line[0],
            bar.line,
            p.ui.text,
            bar.line[2] + s,
        );
        if let Some(r) = bar.why {
            let words = "Some of these tasks are only yours to look at";
            p.text_mid(words, &p.f.small, r[0], r, p.ui.muted, r[2]);
        }
        for (r, icon, words, act) in bar.buttons {
            p.pill_button(r, icon, words, Hit::Pick(act), false);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::win::shelf::tests::{picture, run_for};
    use crate::win::{App, with_app};

    // Several tasks picked and changed at once, by the window's own hits and keys, on made-up tasks. Its pictures are
    // looked at.
    #[test]
    #[ignore = "needs a desktop: ONDAERO_TEST_HOME"]
    fn several_are_changed_at_once_and_put_back() {
        let home = std::path::PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap());
        let dir = crate::win::paths::roaming();
        assert!(dir.starts_with(&home));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            r#"{"language": "russian", "check_updates": false, "voice_assistant": false, "clipboard_history": false}"#,
        )
        .unwrap();
        unsafe {
            crate::win::RoInitialize(crate::win::RO_INIT_SINGLETHREADED).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let app = crate::win::start().unwrap();
            crate::win::APP.with(|slot| *slot.borrow_mut() = Some(app));
        }
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
        };
        with_app(App::open_tasks);
        let today = now().day;
        window(&mut |w| {
            let clock = planner::Clock {
                at_of: &|_| None,
                ms_of: &|_| None,
                today,
            };
            let task = |id: &str, list: &str, title: &str, column: &str, due: Option<String>| {
                json!({"id": id, "list_id": list, "title": title, "column_id": column, "due_date": due,
                    "created_ms": 1, "updated_ms": 1, "rank": null, "subtasks": []})
            };
            let mut filed = task("t2", "b", "Проверить форму заказа", "c1", None);
            filed["attachments"] =
                json!([{"id": "f", "name": "Форма.pdf", "size": 2048, "mime": "application/pdf"}]);
            w.board_mut().hub_welcome(&json!({
                "me": {"person_id": "anna", "name": "Анна"},
                "team_capabilities": {"team": true, "board_columns": true, "task_order": true},
                "spaces": [{"id": "h", "name": "Личное", "role": "owner"},
                    {"id": "s", "name": "Пекарня", "role": "owner"}, {"id": "z", "name": "Ремонт", "role": "viewer"}],
                "members": [{"space_id": "s", "person_id": "anna", "name": "Анна", "role": "owner"}],
                "lists": [{"id": "p", "space_id": "h", "name": "Личные дела", "default": true, "position": 0},
                    {"id": "b", "space_id": "s", "name": "Сайт", "position": 0, "columns": [
                        {"id": "c1", "name": "Сделать"}, {"id": "c2", "name": "В работе"}, {"id": "c3", "name": "Готово"}]},
                    {"id": "m", "space_id": "s", "name": "Поставки", "position": 1},
                    {"id": "k", "space_id": "z", "name": "Кухня", "position": 0}],
                "tasks": [
                    task("t1", "b", "Обновить меню на сайте", "c1", Some(today.add(1).key())),
                    filed,
                    task("t3", "b", "Написать о доставке", "c1", None),
                    task("t4", "b", "Выбрать шрифт", "c2", None),
                    task("p1", "p", "Записаться к врачу", "", Some(today.key())),
                    task("p2", "p", "Оплатить счёт за свет", "", None),
                    task("k1", "k", "Плитка", "", None)]
            }), &clock);
        });
        let hwnd = with_app(|app| app.tasks_window.as_ref().unwrap().hwnd).unwrap();
        // The person's own pointer, passing over it, is not the test's.
        unsafe {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(hwnd, false);
        }
        let size = |wide: i32, high: i32| unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{
                SWP_NOACTIVATE, SWP_NOMOVE, SetWindowPos,
            };
            SetWindowPos(hwnd, None, 0, 0, wide, high, SWP_NOMOVE | SWP_NOACTIVATE).unwrap();
        };
        let shot = |name: &str| {
            with_app(App::draw_tasks);
            run_for(250);
            // The page before goes softly, which a picture of a covered window does not wait for.
            window(&mut |w| w.ghost.visual.SetIsVisible(false).unwrap());
            run_for(50);
            picture(name, hwnd);
        };
        let list =
            |w: &TasksWindow, hub: &str| w.board.lists.iter().find(|l| l.hub == hub).unwrap().id;
        let task = |w: &TasksWindow, hub: &str| w.board.task_by_hub(hub).unwrap();
        let of = |w: &TasksWindow, hub: &str| w.board.task(task(w, hub)).unwrap().clone();
        // Pressed and let go on `hit`, as by a hand.
        let click = |hit: &dyn Fn(&TasksWindow) -> Hit| {
            with_app(App::draw_tasks);
            window(&mut |w| {
                let r = w.rect_of(hit(w));
                assert!(r[2] > 1.0, "not on the screen");
                let (x, y) = ((r[0] + r[2] * 0.4) as i32, (r[1] + r[3] / 2.0) as i32);
                w.press(x, y);
                w.release(x, y);
            });
        };
        let mut scale = 1.0;
        window(&mut |w| scale = w.scale());
        let by = |n: i32| (f64::from(n) * scale) as i32;
        size(by(1180), by(740));
        window(&mut |w| w.go(View::List(list(w, "b"))));
        with_app(App::draw_tasks);
        // From a task's menu.
        window(&mut |w| {
            let id = task(w, "t1");
            let menu = w.row_actions(id);
            let at = menu.iter().position(|a| a.1 == RowAction::Several).unwrap();
            w.open_pop(PopKind::Row(id), [0.0; 4], Some(Hit::Row(id)));
            w.pick(at);
            assert_eq!(w.picks(), [id]);
            assert!(w.side == Side::Nothing);
        });
        click(&|w| Hit::Row(task(w, "t2")));
        click(&|w| Hit::Check(task(w, "t4")));
        shot("p01-board");
        window(&mut |w| {
            assert_eq!(w.picks().len(), 3);
            assert!(!of(w, "t4").done && w.side == Side::Nothing);
        });
        // Two clicks on one: picked, and not opened.
        click(&|w| Hit::Row(task(w, "t4")));
        click(&|w| Hit::Row(task(w, "t4")));
        click(&|w| Hit::Row(task(w, "t4")));
        window(&mut |w| assert!(w.picks().len() == 2 && w.side == Side::Nothing));
        // To another column, and back with one Undo.
        click(&|_| Hit::Pick(Act::Move));
        shot("p02-move");
        window(&mut |w| {
            let at = w.pick_places().iter().position(|to| *to == To::Column(2));
            w.pick(at.unwrap());
            assert!((of(w, "t1").column, of(w, "t2").column) == (2, 2) && !w.picking());
            assert!(of(w, "t1").done, "the column of finished work finishes");
            assert_eq!(w.undos.count(), 1);
        });
        shot("p03-moved");
        window(&mut |w| {
            assert!(w.key(0x5A, false, true));
            for hub in ["t1", "t2"] {
                let task = of(w, hub);
                assert!(task.column == 0 && !task.done, "{hub}");
            }
            // To another list: only those it may go to.
            w.toggle_pick(task(w, "t1"));
            w.toggle_pick(task(w, "t2"));
            let places = w.pick_places();
            assert!(
                !places.contains(&To::List(list(w, "k")))
                    && !places.contains(&To::List(list(w, "b")))
            );
            let to = list(w, "m");
            w.pick_move(places.iter().position(|p| *p == To::List(to)).unwrap());
            assert_eq!((of(w, "t1").list, of(w, "t2").list), (to, to));
            w.activate(Hit::ToastUndo, false);
            assert_eq!(
                (of(w, "t1").list, of(w, "t2").list),
                (list(w, "b"), list(w, "b"))
            );
            // Everything, by the keyboard; Esc lets go of it.
            let id = task(w, "t3");
            w.focus = Some(Hit::Row(id));
            assert!(w.key(VK_SPACE.0, false, true) && w.picks() == [id]);
            assert!(w.key(0x41, false, true) && w.picks().len() == 4);
            assert!(w.key(VK_ESCAPE.0, false, false) && !w.picking());
            // Done together, then open again.
            w.toggle_pick(id);
            w.toggle_pick(task(w, "t4"));
            w.pick_act(Act::Done);
            assert!(of(w, "t3").done && of(w, "t4").done);
            w.toggle_pick(id);
            w.toggle_pick(task(w, "t4"));
            w.pick_act(Act::Done);
            assert!(!of(w, "t3").done && !of(w, "t4").done);
            // Deleted together, and back.
            w.toggle_pick(id);
            w.toggle_pick(task(w, "t4"));
            assert!(w.key(VK_DELETE.0, false, false));
            assert!(
                w.board
                    .task_by_hub("t3")
                    .is_none_or(|id| w.board.task(id).is_none())
            );
            assert!(w.key(0x5A, false, true) && of(w, "t3").title == "Написать о доставке");
            // None picked, nothing deleted.
            w.picked = Some(Default::default());
            w.focus = Some(Hit::Row(id));
            assert!(w.key(VK_DELETE.0, false, false) && w.board.task(id).is_some());
        });
        shot("p04-none");
        // All tasks: one only to look at keeps the rest from being changed; a filter hides what was picked.
        window(&mut |w| {
            w.go(View::All);
            assert!(!w.picking(), "another page");
            w.toggle_pick(task(w, "p2"));
            w.toggle_pick(task(w, "k1"));
        });
        shot("p05-look-only");
        window(&mut |w| {
            w.key(VK_DELETE.0, false, false);
            assert!(w.picking() && w.board.task(task(w, "k1")).is_some());
            w.toggle_pick(task(w, "k1"));
            w.toggle_pick(task(w, "p1"));
            w.filter = Filter::NoDate;
            assert_eq!(w.picks(), [task(w, "p2")]);
            w.filter = Filter::Everything;
        });
        click(&|_| Hit::Pick(Act::Due));
        shot("p06-due");
        // Hot, and of one priority, together; undone together too.
        window(&mut |w| {
            w.close_over(false);
            w.board.keeps_hot(true);
            let marks = |w: &TasksWindow| {
                let one = |hub| (w.board.marks(&of(w, hub)).0, w.board.is_hot(&of(w, hub)));
                [one("p1"), one("p2")]
            };
            let both = |w: &mut TasksWindow| {
                for hub in ["p1", "p2"] {
                    let id = task(w, hub);
                    w.start_picking(id);
                }
            };
            w.pick_act(Act::Hot);
            assert_eq!(marks(w), [(None, true); 2]);
            both(w);
            w.pick_act(Act::Priority);
            w.pick(1);
            assert_eq!(marks(w), [(Some(1), true); 2]);
            assert!(w.key(0x5A, false, true) && marks(w) == [(None, true); 2]);
            both(w);
            w.pick_act(Act::Hot);
            assert_eq!(marks(w), [(None, false); 2]);
            both(w);
        });
        click(&|_| Hit::Pick(Act::Due));
        window(&mut |w| {
            w.pick(1);
            let due = |hub| of(w, hub).due.map(|d| d.day);
            assert_eq!(
                (due("p1"), due("p2")),
                (Some(today.add(1)), Some(today.add(1)))
            );
            assert!(w.key(0x5A, false, true));
            let due = |hub| of(w, hub).due.map(|d| d.day);
            assert_eq!((due("p1"), due("p2")), (Some(today), None));
            w.toggle_pick(task(w, "p2"));
            w.pick_act(Act::MyDay);
            assert!(of(w, "p2").my_day);
            w.toggle_pick(task(w, "p2"));
            w.toggle_pick(task(w, "p1"));
        });
        size(by(620), by(620));
        shot("p07-narrow");
        window(&mut |w| w.theme_dark = Some(!w.theme_dark.unwrap()));
        shot("p08-other-theme");
        window(&mut |w| {
            w.go(View::Calendar);
            assert!(!w.toggle_pick(task(w, "p1")) && !w.picking());
        });
        run_for(600);
    }
}

#[cfg(test)]
impl TasksWindow {
    pub fn marks_wait_for_the_hub() {
        live::marks_wait_for_the_hub();
    }

    pub fn marks_go_after_a_start() {
        live::marks_go_after_a_start();
    }

    pub fn reminders_come_from_the_hub(late: bool) {
        live::reminders_come_from_the_hub(late);
    }

    pub fn a_link_waited_for_the_sign_in() {
        live::a_link_waited_for_the_sign_in();
    }

    pub fn two_change_one_task() {
        live::two_change_one_task();
    }

    pub fn links_are_made_ready() {
        live::links_are_made_ready();
    }

    pub fn one_person_leaves() -> (String, String) {
        live::one_person_leaves()
    }

    pub fn one_is_taken_out_of_a_space(home: &std::path::Path) {
        live::one_is_taken_out_of_a_space(home);
    }

    pub fn the_first_is_back_at_their_task(task: &str) {
        live::the_first_is_back_at_their_task(task);
    }

    pub fn nothing_of_theirs_is_left() {
        live::nothing_of_theirs_is_left();
    }

    pub fn the_next_person_has_their_own(task: &str) {
        live::the_next_person_has_their_own(task);
    }

    pub fn a_link_starts_the_program(what: &str) {
        live::a_link_starts_the_program(what);
    }
}

/// The priority and being hot with a real hub: changed elsewhere, here with the hub away, and kept over a restart.
#[cfg(test)]
mod live {
    use super::*;
    use crate::planner::View;
    use crate::win::shelf::tests::{picture, run_for};
    use crate::win::tasks_hub::ask_hub;
    use crate::win::{APP, App, with_app};
    use serde_json::{Value, json};
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;

    const ALL: [&str; 3] = ["Живая А", "Живая Б", "Живая В"];

    fn window(use_it: &mut dyn FnMut(&mut TasksWindow)) {
        with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
        with_app(App::tasks_tell);
        with_app(App::draw_tasks);
    }

    fn wait(what: &str, tenths: u32, came: &dyn Fn(&TasksWindow) -> bool) {
        let came = (0..tenths).any(|_| {
            run_for(100);
            let mut there = false;
            window(&mut |w| there = came(w));
            there
        });
        assert!(came, "{what}");
    }

    /// The hub of the stand away or back: whoever runs this watches the file.
    fn hub(on: bool) {
        let file = std::env::var_os("ONDAERO_TEST_SWITCH").unwrap();
        std::fs::write(file, if on { "on" } else { "off" }).unwrap();
    }

    fn named(w: &TasksWindow, title: &str) -> Option<planner::Task> {
        let mut all = w.board.tasks.iter().filter(|t| t.title == title);
        let one = all.next().cloned();
        assert!(all.next().is_none(), "{title} twice");
        one
    }

    /// The made-up ones of the page on show, in its order, each with what it is marked with.
    fn shown(w: &TasksWindow) -> Vec<(String, Option<u8>, bool)> {
        let day = crate::win::tasks_hub::with_clock(|clock| clock.today);
        let all = w.board.tasks_in(w.view, day).into_iter();
        all.filter(|t| ALL.contains(&t.title.as_str()))
            .map(|t| (t.title.clone(), w.board.marks(t).0, w.board.is_hot(t)))
            .collect()
    }

    /// What the person's automations are for here: an event each, by their names.
    const KINDS: [&str; 4] = ["task.priority", "task.hot", "task.done", "task.created"];

    /// How often each of them worked, for the made-up tasks.
    fn worked() -> [Vec<String>; 4] {
        let rules = ask_hub("GET", "/api/v1/rules", None, &json!({}));
        KINDS.map(|kind| {
            let mut rules = rules["rules"].as_array().unwrap().iter();
            let id = rules.find(|rule| rule["name"] == kind).unwrap()["id"].clone();
            let path = format!("/api/v1/rules/{}/runs", id.as_str().unwrap());
            let runs = ask_hub("GET", &path, None, &json!({}));
            let mut titles: Vec<String> = runs["runs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|run| {
                    let (title, state) = (run["title"].as_str(), run["state"].as_str());
                    format!(
                        "{} {}",
                        title.unwrap_or_default(),
                        state.unwrap_or_default()
                    )
                })
                .collect();
            titles.sort();
            titles
        })
    }

    fn there(hub: &str) -> Value {
        ask_hub("GET", &format!("/api/v1/tasks/{hub}"), None, &json!({}))
    }

    pub(super) fn marks_wait_for_the_hub() {
        window(&mut |w| {
            if w.over.is_some() {
                w.close_over(false);
            }
            let list = w.board.first_list().unwrap();
            for title in ALL {
                w.board.add(title, list, 0, None, false).unwrap();
            }
            w.go(View::Hot);
        });
        wait("not told", 100, &|w| {
            let here = |title: &&str| named(w, title).is_some_and(|t| w.board.at_hub(t.id));
            ALL.iter().all(here)
        });
        run_for(500);
        window(&mut |w| {
            for title in ALL {
                let id = named(w, title).unwrap().id;
                w.board.heat(id, true);
            }
            assert!(w.board.marks_wait());
        });
        wait("not hot", 100, &|w| !w.board.marks_wait());
        let hubs = with_app(|app| {
            let w = app.tasks_window.as_ref().unwrap();
            ALL.map(|title| named(w, title).unwrap().hub)
        });
        let hubs = hubs.unwrap();
        let before: Vec<Value> = hubs.iter().map(|hub| there(hub)).collect();
        assert!(
            before.iter().all(|t| t["work"]["hot"] == true),
            "{before:?}"
        );

        // Changed elsewhere, while the page is open: in its new place by itself.
        for (hub, priority) in hubs.iter().zip(["P2", "P1", "P0"]) {
            let path = format!("/api/v1/tasks/{hub}/work");
            ask_hub("PATCH", &path, None, &json!({"priority": priority}));
        }
        let (a, b, v) = (ALL[0].to_owned(), ALL[1].to_owned(), ALL[2].to_owned());
        let first = [
            (v.clone(), Some(0), true),
            (b.clone(), Some(1), true),
            (a.clone(), Some(2), true),
        ];
        wait("not in order", 100, &|w| shown(w) == first);
        let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd));
        let hwnd = hwnd.unwrap().unwrap();
        picture("20-marks-live", hwnd);

        // What was written under one of them, found by the search.
        let path = format!("/api/v1/tasks/{}/comments", hubs[1]);
        ask_hub(
            "POST",
            &path,
            None,
            &json!({"text": "Ключи у охраны, спросить Марину"}),
        );
        window(&mut |w| {
            w.activate(Hit::Search, true);
            "марину ключ".chars().for_each(|c| w.typed(c));
            assert!(w.board.said.waits);
        });
        wait("not found", 60, &|w| w.board.said.found.len() == 1);
        picture("23-said-live", hwnd);
        window(&mut |w| {
            w.key(VK_RETURN.0, false, false);
            let id = named(w, ALL[1]).unwrap().id;
            assert_eq!((w.over, w.side), (None, Side::Task(id)));
            w.close_side(false);
            w.go(View::Hot);
        });

        // Automations for what is now changed with the hub away.
        for kind in KINDS {
            let rule = json!({"name": kind, "on": true, "scope": {"kind": "all", "id": null},
                "when": {"kind": kind, "others": false},
                "do": [{"kind": "notify", "to": ["me"], "text": "{title}"}]});
            let path = format!("/api/v1/rules/{}", crate::win::tasks_hub::new_id());
            ask_hub("PUT", &path, None, &rule);
        }
        assert!(worked().iter().all(Vec::is_empty));

        // The hub away: two at once, by the bar of the picked ones.
        hub(false);
        wait("still there", 200, &|w| !w.board.online);
        window(&mut |w| {
            for title in [ALL[0], ALL[1]] {
                let id = named(w, title).unwrap().id;
                w.start_picking(id);
            }
            assert_eq!(w.picks().len(), 2);
            let none = PRIORITIES.iter().position(|(p, _)| *p == Some(3)).unwrap();
            w.pick_priority(none);
        });
        window(&mut |w| {
            let id = named(w, ALL[2]).unwrap().id;
            w.board.heat(id, false);
            assert!(w.board.marks_wait());
            let two = shown(w);
            assert_eq!(two.len(), 2, "{two:?}");
            assert!(two.iter().all(|one| one.1 == Some(3) && one.2), "{two:?}");
            assert!(!w.picking());
            w.activate(Hit::Check(id), false);
            let list = w.board.first_list().unwrap();
            w.board.add("Живая Г", list, 0, None, false).unwrap();
        });
        run_for(300);
        picture("21-marks-away", hwnd);
        // Closed like that.
    }

    /// Signed in, and Tasks opened from Welcome: the link pressed before is answered.
    pub(super) fn a_link_waited_for_the_sign_in() {
        window(&mut |w| {
            assert!(w.board.wanted_task.is_none());
            let said = w.toast.as_deref().unwrap_or_default();
            assert!(said.contains("удалена"), "{said}");
        });
    }

    /// The tasks the links of the test below are to: what became of each while the program was closed.
    /// Renamed on the site while its note is written here, closer and closer together: both stay, each time.
    pub(super) fn two_change_one_task() {
        let hub_id = with_app(|app| {
            let board = &app.tasks_window.as_ref().unwrap().board;
            let list = board.list(board.first_list().unwrap()).unwrap();
            let task = json!({"title": "Вдвоём", "list_id": list.hub});
            ask_hub("POST", "/api/v1/tasks", None, &task)["task"]["id"].clone()
        })
        .unwrap();
        let hub_id = hub_id.as_str().unwrap().to_owned();
        wait("not told", 60, &|w| w.board.task_by_hub(&hub_id).is_some());
        for turn in 0..20_u64 {
            let (title, note) = (format!("Имя {turn}"), format!("Заметка {turn}"));
            let (path, new) = (format!("/api/v1/tasks/{hub_id}"), title.clone());
            let site = std::thread::spawn(move || {
                let _first = (turn % 2 == 0)
                    .then(|| std::thread::sleep(std::time::Duration::from_millis(turn)));
                // As the site does: what was changed between reading and writing is read again.
                let gave = (0..5).any(|_| {
                    let was = ask_hub("GET", &path, None, &json!({}));
                    let mut tags = was["tags"].as_array().unwrap().clone();
                    tags.retain(|tag| !tag.as_str().unwrap().starts_with("site"));
                    tags.push(json!(format!("site{turn}")));
                    let name = json!({"title": new, "tags": tags, "version": was["version"]});
                    std::panic::catch_unwind(|| ask_hub("PATCH", &path, None, &name)).is_ok()
                });
                assert!(gave);
            });
            if turn % 2 == 1 {
                std::thread::sleep(std::time::Duration::from_millis(turn));
            }
            window(&mut |w| {
                let id = w.board.task_by_hub(&hub_id).unwrap();
                let task = w.board.task_mut(id).unwrap();
                task.note = note.clone();
                task.tags.retain(|tag| !tag.starts_with("here"));
                task.tags.push(format!("here{turn}"));
            });
            site.join().unwrap();
            run_for(700);
            let told = there(&hub_id);
            assert_eq!(
                (&told["title"], &told["note"]),
                (&json!(title), &json!(note)),
                "turn {turn}"
            );
            let mut tags = told["tags"].as_array().unwrap().clone();
            tags.sort_by_key(|tag| tag.to_string());
            let both = [format!("here{turn}"), format!("site{turn}")];
            assert_eq!(tags, both, "turn {turn}");
            window(&mut |w| {
                let id = w.board.task_by_hub(&hub_id).unwrap();
                let task = w.board.task(id).unwrap();
                assert_eq!(task.tags.len(), 2, "turn {turn}");
                assert_eq!((&task.title, &task.note), (&title, &note), "turn {turn}");
            });
        }
        ask_hub(
            "DELETE",
            &format!("/api/v1/tasks/{hub_id}"),
            None,
            &json!({}),
        );
        println!("TWO ok");
        window(&mut |w| {
            w.board.unkept = vec![planner::Unkept {
                title: "Договориться с поставщиком о доставке на субботу".into(),
                there: true,
                words: "Позвонить до обеда".into(),
            }];
        });
        window(&mut |w| {
            assert!(
                w.lost
                    .as_ref()
                    .unwrap()
                    .words
                    .contains("больше нельзя менять")
            );
            assert!(w.board.feed[0].text.contains("не сохранилась"));
        });
        run_for(700);
        let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd));
        picture("34-unkept", hwnd.unwrap().unwrap());
    }

    pub(super) fn links_are_made_ready() {
        let (home, space) = with_app(|app| {
            let board = &app.tasks_window.as_ref().unwrap().board;
            let list = board.list(board.first_list().unwrap()).unwrap();
            (list.hub.clone(), list.space.clone())
        })
        .unwrap();
        let other = json!({"name": "Другая доска", "space_id": space});
        let other = ask_hub("POST", "/api/v1/lists", None, &other)["id"].clone();
        let make = |title: &str| {
            let task = json!({"title": title, "list_id": home});
            ask_hub("POST", "/api/v1/tasks", None, &task)["task"].clone()
        };
        assert!(other.is_string());
        let (moved, deleted) = (make("Ссылка А"), make("Ссылка Б"));
        wait("not told", 100, &|w| {
            let here = |task: &Value| w.board.task_by_hub(task["id"].as_str().unwrap()).is_some();
            here(&moved) && here(&deleted)
        });
        run_for(500);
        // No message is heard from here on: the program is as good as closed.
        let path = |task: &Value| format!("/api/v1/tasks/{}", task["id"].as_str().unwrap());
        let to = json!({"list_id": other, "version": moved["version"]});
        ask_hub("PATCH", &path(&moved), None, &to);
        ask_hub("DELETE", &path(&deleted), None, &json!({}));
        let new = make("Ссылка В");
        let all = json!({"moved": moved["id"], "deleted": deleted["id"], "new": new["id"], "other": other});
        let file = std::env::var_os("ONDAERO_TEST_LINKS").unwrap();
        std::fs::write(file, all.to_string()).unwrap();
    }

    /// Whether the page in sight, and those left, show all there is.
    fn whole(w: &TasksWindow) -> bool {
        let none = crate::views::More::default();
        w.tag.is_none()
            && w.scope.is_none()
            && w.assignee.is_none()
            && w.more == none
            && w.sifts.is_empty()
    }

    /// Signed in, with a task open, pages narrowed, words typed and a word on the island: what another must not see.
    /// A task of theirs, and their address.
    pub(super) fn one_person_leaves() -> (String, String) {
        unsafe {
            crate::win::RoInitialize(crate::win::RO_INIT_SINGLETHREADED).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let app = crate::win::start().unwrap();
            APP.with(|slot| *slot.borrow_mut() = Some(app));
        }
        with_app(|app| app.open_main(crate::win::Mode::Tasks));
        wait("not connected", 300, &|w| w.board.online);
        run_for(700);
        let list = with_app(|app| {
            let board = &app.tasks_window.as_ref().unwrap().board;
            let list = board.list(board.first_list().unwrap()).unwrap();
            (list.hub.clone(), list.space.clone())
        })
        .unwrap();
        let one = json!({"title": "Чужая тайна", "list_id": list.0});
        let one = ask_hub("POST", "/api/v1/tasks", None, &one)["task"]["id"].clone();
        let one = one.as_str().unwrap().to_owned();
        wait("not told", 60, &|w| w.board.task_by_hub(&one).is_some());
        window(&mut |w| {
            w.go(View::All);
            w.scope = Some(list.1.clone());
            w.tag = Some("тайна".into());
            w.go(View::Next7);
        });
        with_app(|app| app.open_linked(&one));
        window(&mut |w| {
            assert!(w.reads(&one));
            w.activate(Hit::Note, true);
            "Набрано".chars().for_each(|c| w.typed(c));
        });
        with_app(|app| {
            let words = ("Чужая тайна".to_owned(), "слова".to_owned());
            app.post(crate::win::tasks_hub::task_alert(
                "task-comment",
                one.clone(),
                words,
            ));
        });
        let me = ask_hub("GET", "/api/v1/me", None, &json!({}));
        let email = me["user"]["email"].as_str();
        (one, email.unwrap_or_else(|| panic!("{me}")).to_owned())
    }

    fn shot(name: &str) {
        // As above: a picture of a covered window does not wait for the page before to go.
        window(&mut |w| w.ghost.visual.SetIsVisible(false).unwrap());
        run_for(200);
        let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd));
        picture(name, hwnd.unwrap().unwrap());
    }

    /// Somebody else, who watches `home`, shares a space and then takes this person out while they write in its task.
    pub(super) fn one_is_taken_out_of_a_space(home: &std::path::Path) {
        let me = ask_hub("GET", "/api/v1/me", None, &json!({}));
        std::fs::write(home.join("room-ask"), me["user"].to_string()).unwrap();
        let there = |name: &str| {
            let came = (0..200).any(|_| {
                run_for(100);
                home.join(name).exists()
            });
            assert!(came, "{name}");
        };
        there("room-made");
        let all = std::fs::read_to_string(home.join("room-made")).unwrap();
        let all: Value = serde_json::from_str(&all).unwrap();
        let of = |name: &str| all[name].as_str().unwrap().to_owned();
        // Asked by address: the letter may take a moment.
        for _ in 0..100 {
            let invites = ask_hub("GET", "/api/v1/invites", None, &json!({}));
            for one in invites["invites"].as_array().unwrap() {
                let path = format!("/api/v1/invites/{}/accept", one["id"].as_str().unwrap());
                ask_hub("POST", &path, None, &json!({}));
            }
            run_for(200);
            if home.join("room-in").exists() {
                break;
            }
        }
        there("room-in");
        let task = of("task");
        wait("not in", 100, &|w| w.board.task_by_hub(&task).is_some());
        with_app(|app| app.open_linked(&task));
        window(&mut |w| {
            assert!(w.reads(&task));
            w.activate(Hit::Note, true);
            "Набрано".chars().for_each(|c| w.typed(c));
        });
        std::fs::write(home.join("room-out"), "").unwrap();
        there("room-done");
        wait("still open", 60, &|w| w.side == Side::Nothing);
        run_for(900);
        window(&mut |w| {
            assert!(w.board.task_by_hub(&task).is_none() && w.edit.is_none());
            assert!(w.board.lists.iter().all(|list| list.hub != of("list")));
            assert!(w.lost.as_ref().unwrap().text.ends_with("Набрано"));
            // What is theirs stays.
            assert!(named(w, "Моя задача").is_some());
        });
        shot("36-taken-out");
        with_app(|app| app.open_linked(&task));
        window(&mut |w| {
            let said = w.toast.as_deref().unwrap_or_default();
            assert!(said.contains("не открыта") && w.side == Side::Nothing);
        });
    }

    pub(super) fn the_first_is_back_at_their_task(task: &str) {
        wait("not connected", 300, &|w| w.board.online);
        wait("not opened", 60, &|w| w.reads(task));
        window(&mut |w| {
            assert!(w.toast.is_none() && w.lost.is_none(), "{:?}", w.toast);
            assert!(named(w, "Моя задача").is_none());
        });
        run_for(700);
        shot("37-back-at-it");
        // The page narrowed before they signed in is whole.
        window(&mut |w| {
            w.go(View::All);
            assert!(w.tag.is_none() && w.scope.is_none() && w.assignee.is_none());
        });
    }

    pub(super) fn nothing_of_theirs_is_left() {
        wait("still signed in", 100, &|w| {
            !w.board.online && w.board.tasks.is_empty()
        });
        run_for(700);
        window(&mut |w| {
            assert!(whole(w) && w.side == Side::Nothing && w.behind.is_empty());
            assert!(w.toast.is_none() && w.lost.is_none(), "{:?}", w.toast);
            assert!(w.text.is_empty() && w.board.feed.is_empty());
        });
        let island = with_app(|app| app.island.alerts.keys()).unwrap();
        assert!(!island.contains(&"task-comment"), "{island:?}");
        // Left so on purpose: whoever comes next starts anew all the same.
        window(&mut |w| {
            w.go(View::All);
            w.tag = Some("тайна".into());
        });
    }

    pub(super) fn the_next_person_has_their_own(task: &str) {
        wait("not connected", 300, &|w| w.board.online);
        run_for(900);
        window(&mut |w| {
            assert!(whole(w) && w.behind.is_empty() && w.board.tasks.is_empty());
            // The link the other pressed before they signed in is not open to them.
            let said = w.toast.as_deref().unwrap_or_default();
            assert!(
                said.contains("не открыта") && w.side == Side::Nothing,
                "{said}"
            );
            // What they add is there.
            let list = w.board.first_list().unwrap();
            w.board.add("Моя задача", list, 0, None, false).unwrap();
        });
        let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd));
        run_for(900);
        picture("35-next-person", hwnd.unwrap().unwrap());
        with_app(|app| app.open_linked(task));
        window(&mut |w| assert!(w.side == Side::Nothing && w.toast.is_some()));
    }

    /// The program started by a link, signed in as the test above left it.
    pub(super) fn a_link_starts_the_program(what: &str) {
        let file = std::env::var_os("ONDAERO_TEST_LINKS").unwrap();
        let all: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        let task = all[what].as_str().unwrap().to_owned();
        unsafe {
            crate::win::RoInitialize(crate::win::RO_INIT_SINGLETHREADED).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let app = crate::win::start().unwrap();
            APP.with(|slot| *slot.borrow_mut() = Some(app));
        }
        with_app(App::welcome_first_run);
        with_app(|app| app.open_linked(&task));
        let said =
            |w: &TasksWindow, words: &str| w.toast.as_deref().is_some_and(|t| t.contains(words));
        let shot = |name: &str| {
            // As above: a picture of a covered window does not wait for the page before to go.
            window(&mut |w| w.ghost.visual.SetIsVisible(false).unwrap());
            run_for(50);
            let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd));
            picture(name, hwnd.unwrap().unwrap());
        };
        if what == "new" {
            window(&mut |w| {
                assert!(!w.reads(&task) && said(w, "откроется"), "{:?}", w.toast);
            });
            run_for(900);
            shot("30-link-waits");
            hub(true);
        }
        wait("not connected", 300, &|w| w.board.online);
        run_for(700);
        shot(&format!("31-link-{what}"));
        let on = |w: &TasksWindow| match w.view {
            View::List(id) => w.board.list(id).map(|l| l.hub.clone()),
            _ => None,
        };
        window(&mut |w| match what {
            "moved" => {
                assert!(w.reads(&task));
                assert_eq!(on(w).as_deref(), all["other"].as_str());
            }
            "deleted" => {
                assert_eq!(w.side, Side::Nothing);
                assert!(said(w, "удалена"), "{:?}", w.toast);
            }
            _ => assert!(w.reads(&task)),
        });
        window(&mut |w| assert!(!said(w, "откроется"), "{:?}", w.toast));
        if what == "new" {
            // Deleted elsewhere while it is read, its name being changed here.
            window(&mut |w| {
                w.toast = None;
                w.activate(Hit::Title, true);
                " и ещё".chars().for_each(|c| w.typed(c));
            });
            ask_hub("DELETE", &format!("/api/v1/tasks/{task}"), None, &json!({}));
            wait("still open", 60, &|w| w.side == Side::Nothing);
            window(&mut |w| {
                assert!(w.edit.is_none() && w.toast.is_none(), "{:?}", w.toast);
                assert!(w.lost.as_ref().unwrap().text.ends_with("и ещё"));
            });
            run_for(900);
            shot("32-link-gone");
            with_app(|app| app.open_linked(&task));
            window(&mut |w| assert!(w.side == Side::Nothing && said(w, "удалена")));
            // The same with a note, a comment, and with words for a new task, which go on being typed.
            let list = with_app(|app| {
                let board = &app.tasks_window.as_ref().unwrap().board;
                board.list(board.first_list().unwrap()).unwrap().hub.clone()
            });
            for (field, lost) in [
                (Hit::Note, Some("Набрано")),
                (Hit::CommentAdd, Some("Набрано")),
                (Hit::Quick, None),
            ] {
                let one = json!({"title": "Ссылка Г", "list_id": list});
                let one = ask_hub("POST", "/api/v1/tasks", None, &one)["task"]["id"].clone();
                let one = one.as_str().unwrap().to_owned();
                wait("not told", 60, &|w| w.board.task_by_hub(&one).is_some());
                with_app(|app| app.open_linked(&one));
                window(&mut |w| {
                    (w.toast, w.lost) = (None, None);
                    assert!(w.reads(&one));
                    w.activate(field, true);
                    "Набрано".chars().for_each(|c| w.typed(c));
                });
                ask_hub("DELETE", &format!("/api/v1/tasks/{one}"), None, &json!({}));
                wait("still open", 60, &|w| w.side == Side::Nothing);
                window(&mut |w| {
                    assert_eq!(w.lost.as_ref().map(|lost| lost.text.as_str()), lost);
                    assert_eq!(said(w, "удалена"), lost.is_none());
                    assert_eq!(w.edit.is_some(), lost.is_none());
                    assert_eq!(w.text, if lost.is_none() { "Набрано" } else { "" });
                });
            }
            // Its whole list deleted: that is said, and what was typed is still there to copy.
            let space = with_app(|app| {
                let board = &app.tasks_window.as_ref().unwrap().board;
                board
                    .list(board.first_list().unwrap())
                    .unwrap()
                    .space
                    .clone()
            });
            let list = json!({"name": "Уйдёт", "space_id": space});
            let list = ask_hub("POST", "/api/v1/lists", None, &list)["id"].clone();
            let one = json!({"title": "Ссылка Д", "list_id": list});
            let one = ask_hub("POST", "/api/v1/tasks", None, &one)["task"]["id"].clone();
            let one = one.as_str().unwrap().to_owned();
            wait("not told", 60, &|w| w.board.task_by_hub(&one).is_some());
            with_app(|app| app.open_linked(&one));
            window(&mut |w| {
                w.finish_edit(false);
                (w.toast, w.lost) = (None, None);
                w.activate(Hit::Note, true);
                "Набрано".chars().for_each(|c| w.typed(c));
            });
            let list = format!("/api/v1/lists/{}", list.as_str().unwrap());
            ask_hub("DELETE", &list, None, &json!({}));
            wait("still there", 60, &|w| w.view == View::MyDay);
            window(&mut |w| {
                let lost = w.lost.as_ref().unwrap();
                assert!(
                    lost.words.contains("Уйдёт") && lost.text == "Набрано",
                    "{}",
                    lost.words
                );
                assert!(w.toast.is_none() && w.side == Side::Nothing);
            });
            run_for(900);
            shot("33-list-gone");
            // Another person signed in: not theirs to copy.
            window(&mut |w| {
                w.lists_heard(None);
                assert!(w.lost.is_some());
                let whose = std::mem::replace(&mut w.board.drafts_of, "another".into());
                w.lists_heard(None);
                assert!(w.lost.is_none());
                w.board.drafts_of = whose;
            });
        }
        with_app(App::finish);
        APP.with(|slot| slot.borrow_mut().take());
    }

    /// A task's reminder rings as it comes due, without a due date and before one, and opens its task; those that came
    /// due while the program was off ring once it is on.
    pub(super) fn reminders_come_from_the_hub(late: bool) {
        unsafe {
            crate::win::RoInitialize(crate::win::RO_INIT_SINGLETHREADED).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let app = crate::win::start().unwrap();
            APP.with(|slot| *slot.borrow_mut() = Some(app));
        }
        let rings = |title: &str, tenths: u32| {
            for _ in 0..tenths {
                run_for(100);
                let alert = with_app(|app| {
                    let shown = app.island.alerts.shown.as_ref()?;
                    Some((shown.key, shown.title.clone(), shown.subtitle.clone()))
                });
                if let Some((key, _, words)) = alert.flatten().filter(|one| one.1 == title) {
                    assert_eq!(key, "reminder");
                    return words;
                }
            }
            panic!("{title} did not ring");
        };
        let close = || {
            with_app(App::alert_done);
            run_for(900);
        };
        let moment = |ms: i64| {
            let seconds = (crate::win::island::now_ms() + ms).div_euclid(1000);
            let (day, hour, minute, second, _) = crate::calendar::civil(seconds * 1000);
            format!("{}T{hour:02}:{minute:02}:{second:02}Z", day.key())
        };
        let make = |task: Value| {
            let made = ask_hub("POST", "/api/v1/tasks", None, &task);
            made["task"]["id"]
                .as_str()
                .unwrap_or_else(|| panic!("{made}"))
                .to_owned()
        };
        if late {
            let words = rings("Пока выключено", 200);
            assert!(words.starts_with("Напоминание \u{b7} "), "{words}");
            run_for(900);
            picture("41-reminder-late", with_app(|app| app.island.hwnd).unwrap());
            close();
            assert!(rings("Тоже пропущено", 50).starts_with("Напоминание \u{b7} "));
            close();
            run_for(3000);
            let left = with_app(|app| {
                let shown = app.island.alerts.shown.as_ref();
                shown
                    .filter(|a| a.key == "reminder")
                    .map(|a| a.title.clone())
            });
            assert_eq!(left.flatten(), None, "once");
        } else {
            with_app(|app| app.open_task_window(None));
            wait("not connected", 300, &|w| w.board.online);
            // At its own moment, with no due date.
            let bare = make(json!({"title": "Без срока", "reminder_at": moment(4000)}));
            assert_eq!(rings("Без срока", 120), "Reminder");
            run_for(900);
            picture("40-reminder", with_app(|app| app.island.hwnd).unwrap());
            with_app(|app| app.decide(0));
            wait("not opened", 30, &|w| w.reads(&bare));
            close();
            // So long before the due time: half an hour before one that is half an hour from the next minute.
            let here = crate::win::tasks_hub::at_of(crate::win::island::now_ms() + 31 * 60_000);
            let here = here.unwrap();
            let due = json!({"title": "Со сроком", "due_date": here.day.key(), "reminder_before_min": 30,
                "due_time": format!("{:02}:{:02}", here.minute / 60, here.minute % 60)});
            make(due);
            assert_eq!(rings("Со сроком", 700), "Reminder");
            close();
            make(json!({"title": "Пока выключено", "reminder_at": moment(5000)}));
            make(json!({"title": "Тоже пропущено", "reminder_at": moment(6000)}));
        }
        with_app(App::finish);
        APP.with(|slot| slot.borrow_mut().take());
    }

    /// The same program started again, the hub still away; then back.
    pub(super) fn marks_go_after_a_start() {
        unsafe {
            crate::win::RoInitialize(crate::win::RO_INIT_SINGLETHREADED).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let app = crate::win::start().unwrap();
            APP.with(|slot| *slot.borrow_mut() = Some(app));
        }
        with_app(|app| app.open_task_window(None));
        run_for(4000);
        with_app(|app| assert!(!app.tasks_window.as_ref().unwrap().board.online));
        hub(true);
        wait("not back", 300, &|w| w.board.online);
        window(&mut |w| w.go(View::Hot));
        let is = |w: &TasksWindow| {
            let two = shown(w);
            two.len() == 2 && two.iter().all(|one| one.1 == Some(3) && one.2)
        };
        wait("not as it was left", 50, &is);
        wait("not sent", 100, &|w| !w.board.marks_wait());
        let hubs = with_app(|app| {
            let w = app.tasks_window.as_ref().unwrap();
            ALL.map(|title| named(w, title).unwrap().hub)
        });
        let told: Vec<_> = hubs.unwrap().iter().map(|hub| there(hub)).collect();
        let work = |t: &Value| (t["work"]["priority"].clone(), t["work"]["hot"] == true);
        assert_eq!(work(&told[0]), (json!("P3"), true));
        assert_eq!(work(&told[1]), (json!("P3"), true));
        assert_eq!(work(&told[2]), (json!("P0"), false));
        let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd));
        picture("22-marks-back", hwnd.unwrap().unwrap());

        // Each change made with the hub away set off its automation once.
        let once = |what: &[&str]| -> Vec<String> {
            what.iter().map(|title| format!("{title} done")).collect()
        };
        let all_once = [
            once(&ALL[..2]),
            once(&ALL[2..]),
            once(&ALL[2..]),
            once(&["Живая Г"]),
        ];
        assert!(
            (0..100).any(|_| {
                run_for(100);
                worked() == all_once
            }),
            "{:?}",
            worked()
        );

        // One the hub will not have: said, and the task is as it was.
        window(&mut |w| {
            let id = named(w, ALL[0]).unwrap().id;
            w.board.prioritize(id, Some(9));
            assert!(w.board.marks_wait());
        });
        wait("not refused", 100, &|w| !w.board.marks_wait());
        window(&mut |w| {
            let task = named(w, ALL[0]).unwrap();
            assert_eq!(w.board.marks(&task).0, Some(3));
            assert!(
                w.board.feed[0].text.contains("не принял"),
                "{:?}",
                w.board.feed[0]
            );
        });
        run_for(1500);
        assert_eq!(worked(), all_once);

        // The automations open while the hub goes away and comes back: they are read again by themselves.
        let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd));
        let hwnd = hwnd.unwrap().unwrap();
        window(&mut |w| {
            let list = w.board.first_list().unwrap();
            w.auto_of_list(list);
        });
        wait("not read", 60, &|w| w.board.automations.rules.len() == 4);
        hub(false);
        wait("still there", 200, &|w| !w.board.online);
        window(&mut |w| {
            let id = w.board.automations.rules[0].id.clone();
            let request = w.board.automations.turn(&id).unwrap();
            w.board.asks.push(crate::planner::Ask::Rules(request));
        });
        wait("not failed", 100, &|w| w.board.automations.failed);
        run_for(300);
        window(&mut |w| w.ghost.visual.SetIsVisible(false).unwrap());
        run_for(200);
        picture("24-auto-away", hwnd);
        hub(true);
        wait("not read again", 300, &|w| {
            w.board.online && !w.board.automations.failed && !w.board.automations.busy
        });
        window(&mut |w| {
            let rules = &w.board.automations.rules;
            assert!(rules.len() == 4 && rules.iter().all(|rule| rule.on));
        });
        run_for(300);
        window(&mut |w| w.ghost.visual.SetIsVisible(false).unwrap());
        run_for(200);
        picture("25-auto-back", hwnd);
        with_app(App::finish);
        APP.with(|slot| slot.borrow_mut().take());
    }
}
