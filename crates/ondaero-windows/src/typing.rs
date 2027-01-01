// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Typing in a field the way Windows' own fields have it: a caret and a selection, Shift with the arrows, Ctrl for
//! whole words, Ctrl+A, Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+Z and Ctrl+Y, Home and End (of a line, in a note).
//!
//! A `Caret` is kept beside the `String` a page already types into, so the page keeps its words where it always
//! has: words the page puts there itself (a task opened, a field emptied) put the caret at their end.

use std::ops::Range;

use crate::edit::{next_boundary, next_word, previous_boundary, previous_word, snap};

/// How many changes Ctrl+Z goes back through.
const UNDO_DEPTH: usize = 100;

/// A key a field takes, as the keyboard gave it (Ctrl and Shift go with it to `Caret::press`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Back,
    Delete,
    All,
    Copy,
    Cut,
    Paste(String),
    Undo,
    Redo,
}

/// What a key did: whether the words changed, and words for the clipboard.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pressed {
    pub changed: bool,
    pub copy: Option<String>,
}

/// The caret and the selection in a page's words, with what Ctrl+Z brings back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caret {
    /// The words as this caret last left them: other words mean the page put new ones there.
    seen: String,
    /// What the words are for (a field, a task's note): another field starts afresh.
    owner: String,
    /// Byte offsets, on characters' boundaries: where the caret is, and the other end of what is selected.
    pub caret: usize,
    pub anchor: usize,
    undo: Vec<(String, usize)>,
    redo: Vec<(String, usize)>,
    /// The last change was a letter typed: letters typed in a row are undone together.
    typing: bool,
    /// The last words put in did not fit whole: the end of them was left out.
    pub cut: bool,
}

impl Caret {
    /// Starts afresh when the page has put other words there, or they are another field's.
    pub fn sync(&mut self, text: &str, owner: &str) {
        if self.seen != text || self.owner != owner {
            *self = Self {
                seen: text.to_owned(),
                owner: owner.to_owned(),
                caret: text.len(),
                anchor: text.len(),
                ..Self::default()
            };
        }
    }

    /// The caret and the other end of the selection in `text` as it is now (at its end when the page has put other
    /// words there since): for drawing, which cannot change the caret.
    pub fn shown(&self, text: &str) -> (usize, usize) {
        if self.seen == text {
            (self.caret.min(text.len()), self.anchor.min(text.len()))
        } else {
            (text.len(), text.len())
        }
    }

