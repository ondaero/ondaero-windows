// SPDX-License-Identifier: GPL-3.0-or-later

//! The Tasks window's Files: files to and from the people one shares a space or a board with (`people_files.rs`
//! keeps them). Sending asks for a person, then a file; one that comes is taken only after Accept here, and one
//! that can run a program after a second yes.

use std::cell::Cell;

use super::{Errors, Hit, Over, Painter, TasksWindow, pick_file, size_words, tr};
use crate::people_files::{Answer, Item, key};
use crate::planner::Ask;

/// What the Files window shows. People and files go by `people_files::key`, never by their place in a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Page {
    #[default]
    List,
    People,
    /// Who gets the copied text (`State::text`).
    Text,
    Blocked,
    /// Asked again before a file that can run a program is taken.
    Risk(u64),
    /// Asked before nothing more is taken from a sender.
    Block(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Press {
    Close,
    Show(Page),
    To(u64),
    Take(u64),
    /// Words received, on the clipboard again.
    Copy(u64),
    Decline(u64),
    Cancel(u64),
    /// The yes of `Page::Risk` and `Page::Block`.
    Sure,
    Unblock(u64),
}

#[derive(Default)]
pub(super) struct State {
    pub page: Page,
    /// The clipboard's words as Send text was pressed: those shown are those sent.
    pub text: String,
    pub scroll: f64,
    pub limit: Cell<f64>,
}

/// What a transfer is called in the list.
fn file_words(name: &str, text: bool) -> &str {
    if text { "Text" } else { name }
}

impl TasksWindow {
    /// The Files window, over whatever the Tasks window shows.
    pub fn open_files(&mut self) {
        if !self.board.files.ready {
            return;
        }
        if self.over.is_some() {
            self.close_over(false);
        }
        self.finish_edit(true);
        self.files_page(Page::List);
        self.board.files.trouble = None;
        self.over = Some(Over::Files);
        self.board.asks.push(Ask::Blocks);
    }

    fn files_page(&mut self, page: Page) {
        if page == Page::Text {
            match crate::win::shelf::clipboard::words_to_send() {
                Ok(words) => {
                    self.board.files.trouble = None;
                    self.files.text = words;
                }
                Err(why) => {
                    self.board.files.trouble = Some(why);
                    self.files_page(Page::List);
                    return;
                }
            }
        } else {
            self.files.text.clear();
        }
        self.files.page = page;
        self.files.scroll = 0.0;
        self.focus = Some(Hit::FilesPress(match page {
            Page::List => Press::Show(Page::People),
            _ => Press::Show(Page::List),
        }));
    }

    pub(super) fn files_press(&mut self, press: Press, keyboard: bool) {
        match press {
            Press::Close => self.close_over(keyboard),
            Press::Show(page) => self.files_page(page),
            Press::To(at) => {
                let Some((to, name)) = self
                    .board
                    .file_people()
                    .into_iter()
                    .find(|(id, _)| key(id) == at)
                else {
                    return;
                };
                if self.over != Some(Over::Files) {
                    self.open_files();
                }
                let text = std::mem::take(&mut self.files.text);
                let words = self.files.page == Page::Text;
                self.files_page(Page::List);
                if words {
                    self.board.offer_text(to, name, text, false);
                    return;
                }
                let Some(path) = pick_file(self.hwnd) else {
                    return;
                };
                self.board.offer_file(to, name, path, false);
            }
            Press::Take(at) => {
                if let Some(item) = self.board.files.by_key(at).cloned() {
                    if item.waits() && item.executable {
                        self.files_page(Page::Risk(at));
                    } else {
                        self.files_take(item);
                    }
                }
            }
            Press::Copy(at) => {
                let book = &mut self.board.files;
                let words = book
                    .by_key(at)
                    .and_then(|item| book.texts.get(&item.id))
                    .cloned();
                if let Some(words) = words
                    && crate::win::shelf::clipboard::put_text(self.hwnd, &words).is_none()
                {
                    book.trouble = Some("The clipboard is busy. Try again.");
                }
            }
            Press::Decline(at) => self.files_answer(at, Answer::Decline),
            Press::Cancel(at) => self.files_answer(at, Answer::Cancel),
            Press::Sure => match self.files.page {
                Page::Risk(at) => {
                    self.files_page(Page::List);
                    if let Some(item) = self.board.files.by_key(at).cloned() {
                        self.files_take(item);
                    }
                }
                Page::Block(at) => {
                    self.files_page(Page::List);
                    self.files_answer(at, Answer::Block);
                }
                _ => {}
            },
            Press::Unblock(at) => {
                let person = self
                    .board
                    .files
                    .blocked
                    .iter()
                    .find(|(id, _)| key(id) == at)
                    .map(|(id, _)| id.clone());
                if let Some(person) = person {
                    self.board.files.trouble = None;
                    self.board.asks.push(Ask::Unblock { person });
                }
            }
        }
    }

    fn files_take(&mut self, item: Item) {
        self.board.take_offer(item);
    }

    fn files_answer(&mut self, at: u64, answer: Answer) {
        let book = &mut self.board.files;
        let Some(id) = book.by_key(at).map(|item| item.id.clone()) else {
            return;
        };
        if book.busy.insert(id.clone()) {
            book.trouble = None;
            self.board.asks.push(Ask::Answer { id, answer });
        }
    }

    pub(super) fn files_wheel(&mut self, step: f64) -> bool {
        let before = self.files.scroll;
        self.files.scroll = (before - step).clamp(0.0, self.files.limit.get());
        before != self.files.scroll
    }

    pub(super) fn draw_files(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let book = &self.board.files;
        let r = self.modal(p, 520. * s, 560. * s, false);
        let x = r[0] + 20. * s;
        let w = r[2] - 40. * s;
        let mut y = r[1] + 16. * s;
        let press = |press| Hit::FilesPress(press);
        p.button_icon(
            [x + w - 32. * s, y, 32. * s, 32. * s],
            "isle-close-symbolic",
            press(Press::Close),
        );
        let mut left = x;
        if self.files.page != Page::List {
            p.button_icon(
                [x - 6. * s, y, 32. * s, 32. * s],
                "isle-chevron-left-symbolic",
                press(Press::Show(Page::List)),
            );
            left += 32. * s;
        }
        let title = match self.files.page {
            Page::List => "Files",
            Page::People => "Who gets the file?",
            Page::Text => "Who gets the text?",
            Page::Blocked => "You take no files from",
            Page::Risk(_) => "Accept a file that can run a program?",
            Page::Block(_) => "Take no more files?",
        };
        p.text_mid(
            title,
            &p.f.head,
            left,
            [left, y, w, 32. * s],
            ui.text,
            x + w - 40. * s - left,
        );
        y += 42. * s;
        if let Page::Risk(at) | Page::Block(at) = self.files.page {
            self.draw_files_sure(p, at, [x, y, w, r[1] + r[3] - y]);
            return;
        }
        if self.files.page == Page::List {
            let half = (w - 8. * s) / 2.;
            p.pill_button(
                [x, y, half, 36. * s],
                "isle-send-symbolic",
                "Send a file",
                press(Press::Show(Page::People)),
                true,
            );
            p.pill_button(
                [x + half + 8. * s, y, half, 36. * s],
                "isle-text",
                "Send copied text",
                press(Press::Show(Page::Text)),
                true,
            );
            if !book.blocked.is_empty() {
                y += 44. * s;
                p.pill_button(
                    [x, y, w, 36. * s],
                    "isle-people",
                    "Blocked people",
                    press(Press::Show(Page::Blocked)),
                    false,
                );
            }
            y += 46. * s;
            y += p.wrapped(
                "Up to 25 MB each. The file is handed over only after the person accepts it; an offer waits for 24 hours.",
                &p.f.small,
                x,
                y,
                w,
                ui.secondary,
            ) + 10. * s;
        }
        if let Some(trouble) = book.trouble {
            y += p.wrapped(trouble, &p.f.small, x, y, w, ui.accent_error()) + 10. * s;
        }
        if self.files.page == Page::Text {
            let words = crate::people_files::glimpse(&self.files.text, 200);
            y += p.wrapped(
                &format!("\u{201C}{words}\u{201D}"),
                &p.f.small,
                x,
                y,
                w,
                ui.secondary,
            ) + 12. * s;
        }
        let body = [x - 4. * s, y, w + 8. * s, r[1] + r[3] - 14. * s - y];
        p.clip(body);
        let top = y - self.files.scroll;
        let mut y = top;
        match self.files.page {
            Page::People | Page::Text => self.draw_files_people(p, x, &mut y, w),
            Page::Blocked => {
                for (id, name) in &book.blocked {
                    let line = [x, y, w, 40. * s];
                    p.text_mid(name, &p.f.body, x + 6. * s, line, ui.text, w - 150. * s);
                    p.pill_button(
                        [x + w - 136. * s, y + 4. * s, 134. * s, 32. * s],
                        "",
                        "Allow again",
                        press(Press::Unblock(key(id))),
                        false,
                    );
                    y += 44. * s;
                }
            }
            _ => {
                if book.items.is_empty() && book.sending.is_empty() {
                    p.text(
                        "Nothing sent or received yet.",
                        &p.f.body,
                        x,
                        y + 6. * s,
                        ui.secondary,
                        w,
                    );
                }
                for (_, file, person) in &book.sending {
                    p.text(
                        file_words(file, file == crate::people_files::TEXT_NAME),
                        &p.f.body,
                        x + 6. * s,
                        y + 6. * s,
                        ui.text,
                        w - 12. * s,
                    );
                    let words = tr("Sending to {name}\u{2026}").replace("{name}", person);
                    p.text(
                        &words,
                        &p.f.small,
                        x + 6. * s,
                        y + 28. * s,
                        ui.secondary,
                        w - 12. * s,
                    );
                    y += 56. * s;
                }
                for item in &book.items {
                    y += self.draw_file(p, item, x, y, w);
                }
            }
        }
        p.unclip();
        self.files.limit.set((y - top - body[3]).max(0.0));
    }

    fn draw_files_people(&self, p: &Painter, x: f64, y: &mut f64, w: f64) {
        let s = p.s;
        let people = self.board.file_people();
        if people.is_empty() {
            p.wrapped(
                "Files go to people you share a space or a board with. Invite someone first.",
                &p.f.body,
                x,
                *y,
                w,
                p.ui.secondary,
            );
        }
        for (id, name) in &people {
            let line = [x, *y, w, 40. * s];
            let hit = Hit::FilesPress(Press::To(key(id)));
            if p.lit(hit) {
                p.fill(line, 8. * s, p.ui.nav_hover);
            }
            p.avatar(name, [x + 6. * s, *y + 7. * s, 26. * s, 26. * s]);
            p.text_mid(name, &p.f.body, x + 42. * s, line, p.ui.text, w - 50. * s);
            p.hit(line, hit);
            p.ring_if(hit, line, 8. * s);
            *y += 42. * s;
        }
    }

    /// One transfer: what it is, how it stands and what can be done; the height it takes.
    fn draw_file(&self, p: &Painter, item: &Item, x: f64, y: f64, w: f64) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let book = &self.board.files;
        let at = key(&item.id);
        let busy = book.busy.contains(&item.id);
        let press = |press| Hit::FilesPress(press);
        p.fill([x, y, w, 1.0_f64.max(s * 0.5)], 0.0, ui.stroke);
        p.icon(
            if item.incoming {
                "isle-save-symbolic"
            } else {
                "isle-send-symbolic"
            },
            x + 4. * s,
            y + 13. * s,
            18. * s,
            ui.accent,
        );
        let inner = x + 32. * s;
        let cancel = !item.incoming
            && matches!(
                item.status,
                crate::people_files::Status::Offered | crate::people_files::Status::Accepted
            );
        let words_here = item.is_text().then(|| book.texts.get(&item.id)).flatten();
        let side = (cancel || book.here(item) || words_here.is_some()) && !busy;
        let room = w - 36. * s - if side { 116. * s } else { 0.0 };
        p.text(
            file_words(&item.name, item.is_text()),
            &p.f.body,
            inner,
            y + 8. * s,
            ui.text,
            room,
        );
        let who = tr(if item.incoming {
            "from {name}"
        } else {
            "to {name}"
        })
        .replace("{name}", &item.person_name);
        let mut about = format!("{who} \u{b7} {}", size_words(item.size));
        if !item.place.is_empty() {
            about.push_str(" \u{b7} ");
            about.push_str(&item.place);
        }
        p.text(&about, &p.f.small, inner, y + 30. * s, ui.secondary, room);
        let mut below = y + 48. * s;
        let words = if busy {
            Some(if item.incoming {
                "Receiving\u{2026}"
            } else {
                "Waiting for the hub\u{2026}"
            })
        } else {
            book.words(item)
        };
        if let Some(words) = words {
            p.text(words, &p.f.small, inner, below, ui.secondary, w - 36. * s);
            below += 18. * s;
        }
        if let Some(words) = words_here {
            let words = crate::people_files::glimpse(words, 240);
            below += p.wrapped(
                &words,
                &p.f.body,
                inner,
                below + 2. * s,
                w - 36. * s,
                ui.text,
            ) + 6. * s;
        }
        if side {
            let button = [x + w - 112. * s, y + 12. * s, 110. * s, 32. * s];
            if words_here.is_some() {
                p.pill_button(button, "", "Copy", press(Press::Copy(at)), false);
            } else if cancel {
                p.pill_button(button, "", "Take back", press(Press::Cancel(at)), false);
            } else {
                p.pill_button(button, "", "Download", press(Press::Take(at)), true);
            }
        }
        if item.waits() && !busy {
            if item.executable {
                p.text(
                    "This file can run a program",
                    &p.f.small,
                    inner,
                    below,
                    ui.accent_error(),
                    w - 36. * s,
                );
                below += 18. * s;
            }
            below += 4. * s;
            let wide = (w - 36. * s - 16. * s) / 3.;
            for (i, (words, what, on)) in [
                (
                    if item.is_text() { "Copy" } else { "Accept" },
                    Press::Take(at),
                    true,
                ),
                ("Decline", Press::Decline(at), false),
                ("Block sender", Press::Show(Page::Block(at)), false),
            ]
            .into_iter()
            .enumerate()
            {
                p.pill_button(
                    [inner + i as f64 * (wide + 8. * s), below, wide, 32. * s],
                    "",
                    words,
                    press(what),
                    on,
                );
            }
            below += 36. * s;
        }
        below + 8. * s - y
    }

    fn draw_files_sure(&self, p: &Painter, at: u64, r: [f64; 4]) {
        let s = p.s;
        let [x, mut y, w, _] = r;
        let Some(item) = self.board.files.by_key(at).filter(|item| item.waits()) else {
            p.wrapped(
                "This file was answered already or is no longer available.",
                &p.f.body,
                x,
                y,
                w,
                p.ui.secondary,
            );
            return;
        };
        let risk = matches!(self.files.page, Page::Risk(_));
        let words = tr(if risk {
            "\u{201C}{file}\u{201D} from {name} may harm this computer when opened. Accept it only if you expected it."
        } else {
            "Everything {name} has offered is declined, and they cannot offer you files until you allow it again."
        })
        .replace("{name}", &item.person_name)
        .replace("{file}", &item.name);
        y += p.wrapped(&words, &p.f.body, x, y, w, p.ui.text) + 20. * s;
        let half = (w - 8. * s) / 2.;
        p.pill_button(
            [x, y, half, 36. * s],
            "",
            "Cancel",
            Hit::FilesPress(Press::Show(Page::List)),
            false,
        );
        p.pill_button(
            [x + half + 8. * s, y, half, 36. * s],
            "",
            if risk {
                "Accept anyway"
            } else {
                "Block sender"
            },
            Hit::FilesPress(Press::Sure),
            true,
        );
    }
}
