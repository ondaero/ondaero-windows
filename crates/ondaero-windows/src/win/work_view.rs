// SPDX-License-Identifier: GPL-3.0-or-later

//! An assistant's work in the open task: who has it, what it is stuck on, when the task counts as done, its last
//! checks and the pages it tied to the task; and a button that takes the task back from it.

use super::*;
use crate::planner::Ask;

/// So much of a report is read in the card; the whole is a wall of words.
const READ: usize = 420;

impl TasksWindow {
    /// Asks the hub for the work on the open task, where it knows of such.
    pub(super) fn ask_work(&mut self) {
        if let Side::Task(id) = self.side {
            self.board.query_work(id);
        }
    }

    pub(super) fn work_link(&mut self, at: usize) {
        let Some(task) = self.open_hub() else { return };
        let link = self
            .board
            .work
            .of(&task)
            .and_then(|work| work.links.get(at));
        if let Some(link) = link {
            self.board.asks.push(Ask::Web(link.url.clone()));
        }
    }

    /// The assistant no longer has the open task: the person does it, or gives it to another.
    pub(super) fn work_free(&mut self) {
        if let Some(task) = self.open_hub() {
            self.board.asks.push(Ask::Free { task });
        }
    }

    fn open_hub(&self) -> Option<String> {
        let Side::Task(id) = self.side else {
            return None;
        };
        self.board.task(id).map(|task| task.hub.clone())
    }

    pub(super) fn draw_work(
        &self,
        p: &Painter,
        task: &planner::Task,
        [x, y, inner]: [f64; 3],
    ) -> f64 {
        let (s, ui) = (p.s, p.ui);
        let none = crate::task_work::Work::default();
        let work = self.board.work.of(&task.hub).unwrap_or(&none);
        let held = self.holder_words(task);
        if held.is_none() && *work == none {
            return y;
        }
        let mut y = self.task_section(p, "Assistant\u{2019}s work", "", [x, y, inner]);
        if let Some((words, icon)) = held {
            let line = [x, y, inner, 32.0 * s];
            p.icon(icon, x, y + 8.0 * s, 16.0 * s, ui.accent);
            let free = self.board.online && self.board.task_writable(task.id);
            let wide = if free {
                p.ink().capsule_width(false, &tr("Take it back"))
            } else {
                0.0
            };
            let at = x + 26.0 * s;
            p.text_mid(
                &words,
                &p.f.body,
                at,
                line,
                ui.text,
                inner - 34.0 * s - wide,
            );
            if free {
                let button = [x + inner - wide, y, wide, 32.0 * s];
                p.pill_button(button, "", "Take it back", Hit::WorkFree, false);
            }
            y += 40.0 * s;
        }
        if let Some(why) = &work.blocked {
            let words = tr("In the way: {why}").replace("{why}", why);
            y += p.wrapped(&words, &p.f.body, x, y, inner, ui.danger) + 10.0 * s;
        }
        let part = |name: &str, words: &str, y: f64| {
            let top = p.wrapped(name, &p.f.small, x, y, inner, ui.muted) + 2.0 * s;
            top + p.wrapped(words, &p.f.body, x, y + top, inner, ui.text) + 10.0 * s
        };
        if let Some(words) = &work.acceptance {
            let words = crate::people_files::glimpse(words, READ);
            y += part("When it counts as done", &words, y);
        }
        if let Some(report) = &work.report {
            let name = tr(match report.outcome.as_str() {
                "passed" => "Last check: passed",
                "failed" => "Last check: failed",
                _ => "Last check: passed in part",
            });
            let name = if report.who.is_empty() {
                name
            } else {
                format!("{name} \u{b7} {}", report.who)
            };
            y += part(
                &name,
                &crate::people_files::glimpse(&report.summary, READ),
                y,
            );
        }
        for (i, link) in work.links.iter().enumerate() {
            let hit = Hit::WorkLink(i);
            let r = [x - 12.0 * s, y, inner + 24.0 * s, 34.0 * s];
            p.ink().tint(r, r[3] / 2.0, p.state(hit));
            p.icon("isle-link", x + s, y + 9.0 * s, 16.0 * s, ui.muted);
            // Where it leads is said as well: an assistant chose the title.
            let host = link.url.split('/').nth(2).unwrap_or_default();
            let wide = p.measure(host, &p.f.small).min(inner * 0.4);
            let room = inner - 30.0 * s - wide - 12.0 * s;
            p.text_mid(&link.title, &p.f.body, x + 30.0 * s, r, ui.text, room);
            p.text_mid(host, &p.f.small, x + inner - wide, r, ui.muted, wide + 1.0);
            p.hit(r, hit);
            p.ring_if(hit, r, r[3] / 2.0);
            y += 34.0 * s;
        }
        y + 4.0 * s
    }
}