    pub fn selection(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    /// The caret to `at`, with `extend` keeping the other end where it was (Shift held).
    pub fn place(&mut self, text: &str, at: usize, extend: bool) {
        self.caret = snap(text, at.min(text.len()));
        if !extend {
            self.anchor = self.caret;
        }
        self.typing = false;
    }

    /// `typed` put in place of what is selected, `lines` keeping its line breaks (a note's), at most `max`
    /// characters in all; whether the words changed. A letter typed (`letter`) is undone with those typed with it.
    pub fn insert(
        &mut self,
        text: &mut String,
        typed: &str,
        lines: bool,
        max: usize,
        letter: bool,
    ) -> bool {
        let typed = clean(typed, lines);
        let range = self.selection();
        let kept = text.chars().count() - text[range.clone()].chars().count();
        let room = max.saturating_sub(kept);
        self.cut = typed.chars().count() > room;
        let typed: String = typed.chars().take(room).collect();
        if typed.is_empty() && range.is_empty() {
            return false;
        }
        self.remember(text, letter && !typed.contains(char::is_whitespace));
        text.replace_range(range.clone(), &typed);
        self.caret = range.start + typed.len();
        self.anchor = self.caret;
        self.seen.clone_from(text);
        true
    }

    /// A key pressed in the field: `None` when it isn't the field's (an arrow up on a field's first line, say), for
    /// the page to take.
    pub fn press(
        &mut self,
        text: &mut String,
        key: Key,
        control: bool,
        shift: bool,
        lines: bool,
        max: usize,
    ) -> Option<Pressed> {
        let mut pressed = Pressed::default();
        self.cut = false;
        let caret = self.caret.min(text.len());
        match key {
            Key::Left if !shift && !control && self.has_selection() => {
                self.place(text, self.selection().start, false);
            }
            Key::Right if !shift && !control && self.has_selection() => {
                self.place(text, self.selection().end, false);
            }
            Key::Left => {
                let to = if control {
                    previous_word(text, caret)
                } else {
                    previous_boundary(text, caret)
                };
                self.place(text, to, shift);
            }
            Key::Right => {
                let to = if control {
                    next_word(text, caret)
                } else {
                    next_boundary(text, caret)
                };
                self.place(text, to, shift);
            }
            Key::Home => {
                let to = if control || !lines {
                    0
                } else {
                    line_start(text, caret)
                };
                self.place(text, to, shift);
            }
            Key::End => {
                let to = if control || !lines {
                    text.len()
                } else {
                    line_end(text, caret)
                };
                self.place(text, to, shift);
            }
            Key::Up | Key::Down if !lines => return None,
            Key::Up => {
                let start = line_start(text, caret);
                if start == 0 {
                    return None;
                }
                let column = text[start..caret].chars().count();
                let above = line_start(text, start - 1);
                self.place(text, nth_char(text, above, start - 1, column), shift);
            }
            Key::Down => {
                let end = line_end(text, caret);
                if end == text.len() {
                    return None;
                }
                let column = text[line_start(text, caret)..caret].chars().count();
                let below = end + 1;
                self.place(
                    text,
                    nth_char(text, below, line_end(text, below), column),
                    shift,
                );
            }
            Key::Back | Key::Delete if self.has_selection() => {
                if key == Key::Delete && shift && !control {
                    pressed.copy = Some(text[self.selection()].to_owned());
                }
                pressed.changed = self.remove(text, self.selection());
            }
            Key::Back => {
                let from = if control {
                    previous_word(text, caret)
                } else {
                    previous_boundary(text, caret)
                };
                pressed.changed = self.remove(text, from..caret);
            }
            Key::Delete => {
                let to = if control {
                    next_word(text, caret)
                } else {
                    next_boundary(text, caret)
                };
                pressed.changed = self.remove(text, caret..to);
            }
            Key::All => {
                self.anchor = 0;
                self.caret = text.len();
                self.typing = false;
            }
            Key::Copy => {
                pressed.copy = self
                    .has_selection()
                    .then(|| text[self.selection()].to_owned());
            }
            Key::Cut => {
                if self.has_selection() {
                    pressed.copy = Some(text[self.selection()].to_owned());
                    pressed.changed = self.remove(text, self.selection());
                }
            }
            // Nothing to paste (a picture copied, the clipboard busy): what is selected stays.
            Key::Paste(words) => {
                pressed.changed = !words.is_empty() && self.insert(text, &words, lines, max, false);
            }
            Key::Undo => {
                if let Some((before, at)) = self.undo.pop() {
                    self.redo
                        .push((std::mem::replace(text, before), self.caret));
                    self.restore(text, at);
                    pressed.changed = true;
                }
            }
            Key::Redo => {
                if let Some((after, at)) = self.redo.pop() {
                    self.undo.push((std::mem::replace(text, after), self.caret));
                    self.restore(text, at);
                    pressed.changed = true;
                }
            }
        }
        self.seen.clone_from(text);
        Some(pressed)
    }

    fn remove(&mut self, text: &mut String, range: Range<usize>) -> bool {
        if range.is_empty() {
            return false;
        }
        self.remember(text, false);
        text.replace_range(range.clone(), "");
        self.caret = range.start;
        self.anchor = range.start;
        true
    }

    /// The words before a change, for Ctrl+Z.
    fn remember(&mut self, text: &str, letter: bool) {
        if !(letter && self.typing) {
            self.undo.push((text.to_owned(), self.caret));
            if self.undo.len() > UNDO_DEPTH {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.typing = letter;
    }

    fn restore(&mut self, text: &str, at: usize) {
        self.caret = snap(text, at.min(text.len()));
        self.anchor = self.caret;
        self.typing = false;
        self.seen = text.to_owned();
    }
}

/// Typed or pasted words as a field takes them: without control characters, and on one line unless `lines`.
fn clean(typed: &str, lines: bool) -> String {
    let typed = typed.replace("\r\n", "\n").replace('\r', "\n");
    typed
        .chars()
        .filter_map(|c| match c {
            '\n' if lines => Some('\n'),
            '\n' | '\t' | '\u{2028}' | '\u{2029}' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |n| n + 1)
}

fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |n| at + n)
}

/// The place `column` characters into the line `start..end`, or its end.
fn nth_char(text: &str, start: usize, end: usize, column: usize) -> usize {
    text[start..end]
        .char_indices()
        .nth(column)
        .map_or(end, |(at, _)| start + at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(text: &str) -> (Caret, String) {
        let mut caret = Caret::default();
        caret.sync(text, "f");
        (caret, text.to_owned())
    }

    fn press(
        caret: &mut Caret,
        text: &mut String,
        key: Key,
        control: bool,
        shift: bool,
    ) -> Pressed {
        caret.press(text, key, control, shift, true, 1000).unwrap()
    }

    #[test]
    fn select_all_then_typing_replaces_everything() {
        let (mut caret, mut text) = field("old words");
        press(&mut caret, &mut text, Key::All, true, false);
        assert!(caret.insert(&mut text, "n", false, 200, true));
        assert_eq!(text, "n");
        assert_eq!(caret.caret, 1);
    }

    #[test]
    fn copy_and_cut_take_the_selection() {
        let (mut caret, mut text) = field("hello world");
        press(&mut caret, &mut text, Key::Left, true, true);
        assert_eq!(
            press(&mut caret, &mut text, Key::Copy, true, false)
                .copy
                .as_deref(),
            Some("world")
        );
        let cut = press(&mut caret, &mut text, Key::Cut, true, false);
        assert_eq!(cut.copy.as_deref(), Some("world"));
        assert_eq!(text, "hello ");
        // Nothing selected: nothing copied.
        assert_eq!(
            press(&mut caret, &mut text, Key::Copy, true, false).copy,
            None
        );
    }

    #[test]
    fn words_that_do_not_fit_are_told() {
        let (mut caret, mut text) = field("abc");
        assert!(caret.insert(&mut text, "дё", false, 5, false));
        assert!(!caret.cut);
        assert!(!caret.insert(&mut text, "f", false, 5, true));
        assert!(caret.cut);
        press(&mut caret, &mut text, Key::Back, false, false);
        assert!(!caret.cut);
        // The start of what is pasted stays.
        assert!(caret.insert(&mut text, "xyz", false, 5, false));
        assert!(caret.cut);
        assert_eq!(text, "abcдx");
    }

    #[test]
    fn typing_goes_in_at_the_caret() {
        let (mut caret, mut text) = field("ac");
        press(&mut caret, &mut text, Key::Left, false, false);
        caret.insert(&mut text, "б", false, 200, true);
        assert_eq!(text, "aбc");
        press(&mut caret, &mut text, Key::Home, false, false);
        press(&mut caret, &mut text, Key::Delete, false, false);
        assert_eq!(text, "бc");
    }

    #[test]
    fn paste_keeps_lines_only_in_a_note() {
        let (mut caret, mut text) = field("");
        caret.insert(&mut text, "one\r\ntwo", false, 200, false);
        assert_eq!(text, "one two");
        let (mut caret, mut text) = field("");
        caret.insert(&mut text, "one\r\ntwo", true, 200, false);
        assert_eq!(text, "one\ntwo");
    }

    #[test]
    fn the_limit_holds_for_what_is_pasted() {
        let (mut caret, mut text) = field("abc");
        assert!(caret.insert(&mut text, "defg", false, 5, false));
        assert_eq!(text, "abcde");
        assert!(!caret.insert(&mut text, "x", false, 5, true));
    }

    #[test]
    fn undo_and_redo_go_back_and_forth() {
        let (mut caret, mut text) = field("");
        for c in ["a", "b", "c"] {
            caret.insert(&mut text, c, false, 200, true);
        }
        caret.insert(&mut text, " pasted", false, 200, false);
        press(&mut caret, &mut text, Key::Undo, true, false);
        assert_eq!(text, "abc");
        // Letters typed in a row go back together.
        press(&mut caret, &mut text, Key::Undo, true, false);
        assert_eq!(text, "");
        press(&mut caret, &mut text, Key::Redo, true, false);
        assert_eq!(text, "abc");
    }

    #[test]
    fn ctrl_backspace_takes_a_word() {
        let (mut caret, mut text) = field("two words");
        press(&mut caret, &mut text, Key::Back, true, false);
        assert_eq!(text, "two ");
    }

    #[test]
    fn home_end_and_arrows_go_by_lines_in_a_note() {
        let (mut caret, mut text) = field("first\nsecond");
        press(&mut caret, &mut text, Key::Home, false, false);
        assert_eq!(caret.caret, 6);
        assert!(
            caret
                .press(&mut text, Key::Up, false, false, false, 1000)
                .is_none()
        );
        press(&mut caret, &mut text, Key::Up, false, false);
        assert_eq!(caret.caret, 0);
        press(&mut caret, &mut text, Key::End, false, true);
        assert_eq!(&text[caret.selection()], "first");
        // Down keeps the column: "secon|d".
        press(&mut caret, &mut text, Key::Down, false, false);
        assert_eq!(caret.caret, 11);
        assert!(
            caret
                .press(&mut text, Key::Down, false, false, true, 1000)
                .is_none()
        );
    }

    #[test]
    fn words_the_page_puts_there_start_afresh() {
        let (mut caret, mut text) = field("abc");
        press(&mut caret, &mut text, Key::Home, false, false);
        text = "a new title".to_owned();
        assert_eq!(caret.shown(&text), (text.len(), text.len()));
        caret.sync(&text, "f");
        assert_eq!(caret.caret, text.len());
        // Another field with the same (empty) words starts afresh too.
        let mut empty = String::new();
        caret.sync(&empty, "f");
        caret.insert(&mut empty, "x", false, 10, true);
        caret.sync(&empty, "g");
        assert!(
            caret
                .press(&mut empty, Key::Undo, true, false, false, 10)
                .is_some_and(|p| !p.changed)
        );
    }
}
