// SPDX-License-Identifier: GPL-3.0-or-later

//! Typing in a note as in a word processor: what is typed looks as what is beside it, Enter goes on a list, and what
//! is bold or a heading is never seen as its signs. `note.rs` reads and writes it; `win/note_view.rs` shows it.

use std::ops::Range;

use crate::edit::{next_boundary, next_word, previous_boundary, previous_word, snap};
use crate::note::{CODE, Kind, Look, Note, Para, THING, closed, safe};

/// The most characters the hub keeps of a note.
pub const MOST: usize = 60_000;
/// How many changes Ctrl+Z goes back through.
const UNDO: usize = 60;

/// Words on their way in, and how they look: with `paras`, lines of their own.
pub struct Piece {
    note: Note,
    plain: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Table {
    Row,
    Column,
    DropRow,
    DropColumn,
    Drop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteEdit {
    pub note: Note,
    pub caret: usize,
    pub anchor: usize,
    /// How the next letter looks, chosen with nothing selected.
    next: Option<u8>,
    undo: Vec<(Note, usize)>,
    redo: Vec<(Note, usize)>,
    /// The last change was a letter typed: letters typed in a row are undone together.
    typing: bool,
    pub changed: bool,
}

/// `base` changed in two places at once, here (`mine`) and elsewhere (`theirs`): both changes in one note, line by
/// line. Where they changed the same lines both versions stand, mine first, and the second value is true.
pub fn meet(base: &str, mine: &str, theirs: &str) -> (String, bool) {
    fn same<'a>(
        a: impl Iterator<Item = &'a &'a str>,
        b: impl Iterator<Item = &'a &'a str>,
    ) -> usize {
        a.zip(b).take_while(|(a, b)| a == b).count()
    }
    if mine == base || mine == theirs {
        return (theirs.to_owned(), false);
    }
    if theirs == base {
        return (mine.to_owned(), false);
    }
    let [base, mine, theirs]: [Vec<&str>; 3] =
        [base, mine, theirs].map(|text| text.split('\n').collect());
    // The lines of `base` each changed: from, to.
    let span = |new: &[&str]| {
        let start = same(base.iter(), new.iter());
        let end = same(base[start..].iter().rev(), new[start..].iter().rev());
        (start, base.len() - end)
    };
    let (m, t) = (span(&mine), span(&theirs));
    // What stands in a version in place of `base`'s lines from `a` to `b`.
    fn part<'a>(new: &[&'a str], a: usize, left: usize) -> Vec<&'a str> {
        new[a..new.len() - left].to_vec()
    }
    let left = |b: usize| base.len() - b;
    let mut out: Vec<&str> = Vec::new();
    let mut both = false;
    if m.1 < t.0 || t.1 < m.0 {
        let (first, one, second, two) = if m.1 < t.0 {
            (m, &mine, t, &theirs)
        } else {
            (t, &theirs, m, &mine)
        };
        out.extend(&base[..first.0]);
        out.extend(part(one, first.0, left(first.1)));
        out.extend(&base[first.1..second.0]);
        out.extend(part(two, second.0, left(second.1)));
        out.extend(&base[second.1..]);
    } else {
        let (a, b) = (m.0.min(t.0), m.1.max(t.1));
        out.extend(&base[..a]);
        let here = part(&mine, a, left(b));
        let there = part(&theirs, a, left(b));
        // One of them only went on from the other.
        if here.starts_with(&there) {
            out.extend(here);
        } else if there.starts_with(&here) {
            out.extend(there);
        } else {
            out.extend(here);
            out.extend(there);
            both = true;
        }
        out.extend(&base[b..]);
    }
    (out.join("\n"), both)
}

fn chars(text: &str) -> usize {
    text.chars().count()
}

impl NoteEdit {
    pub fn new(note: &str) -> Self {
        let mut edit = Self {
            note: Note::read(note),
            caret: 0,
            anchor: 0,
            next: None,
            undo: Vec::new(),
            redo: Vec::new(),
            typing: false,
            changed: false,
        };
        edit.room_after();
        edit.caret = edit.note.text.len();
        edit.anchor = edit.caret;
        edit
    }

    /// The note as it is kept, without the empty lines at its end.
    pub fn write(&self) -> String {
        let text = self.note.write();
        let end = text.rfind(|c: char| !c.is_whitespace()).map_or(0, |at| {
            at + text[at..].chars().next().map_or(0, char::len_utf8)
        });
        let tail = &text[end..];
        // The space after an empty item's sign stays: without it the sign is only a dash.
        let same = tail.find('\n').unwrap_or(tail.len());
        let line = text[..end].rfind('\n').map_or(0, |n| n + 1);
        let item = matches!(
            text[line..end].trim_start(),
            "-" | "- [ ]" | "- [x]" | "#" | "##" | "###"
        ) || text[line..end].trim_start().ends_with('.')
            && text[line..end]
                .trim_start()
                .trim_end_matches('.')
                .chars()
                .all(|c| c.is_ascii_digit());
        text[..if item { end + same } else { end }].to_owned()
    }

    /// Which line `at` is on.
    pub fn line_of(&self, at: usize) -> usize {
        self.note.text[..at.min(self.note.text.len())]
            .matches('\n')
            .count()
    }

    fn range(&self, line: usize) -> Range<usize> {
        self.note
            .lines()
            .get(line)
            .cloned()
            .unwrap_or(self.note.text.len()..self.note.text.len())
    }

    fn kind(&self, line: usize) -> &Kind {
        self.note.paras.get(line).map_or(&Kind::Plain, |p| &p.kind)
    }

    pub fn selection(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    /// The lines the selection is on.
    fn chosen(&self) -> Range<usize> {
        let at = self.selection();
        self.line_of(at.start)..self.line_of(at.end) + 1
    }

    /// `note` put in place of the words here, the caret staying by the words it is at.
    pub fn replace(&mut self, note: &str) {
        let old = std::mem::take(&mut self.note.text);
        let caret = self.caret.min(old.len());
        *self = Self::new(note);
        self.changed = false;
        let new = &self.note.text;
        let before = old
            .bytes()
            .zip(new.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let at = if caret <= before {
            caret
        } else {
            new.len().saturating_sub(old.len() - caret)
        };
        self.place(at, false);
    }

    pub fn place(&mut self, at: usize, extend: bool) {
        self.caret = snap(&self.note.text, at.min(self.note.text.len()));
        if !extend {
            self.anchor = self.caret;
        }
        self.typing = false;
        self.next = None;
    }

    fn remember(&mut self, letter: bool) {
        if !(letter && self.typing) {
            self.undo.push((self.note.clone(), self.caret));
            if self.undo.len() > UNDO {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.typing = letter;
        self.changed = true;
    }

    fn back(&mut self, again: bool) -> bool {
        let from = if again {
            &mut self.redo
        } else {
            &mut self.undo
        };
        let Some((note, caret)) = from.pop() else {
            return false;
        };
        let now = (std::mem::replace(&mut self.note, note), self.caret);
        if again {
            self.undo.push(now);
        } else {
            self.redo.push(now);
        }
        self.changed = true;
        self.place(caret, false);
        true
    }

    pub fn undo(&mut self) -> bool {
        self.back(false)
    }

    pub fn redo(&mut self) -> bool {
        self.back(true)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Whether it may be near the most the hub keeps.
    fn near(&self) -> bool {
        self.note.text.len() + self.note.paras.len() * 80 > MOST
    }

    /// Too long for the hub: the change is taken back.
    fn fits(&mut self) -> bool {
        let long = self.near() && chars(&self.note.write()) > MOST;
        if long {
            self.back(false);
            self.redo.pop();
        }
        !long
    }

    // The words themselves.

    /// The lines of the table `line` is in.
    fn table(&self, line: usize) -> Option<(Range<usize>, usize)> {
        let Kind::Cell(row, column, wide) = *self.kind(line) else {
            return None;
        };
        let first = line.checked_sub(row * wide + column)?;
        let rest = self.note.paras[first + 1..]
            .iter()
            .take_while(|p| matches!(p.kind, Kind::Cell(r, c, _) if (r, c) != (0, 0)))
            .count();
        Some((first..first + 1 + rest, wide))
    }

    fn look_at(&self, at: usize) -> Look {
        let n = chars(&self.note.text[..at]);
        self.note.looks.get(n).copied().unwrap_or_default()
    }

    /// How what is typed at the caret looks.
    fn typed_look(&self) -> Look {
        let at = self.selection().start;
        let text = &self.note.text;
        let before = previous_boundary(text, at);
        let first = at == 0 || text[..at].ends_with('\n');
        let beside = if first { at } else { before };
        let last = at >= text.len() || text[at..].starts_with('\n');
        let mut look = if first && last {
            Look::default()
        } else {
            self.look_at(beside)
        };
        // An address goes on only inside its own words.
        if first || last || self.look_at(at).link != look.link {
            look.link = 0;
        }
        if let Some(next) = self.next {
            look.marks = next;
        }
        if matches!(self.kind(self.line_of(at)), Kind::Code(..)) {
            look = Look::default();
        }
        look
    }

    /// The marks on what is selected, or on what would be typed now.
    pub fn marks(&self) -> u8 {
        let range = self.selection();
        if range.is_empty() {
            return self.typed_look().marks;
        }
        let from = chars(&self.note.text[..range.start]);
        self.note.text[range]
            .chars()
            .zip(&self.note.looks[from..])
            .filter(|(c, _)| !c.is_whitespace() && *c != THING)
            .map(|(_, look)| look.marks)
            .reduce(|a, b| a & b)
            .unwrap_or(0)
    }

    /// What the line the caret is on is.
    pub fn here(&self) -> &Kind {
        self.kind(self.line_of(self.caret))
    }

    /// `range` out, `words` in its place as lines like the one they go in. No lines are joined or left behind
    /// half a table: that is for those who call it.
    fn swap(&mut self, range: Range<usize>, words: &str, looks: &[Look]) {
        let (from, to) = (self.line_of(range.start), self.line_of(range.end));
        let at = self.range(from).start;
        let empty = at == range.start && from < to;
        let n = chars(&self.note.text[..range.start]);
        let gone = chars(&self.note.text[range.clone()]);
        self.note.looks.splice(n..n + gone, looks.iter().copied());
        self.note.text.replace_range(range, words);
        if empty && !self.note.paras[to].kind.cell() {
            self.note.paras.swap(from, to);
        }
        self.note.paras.drain(from + 1..=to);
        let mut next = self.note.paras[from].clone();
        next.kind = match next.kind {
            Kind::Check(_) => Kind::Check(false),
            Kind::Number(n, _) => Kind::Number(n, false),
            Kind::Code(language, _) => Kind::Code(language, false),
            Kind::Heading(_) | Kind::Rule | Kind::Picture(..) | Kind::File(..) => Kind::Plain,
            kind => kind,
        };
        let more = words.matches('\n').count();
        let lines = std::iter::repeat_n(next, more);
        self.note.paras.splice(from + 1..from + 1, lines);
    }

    /// What is selected, out. Within a table its cells are emptied; a table partly selected goes whole.
    fn cut_out(&mut self, range: Range<usize>) {
        let (from, to) = (self.line_of(range.start), self.line_of(range.end));
        if from == to {
            self.caret = range.start;
            self.swap(range, "", &[]);
        } else {
            let (a, b) = (self.table(from), self.table(to));
            if a.is_some() && a == b {
                for line in (from..=to).rev() {
                    let own = self.range(line);
                    let cut = own.start.max(range.start)..own.end.min(range.end);
                    self.swap(cut, "", &[]);
                }
                self.caret = range.start;
            } else {
                let start = a.map_or(range.start, |(t, _)| self.range(t.start).start);
                let end = b.map_or(range.end, |(t, _)| self.range(t.end - 1).end);
                self.swap(start..end, "", &[]);
                let line = self.line_of(start);
                if self.note.paras[line].kind.cell() {
                    self.note.paras[line] = Para::new(Kind::Plain);
                }
                self.caret = start;
            }
        }
        self.anchor = self.caret;
        self.settle();
    }

    /// What follows from what each line is: numbers in turn, no step in a list skipped, things whole.
    fn settle(&mut self) {
        let mut levels: Vec<Kind> = Vec::new();
        let mut code = false;
        let mut stray = false;
        for (para, words) in self.note.paras.iter_mut().zip(self.note.text.split('\n')) {
            let whole = words.len() == THING.len_utf8() && words.starts_with(THING);
            if para.kind.thing() != whole || (!whole && words.contains(THING)) {
                stray = true;
            }
            if let Kind::Code(_, start) = &mut para.kind {
                *start |= !code;
                code = true;
            } else {
                code = false;
            }
            if !para.kind.list() {
                para.depth = 0;
                levels.clear();
                continue;
            }
            para.depth = para.depth.min(levels.len().min(200) as u8);
            let depth = usize::from(para.depth);
            levels.truncate(depth + 1);
            if let Kind::Number(n, start) = &mut para.kind
                && !*start
            {
                match levels.get(depth) {
                    Some(Kind::Number(last, _)) => *n = last.saturating_add(1),
                    _ => (*n, *start) = (1, true),
                }
            }
            levels.truncate(depth);
            levels.push(para.kind.clone());
        }
        if stray {
            self.strays();
        }
        // Two tables with nothing between them would read as one.
        for line in (1..self.note.paras.len()).rev() {
            if matches!(self.kind(line), Kind::Cell(0, 0, _)) && self.kind(line - 1).cell() {
                let at = self.range(line).start;
                self.add_line(line, Para::new(Kind::Plain), "");
                for end in [&mut self.caret, &mut self.anchor] {
                    if *end >= at {
                        *end += 1;
                    }
                }
            }
        }
        self.room_after();
    }

    /// A thing whose line has words now is no thing, and its sign goes out of the words.
    fn strays(&mut self) {
        for line in 0..self.note.paras.len() {
            let range = self.range(line);
            let words = &self.note.text[range.clone()];
            let whole = words.len() == THING.len_utf8() && words.starts_with(THING);
            if self.note.paras[line].kind.thing() {
                if whole {
                    continue;
                }
                self.note.paras[line] = Para::new(Kind::Plain);
            }
            while let Some(at) = self.note.text[self.range(line)].find(THING) {
                let at = range.start + at;
                let size = THING.len_utf8();
                self.swap(at..at + size, "", &[]);
                for end in [&mut self.caret, &mut self.anchor] {
                    if *end > at {
                        *end = at.max(*end - size);
                    }
                }
            }
        }
    }

    /// A line to type on after a thing, a table or code at the end.
    fn room_after(&mut self) {
        let last = self.note.paras.last();
        if last.is_some_and(|p| p.kind.thing() || p.kind.cell() || matches!(p.kind, Kind::Code(..)))
        {
            self.add_line(self.note.paras.len(), Para::new(Kind::Plain), "");
        }
    }

    /// A line of its own, before the one that is `line` now.
    fn add_line(&mut self, line: usize, para: Para, words: &str) {
        let looks = vec![Look::default(); chars(words) + 1];
        if line >= self.note.paras.len() {
            self.note.text.push('\n');
            self.note.text.push_str(words);
            self.note.looks.extend(looks);
            self.note.paras.push(para);
            return;
        }
        let at = self.range(line).start;
        let n = chars(&self.note.text[..at]);
        self.note.text.insert_str(at, &format!("{words}\n"));
        self.note.looks.splice(n..n, looks);
        self.note.paras.insert(line, para);
    }

    /// A line taken out, whatever it is.
    fn drop_line(&mut self, line: usize) {
        if self.note.paras.len() <= 1 {
            self.note = Note::read("");
            return;
        }
        let range = self.range(line);
        let range = if line + 1 < self.note.paras.len() {
            range.start..range.end + 1
        } else {
            range.start - 1..range.end
        };
        let n = chars(&self.note.text[..range.start]);
        let gone = chars(&self.note.text[range.clone()]);
        self.note.looks.drain(n..n + gone);
        self.note.text.replace_range(range, "");
        self.note.paras.remove(line);
    }

    /// The selection out and the caret where words can go: off a thing's line, onto one of its own beside it.
    fn clear_way(&mut self) {
        if self.caret != self.anchor {
            self.cut_out(self.selection());
        }
        let line = self.line_of(self.caret);
        if self.kind(line).thing() {
            let after = usize::from(self.caret > self.range(line).start);
            self.add_line(line + after, Para::new(Kind::Plain), "");
            self.caret = self.range(line + after).start;
            self.anchor = self.caret;
        }
    }

    // Keys.

    /// A letter typed, or words without a line of their own.
    pub fn typed(&mut self, words: &str) -> bool {
        let letter = !words.contains(char::is_whitespace);
        let look = self.typed_look();
        self.remember(letter && !self.near());
        self.clear_way();
        let words: String = words
            .chars()
            .filter(|c| !c.is_control() && *c != THING)
            .collect();
        let looks = vec![look; chars(&words)];
        let at = self.caret;
        self.swap(at..at, &words, &looks);
        self.caret = at + words.len();
        self.anchor = self.caret;
        let fits = self.fits();
        if fits {
            self.signs(&words);
        }
        fits
    }

    /// "# ", "- " and the like at a line's start make it what they say, and a closed **word** becomes bold.
    fn signs(&mut self, typed: &str) {
        let line = self.line_of(self.caret);
        let start = self.range(line).start;
        let before = self.note.text[start..self.caret].to_owned();
        let kind = self.kind(line).clone();
        if typed == " " {
            let sign = before.trim_end();
            let number = sign
                .strip_suffix('.')
                .filter(|n| n.len() < 10)
                .and_then(|n| n.parse().ok());
            let made = match (sign, &kind) {
                ("[]" | "[ ]", Kind::Plain | Kind::Bullet) => Kind::Check(false),
                ("[x]", Kind::Plain | Kind::Bullet) => Kind::Check(true),
                (_, kind) if *kind != Kind::Plain => return,
                ("#", _) => Kind::Heading(1),
                ("##", _) => Kind::Heading(2),
                ("###", _) => Kind::Heading(3),
                ("-" | "*", _) => Kind::Bullet,
                (">", _) => Kind::Quote,
                _ => match number {
                    Some(n) => Kind::Number(n, true),
                    None => return,
                },
            };
            self.remember(false);
            self.swap(start..self.caret, "", &[]);
            self.note.paras[line].kind = made;
            self.place(start, false);
            self.settle();
            return;
        }
        if !matches!(typed, "*" | "~" | "=" | "`") || matches!(kind, Kind::Code(..)) {
            return;
        }
        // From where nothing is formatted yet.
        let n = chars(&self.note.text[..start]);
        let looks = &self.note.looks[n..n + chars(&before)];
        let skip = looks
            .iter()
            .rposition(|look| *look != Look::default())
            .map_or(0, |at| at + 1);
        let from = start
            + before
                .char_indices()
                .nth(skip)
                .map_or(before.len(), |(at, _)| at);
        if let Some((words, marks)) = closed(&self.note.text[from..self.caret]) {
            self.remember(false);
            let looks: Vec<Look> = marks
                .into_iter()
                .map(|marks| Look { marks, link: 0 })
                .collect();
            self.swap(from..self.caret, &words, &looks);
            self.place(from + words.len(), false);
            self.next = Some(0);
        }
    }

    pub fn enter(&mut self) -> bool {
        self.remember(false);
        self.clear_way();
        let line = self.line_of(self.caret);
        let range = self.range(line);
        let words = self.note.text[range.clone()].to_owned();
        let kind = self.kind(line).clone();
        let depth = self.note.paras[line].depth;
        if let Some((table, wide)) = self.table(line) {
            // Down the column; past the last row, out of the table.
            let below = line + wide;
            let to = if below < table.end { below } else { table.end };
            self.place(self.range(to).end, false);
            return true;
        }
        if words.is_empty() && (kind.list() || kind == Kind::Quote) {
            if depth > 0 {
                self.note.paras[line].depth -= 1;
            } else {
                self.note.paras[line] = Para::new(Kind::Plain);
            }
            self.settle();
            return true;
        }
        if kind == Kind::Plain && words == "---" {
            self.swap(range, &THING.to_string(), &[Look::default()]);
            self.note.paras[line].kind = Kind::Rule;
            self.add_line(line + 1, Para::new(Kind::Plain), "");
            self.place(self.range(line + 1).start, false);
            return true;
        }
        if kind == Kind::Plain
            && let Some(language) = words.strip_prefix("```")
            && !language.contains(|c: char| !c.is_ascii_alphanumeric())
        {
            self.note.paras[line].kind = Kind::Code(language.to_owned(), true);
            self.swap(range.clone(), "", &[]);
            self.place(range.start, false);
            self.settle();
            return true;
        }
        // An empty line at the end of code leaves it.
        if matches!(kind, Kind::Code(_, false))
            && words.is_empty()
            && !matches!(self.kind(line + 1), Kind::Code(_, false))
        {
            self.note.paras[line] = Para::new(Kind::Plain);
            self.settle();
            return true;
        }
        let at = self.caret;
        if at == range.start && !words.is_empty() {
            // Room above: the line itself stays what it is.
            let above = match &kind {
                Kind::Heading(_) => Para::new(Kind::Plain),
                _ => self.note.paras[line].clone(),
            };
            if let Kind::Number(_, start) = &mut self.note.paras[line].kind {
                *start = false;
            }
            if let Kind::Code(_, start) = &mut self.note.paras[line].kind {
                *start = false;
            }
            self.add_line(line, above, "");
        } else {
            self.swap(at..at, "\n", &[Look::default()]);
        }
        self.caret = at + 1;
        self.anchor = self.caret;
        self.settle();
        self.fits()
    }

    /// Backspace (`before`) or Delete.
    pub fn erase(&mut self, before: bool, by_word: bool) -> bool {
        if self.caret != self.anchor {
            self.remember(false);
            self.cut_out(self.selection());
            return true;
        }
        let text = &self.note.text;
        let at = self.caret;
        let line = self.line_of(at);
        let range = self.range(line);
        if before && at == range.start {
            let para = self.note.paras[line].clone();
            // The start of a list's line or a heading: first it becomes plain.
            if para.kind.list() || matches!(para.kind, Kind::Heading(_) | Kind::Quote) {
                self.remember(false);
                if para.depth > 0 {
                    self.note.paras[line].depth -= 1;
                } else {
                    self.note.paras[line] = Para::new(Kind::Plain);
                }
                self.settle();
                return true;
            }
            if line == 0 || para.kind.cell() {
                return false;
            }
            return self.join(line, line - 1);
        }
        if !before && at == range.end {
            if line + 1 >= self.note.paras.len() || self.note.paras[line].kind.cell() {
                return false;
            }
            return self.join(line, line + 1);
        }
        let to = match (before, by_word) {
            (true, false) => previous_boundary(text, at),
            (true, true) => previous_word(text, at),
            (false, false) => next_boundary(text, at),
            (false, true) => next_word(text, at),
        };
        let to = to.clamp(range.start, range.end);
        self.remember(false);
        self.cut_out(at.min(to)..at.max(to));
        true
    }

    /// The line at the caret and the one beside it made one; a thing beside goes, a table is only entered.
    fn join(&mut self, line: usize, other: usize) -> bool {
        let words = self.range(line);
        if self.kind(other).cell() {
            let to = self.range(other);
            self.place(if other < line { to.end } else { to.start }, false);
            return true;
        }
        self.remember(false);
        if self.kind(other).thing() || (self.kind(line).thing() && self.range(other).is_empty()) {
            self.drop_line(other);
            if other < line {
                self.caret = self.range(line - 1).start;
            }
        } else if self.kind(line).thing() {
            self.place(
                if other < line {
                    self.range(other).end
                } else {
                    self.range(other).start
                },
                false,
            );
            return true;
        } else {
            let at = if other < line {
                words.start - 1
            } else {
                words.end
            };
            self.swap(at..at + 1, "", &[]);
            self.caret = at;
            // The numbers under it are its list's again.
            let line = line.min(other);
            if matches!(self.kind(line), Kind::Number(..))
                && let Some(Para {
                    kind: Kind::Number(1, start),
                    ..
                }) = self.note.paras.get_mut(line + 1)
            {
                *start = false;
            }
        }
        self.anchor = self.caret;
        self.settle();
        true
    }

    /// Left and Right (`right`), a word at a time with `by_word`.
    pub fn step(&mut self, right: bool, by_word: bool, extend: bool) {
        let range = self.selection();
        if !extend && !by_word && !range.is_empty() {
            self.place(if right { range.end } else { range.start }, false);
            return;
        }
        let text = &self.note.text;
        let to = match (right, by_word) {
            (true, false) => next_boundary(text, self.caret),
            (true, true) => next_word(text, self.caret),
            (false, false) => previous_boundary(text, self.caret),
            (false, true) => previous_word(text, self.caret),
        };
        self.place(to, extend);
    }

    pub fn home(&mut self, all: bool, extend: bool) {
        let start = self.range(self.line_of(self.caret)).start;
        self.place(if all { 0 } else { start }, extend);
    }

    pub fn end(&mut self, all: bool, extend: bool) {
        let end = self.range(self.line_of(self.caret)).end;
        self.place(if all { self.note.text.len() } else { end }, extend);
    }

    pub fn all(&mut self) {
        self.anchor = 0;
        self.caret = self.note.text.len();
        self.typing = false;
    }

    /// The word at `at`, or its whole line.
    pub fn choose(&mut self, at: usize, whole: bool) {
        let range = self.range(self.line_of(at));
        if whole {
            self.anchor = range.start;
            self.caret = range.end;
            return;
        }
        let text = &self.note.text;
        let inside = |c: char| c.is_alphanumeric() || c == '_';
        let start = text[range.start..at]
            .rfind(|c| !inside(c))
            .map_or(range.start, |n| {
                let n = range.start + n;
                n + text[n..].chars().next().map_or(0, char::len_utf8)
            });
        let end = text[at..range.end]
            .find(|c| !inside(c))
            .map_or(range.end, |n| at + n);
        self.anchor = start;
        self.caret = end;
    }

    /// Tab: deeper in a list, the next cell of a table. Whether it was the note's to take.
    pub fn tab(&mut self, back: bool) -> bool {
        let line = self.line_of(self.caret);
        if let Some((table, _)) = self.table(line) {
            if !back && line + 1 == table.end {
                self.change_table(Table::Row);
            }
            let to = if back {
                line.max(table.start + 1) - 1
            } else {
                line + 1
            };
            let cell = self.range(to);
            self.anchor = cell.start;
            self.caret = cell.end;
            return true;
        }
        let lines: Vec<usize> = self
            .chosen()
            .filter(|line| self.kind(*line).list())
            .collect();
        if lines.is_empty() {
            return false;
        }
        self.remember(false);
        for line in lines {
            let depth = &mut self.note.paras[line].depth;
            *depth = if back {
                depth.saturating_sub(1)
            } else {
                depth.saturating_add(1)
            };
            if let Kind::Number(_, start) = &mut self.note.paras[line].kind {
                *start = false;
            }
        }
        self.settle();
        true
    }

    // What the tools do.

    /// Turns a mark on for what is selected, or off where all of it has it; with nothing selected, for what is
    /// typed next.
    pub fn mark(&mut self, mark: u8) {
        let on = self.marks() & mark == 0;
        let set = |marks: u8| match (on, mark) {
            (true, CODE) => CODE,
            (true, _) => marks & !CODE | mark,
            (false, _) => marks & !mark,
        };
        let range = self.selection();
        if range.is_empty() {
            self.next = Some(set(self.typed_look().marks));
            return;
        }
        self.remember(false);
        let lines = self.chosen();
        let code: Vec<bool> = lines
            .clone()
            .map(|line| matches!(self.kind(line), Kind::Code(..)))
            .collect();
        let from = chars(&self.note.text[..range.start]);
        let mut line = 0;
        for (c, look) in self.note.text[range]
            .chars()
            .zip(&mut self.note.looks[from..])
        {
            if c == '\n' {
                line += 1;
            } else if c != THING && !code[line] {
                look.marks = set(look.marks);
            }
        }
    }

    /// The marks and addresses of what is selected, off.
    pub fn clear_marks(&mut self) {
        let range = self.selection();
        if range.is_empty() {
            self.next = Some(0);
            return;
        }
        self.remember(false);
        let from = chars(&self.note.text[..range.start]);
        let size = chars(&self.note.text[range]);
        self.note.looks[from..from + size].fill(Look::default());
    }

    /// Makes the lines selected `kind`, or plain again where they all are.
    pub fn make(&mut self, kind: &Kind) {
        let same = |own: &Kind| match (own, kind) {
            (Kind::Number(..), Kind::Number(..))
            | (Kind::Check(_), Kind::Check(_))
            | (Kind::Code(..), Kind::Code(..)) => true,
            _ => own == kind,
        };
        let lines: Vec<usize> = self
            .chosen()
            .filter(|line| !self.kind(*line).cell() && !self.kind(*line).thing())
            .collect();
        if lines.is_empty() {
            return;
        }
        self.remember(false);
        let off = lines.iter().all(|line| same(self.kind(*line)));
        for (i, line) in lines.iter().enumerate() {
            let depth = self.note.paras[*line].depth;
            let kind = match kind {
                _ if off => Kind::Plain,
                // On with the numbers above, else a list of its own.
                Kind::Number(..) => {
                    let above = line
                        .checked_sub(1)
                        .is_some_and(|l| matches!(self.kind(l), Kind::Number(..)));
                    Kind::Number(1, i == 0 && !above)
                }
                Kind::Code(language, _) => Kind::Code(language.clone(), i == 0),
                kind => kind.clone(),
            };
            self.note.paras[*line] = Para { kind, depth };
        }
        if matches!(kind, Kind::Code(..)) && !off {
            for line in lines {
                let range = self.range(line);
                let n = chars(&self.note.text[..range.start]);
                let size = chars(&self.note.text[range]);
                self.note.looks[n..n + size].fill(Look::default());
            }
        }
        self.settle();
    }

    /// A box ticked, or not any more.
    pub fn tick(&mut self, line: usize) {
        self.remember(false);
        if let Some(Para {
            kind: Kind::Check(done),
            ..
        }) = self.note.paras.get_mut(line)
        {
            *done = !*done;
        }
    }

    /// The address under the caret or what is selected.
    pub fn link_here(&self) -> Option<&str> {
        let look = self.look_at(self.selection().start);
        let link = usize::from(look.link).checked_sub(1)?;
        self.note.links.get(link).map(String::as_str)
    }

    /// `to` under what is selected (an address alone where nothing is); nothing, and it is taken off.
    pub fn set_link(&mut self, to: &str) -> bool {
        let to = to.trim();
        let whole = if to.is_empty() || to.contains("://") || to.starts_with("mailto:") {
            to.to_owned()
        } else if to.contains('@') && !to.contains('/') {
            format!("mailto:{to}")
        } else {
            format!("https://{to}")
        };
        if !whole.is_empty() && (!safe(&whole) || whole.contains(char::is_whitespace)) {
            return false;
        }
        let mut range = self.selection();
        let n = chars(&self.note.text[..range.start]);
        let old = self.look_at(range.start).link;
        if range.is_empty() && old != 0 {
            // All the words that have it.
            let line = self.range(self.line_of(range.start));
            let same = |look: &Look| look.link == old;
            let first = chars(&self.note.text[..line.start]);
            let size = chars(&self.note.text[line.clone()]);
            let looks = &self.note.looks[first..first + size];
            let before = looks[..n - first]
                .iter()
                .rev()
                .take_while(|l| same(l))
                .count();
            let after = looks[n - first..].iter().take_while(|l| same(l)).count();
            let byte = |n: usize| {
                self.note
                    .text
                    .char_indices()
                    .nth(n)
                    .map_or(self.note.text.len(), |(at, _)| at)
            };
            range = byte(n - before)..byte(n + after);
        }
        if range.is_empty() {
            return whole.is_empty() || self.typed(&whole);
        }
        self.remember(false);
        let link = if whole.is_empty() {
            0
        } else {
            self.note.link(&whole)
        };
        let from = chars(&self.note.text[..range.start]);
        for (c, look) in self.note.text[range]
            .chars()
            .zip(&mut self.note.looks[from..])
        {
            if c != '\n' && c != THING {
                look.link = link;
                if link != 0 {
                    look.marks &= !CODE;
                }
            }
        }
        true
    }

    /// A picture, a file or a line across, on a line of its own by the caret.
    pub fn insert(&mut self, kind: Kind) -> bool {
        self.remember(false);
        if self.caret != self.anchor {
            self.cut_out(self.selection());
        }
        let line = self.place_for_line();
        self.add_line(line, Para::new(kind), &THING.to_string());
        self.settle();
        if line + 1 >= self.note.paras.len() || self.note.paras[line + 1].kind.cell() {
            self.add_line(line + 1, Para::new(Kind::Plain), "");
        }
        self.caret = self.range(line + 1).start;
        self.anchor = self.caret;
        self.fits()
    }

    /// Where lines of their own go: in an empty line's place, else under the caret's line or its table.
    fn place_for_line(&mut self) -> usize {
        let line = self.line_of(self.caret);
        if let Some((table, _)) = self.table(line) {
            return table.end;
        }
        if self.range(line).is_empty() && *self.kind(line) == Kind::Plain {
            return line;
        }
        if self.caret == self.range(line).start && !self.kind(line).thing() {
            return line;
        }
        line + 1
    }

    pub fn insert_table(&mut self, rows: usize, wide: usize) -> bool {
        self.remember(false);
        let first = self.place_for_line();
        for i in 0..rows * wide {
            let cell = Kind::Cell(i / wide, i % wide, wide);
            self.add_line(first + i, Para::new(cell), "");
        }
        self.settle();
        self.place(self.range(first).start, false);
        self.fits()
    }

    pub fn change_table(&mut self, what: Table) {
        let line = self.line_of(self.caret);
        let Some((table, wide)) = self.table(line) else {
            return;
        };
        self.remember(false);
        let rows = table.len() / wide;
        let (row, column) = ((line - table.start) / wide, (line - table.start) % wide);
        let mut to = line;
        let mut now = wide;
        match what {
            Table::Row => {
                let at = table.start + (row + 1) * wide;
                for i in 0..wide {
                    self.add_line(at + i, Para::new(Kind::Cell(1, 0, wide)), "");
                }
                to = at + column;
            }
            Table::Column if wide < 12 => {
                for r in (0..rows).rev() {
                    let at = table.start + r * wide + column + 1;
                    self.add_line(at, Para::new(Kind::Cell(1, 0, wide)), "");
                }
                now += 1;
                to = table.start + row * now + column + 1;
            }
            Table::Column => {}
            Table::DropRow if rows > 1 => {
                for _ in 0..wide {
                    self.drop_line(table.start + row * wide);
                }
                to = table.start + row.min(rows - 2) * wide + column;
            }
            Table::DropColumn if wide > 1 => {
                for r in (0..rows).rev() {
                    self.drop_line(table.start + r * wide + column);
                }
                now -= 1;
                to = table.start + row * now + column.min(now - 1);
            }
            Table::DropRow | Table::DropColumn | Table::Drop => {
                for _ in table.clone() {
                    self.drop_line(table.start);
                }
                now = 0;
                to = table.start;
            }
        }
        if now > 0 {
            let count = match what {
                Table::Row => (rows + 1) * wide,
                Table::DropRow => (rows - 1) * wide,
                _ => rows * now,
            };
            for i in 0..count {
                self.note.paras[table.start + i].kind = Kind::Cell(i / now, i % now, now);
            }
        }
        self.settle();
        let to = to.min(self.note.paras.len() - 1);
        self.place(self.range(to).end, false);
        self.fits();
    }

    /// A picture's width in percent.
    pub fn resize(&mut self, line: usize, width: u8) {
        self.remember(false);
        if let Some(Para {
            kind: Kind::Picture(.., now),
            ..
        }) = self.note.paras.get_mut(line)
        {
            *now = width;
        }
    }

    /// A thing out of the note.
    pub fn take_out(&mut self, line: usize) {
        if !self.kind(line).thing() {
            return;
        }
        self.remember(false);
        self.drop_line(line);
        self.settle();
        self.place(self.range(line.min(self.note.paras.len() - 1)).start, false);
    }

    // The clipboard.

    /// What is selected: its words as others take them, and as this note does.
    pub fn copy(&self) -> Option<(String, Piece)> {
        let range = self.selection();
        if range.is_empty() {
            return None;
        }
        let lines = self.chosen();
        let from = chars(&self.note.text[..range.start]);
        let text = self.note.text[range.clone()].to_owned();
        let note = Note {
            looks: self.note.looks[from..from + chars(&text)].to_vec(),
            paras: self.note.paras[lines.clone()].to_vec(),
            links: self.note.links.clone(),
            text,
        };
        // Within one line, only its words.
        let plain = lines.len() == 1 && !note.paras[0].kind.thing();
        let mut words = String::new();
        for (i, (para, line)) in note.paras.iter().zip(note.text.split('\n')).enumerate() {
            if i > 0 {
                words.push_str("\r\n");
            }
            if !plain {
                words.push_str(&"  ".repeat(usize::from(para.depth)));
                match &para.kind {
                    Kind::Bullet => words.push_str("\u{2022} "),
                    Kind::Number(n, _) => words.push_str(&format!("{n}. ")),
                    Kind::Check(done) => {
                        words.push_str(if *done { "\u{2611} " } else { "\u{2610} " })
                    }
                    _ => {}
                }
            }
            words.push_str(match &para.kind {
                Kind::Picture(_, name, _) | Kind::File(_, name) => name,
                Kind::Rule => "---",
                _ => line,
            });
        }
        Some((words, Piece { note, plain }))
    }

    pub fn cut(&mut self) -> bool {
        if self.caret == self.anchor {
            return false;
        }
        self.remember(false);
        self.cut_out(self.selection());
        true
    }

    /// Words from elsewhere: as they are written, a list as a list.
    pub fn paste_words(&mut self, words: &str) -> bool {
        let words: String = words
            .replace("\r\n", "\n")
            .chars()
            .map(|c| if c == '\r' { '\n' } else { c })
            .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
            .filter(|c| *c != THING)
            .collect();
        if words.is_empty() {
            return false;
        }
        // An address on words makes them a link, as elsewhere.
        if self.caret != self.anchor
            && safe(words.trim())
            && !words.trim().contains(char::is_whitespace)
            && self.chosen().len() == 1
        {
            return self.set_link(&words);
        }
        let inside = matches!(self.here(), Kind::Code(..));
        let note = if inside {
            let lines = words.matches('\n').count() + 1;
            Note {
                looks: vec![Look::default(); chars(&words)],
                paras: vec![Para::new(Kind::Plain); lines],
                links: Vec::new(),
                text: words,
            }
        } else {
            Note::read(words.trim_end_matches('\n'))
        };
        let plain = inside || note.paras.iter().all(|p| p.kind == Kind::Plain);
        self.paste(&Piece { note, plain })
    }

    pub fn paste(&mut self, piece: &Piece) -> bool {
        self.remember(false);
        self.clear_way();
        let links: Vec<u16> = piece
            .note
            .links
            .iter()
            .map(|link| self.note.link(link))
            .collect();
        let line = self.line_of(self.caret);
        let code = matches!(self.kind(line), Kind::Code(..));
        let mut looks: Vec<Look> = piece
            .note
            .looks
            .iter()
            .map(|look| Look {
                marks: if code { 0 } else { look.marks },
                link: match look.link {
                    _ if code => 0,
                    0 => 0,
                    n => links.get(usize::from(n) - 1).copied().unwrap_or(0),
                },
            })
            .collect();
        let at = self.caret;
        if self.kind(line).cell() {
            // A cell is one line.
            let words = piece.note.text.replace(['\n', THING], " ");
            self.swap(at..at, &words, &looks);
            self.caret = at + words.len();
        } else if piece.plain || code {
            self.swap(at..at, &piece.note.text, &looks);
            self.caret = at + piece.note.text.len();
        } else {
            // Lines of their own: what stood after the caret goes under them.
            let range = self.range(line);
            let first = if range.is_empty() {
                line
            } else {
                if at > range.start {
                    self.swap(at..at, "\n", &[Look::default()]);
                    line + 1
                } else {
                    line
                }
            };
            let start = self.range(first).start;
            let under = !self.range(first).is_empty();
            if under {
                // Before words: a line between.
                self.add_line(first, Para::new(Kind::Plain), "");
            }
            let more = piece.note.paras.len() - 1;
            looks.truncate(chars(&piece.note.text));
            self.swap(start..start, &piece.note.text, &looks);
            let paras = piece.note.paras.iter().cloned();
            self.note.paras.splice(first..=first + more, paras);
            self.caret = start + piece.note.text.len();
        }
        self.anchor = self.caret;
        self.whole_tables();
        self.settle();
        self.fits()
    }

    /// Cells that came without the rest of their table are lines of words.
    fn whole_tables(&mut self) {
        let mut at = 0;
        while at < self.note.paras.len() {
            let Kind::Cell(_, _, wide) = *self.kind(at) else {
                at += 1;
                continue;
            };
            let size = self.note.paras[at..]
                .iter()
                .enumerate()
                .take_while(|(i, p)| p.kind == Kind::Cell(i / wide, i % wide, wide))
                .count();
            let whole = size - size % wide;
            let end = if whole == 0 { at + 1 } else { at + whole };
            if whole == 0 {
                self.note.paras[at] = Para::new(Kind::Plain);
            }
            at = end;
        }
    }

    /// How many words it has.
    pub fn words(&self) -> usize {
        self.note
            .text
            .split_whitespace()
            .filter(|w| w.contains(char::is_alphanumeric))
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note::{BOLD, HIGH, ITALIC, UNDER};

    fn typed(edit: &mut NoteEdit, words: &str) {
        for c in words.chars() {
            if c == '\n' {
                edit.enter();
            } else {
                edit.typed(c.encode_utf8(&mut [0; 4]));
            }
            sound(edit);
        }
    }

    /// What must hold after anything: a look for each letter, a kind for each line, the caret on a letter.
    fn sound(edit: &NoteEdit) {
        let note = &edit.note;
        assert_eq!(note.looks.len(), chars(&note.text), "{note:?}");
        assert_eq!(
            note.paras.len(),
            note.text.matches('\n').count() + 1,
            "{note:?}"
        );
        for at in [edit.caret, edit.anchor] {
            assert!(note.text.is_char_boundary(at), "{at} {note:?}");
        }
        let mut at = 0;
        for (i, (para, words)) in note.paras.iter().zip(note.text.split('\n')).enumerate() {
            assert_eq!(
                para.kind.thing(),
                words == THING.to_string(),
                "{i} {note:?}"
            );
            assert!(para.kind.thing() || !words.contains(THING));
            if let Kind::Cell(r, c, wide) = para.kind {
                if (r, c) == (0, 0) {
                    at = i;
                }
                assert_eq!((i - at) / wide, r, "{note:?}");
                assert_eq!((i - at) % wide, c, "{note:?}");
                if c + 1 < wide {
                    assert!(matches!(note.paras[i + 1].kind, Kind::Cell(..)), "{note:?}");
                }
            }
        }
    }

    #[test]
    fn a_note_changed_in_two_places_keeps_both() {
        let base = "one\ntwo\nthree\nfour";
        let met = |mine: &str, theirs: &str| meet(base, mine, theirs);
        assert_eq!(met(base, "one\n2"), ("one\n2".into(), false));
        assert_eq!(met("one\n2", base), ("one\n2".into(), false));
        // Different lines: each in its place, whichever is above.
        for (a, b) in [
            ("ONE\ntwo\nthree\nfour", "one\ntwo\nthree\nfour\nfive"),
            ("one\ntwo\nthree\nfour\nfive", "ONE\ntwo\nthree\nfour"),
        ] {
            let both = "ONE\ntwo\nthree\nfour\nfive";
            assert_eq!(met(a, b), (both.into(), false));
        }
        // A line gone there, another changed here.
        assert_eq!(
            met("one\ntwo\nthree\n4", "two\nthree\nfour"),
            ("two\nthree\n4".into(), false)
        );
        // The same line: both, and it is said.
        assert_eq!(
            met("one\nmine\nthree\nfour", "one\ntheirs\nthree\nfour"),
            ("one\nmine\ntheirs\nthree\nfour".into(), true)
        );
        // Written in an empty note on both.
        assert_eq!(meet("", "a", "b"), ("a\nb".into(), true));
        // Lines added at the end on both, and the same lines twice.
        let (words, both) = met(
            "one\ntwo\nthree\nfour\nmine",
            "one\ntwo\nthree\nfour\ntheirs",
        );
        assert!(both && words.contains("mine") && words.contains("theirs"));
        assert_eq!(meet("a\na", "a\na\na", "a\na"), ("a\na\na".into(), false));
    }

    #[test]
    fn the_caret_stays_by_its_words_when_the_note_is_replaced() {
        let mut edit = NoteEdit::new("first\n\nпривет мир");
        let at = edit.note.text.find(" мир").unwrap();
        edit.place(at, false);
        edit.replace("before\n\nfirst\n\nпривет мир");
        assert!(edit.note.text[edit.caret..].starts_with(" мир"));
        edit.replace("before\n\nfirst\n\nпривет мир\n\nafter");
        assert!(edit.note.text[edit.caret..].starts_with(" мир"));
        edit.replace("");
        assert_eq!(edit.caret, 0);
    }

    #[test]
    fn typing_as_in_a_word_processor() {
        let mut e = NoteEdit::new("");
        typed(&mut e, "# План\nЭто ");
        e.mark(BOLD);
        typed(&mut e, "важно");
        e.mark(BOLD);
        typed(
            &mut e,
            " всем\n- молоко\nхлеб\n\n1. раз\nдва\n\n[] купить\n\nконец",
        );
        assert_eq!(
            e.write(),
            "# План\nЭто **важно** всем\n- молоко\n- хлеб\n1. раз\n2. два\n- [ ] купить\nконец"
        );
        assert!(!e.note.text.contains('#'));
        while e.undo() {
            sound(&e);
        }
        assert_eq!(e.write(), "");
        while e.redo() {}
        assert!(e.write().ends_with("конец"));
    }

    #[test]
    fn signs_typed_become_what_they_say() {
        let mut e = NoteEdit::new("");
        typed(&mut e, "так **жирно** и *косо* и ==ярко==!");
        assert_eq!(e.write(), "так **жирно** и *косо* и ==ярко==!");
        assert_eq!(e.note.text, "так жирно и косо и ярко!");
        let mut e = NoteEdit::new("");
        typed(
            &mut e,
            "2 * 3 * 4\n---\nдальше\n```\nlet a = **b**;\n\nпосле",
        );
        assert_eq!(
            e.write(),
            "2 * 3 * 4\n---\nдальше\n```\nlet a = **b**;\n```\nпосле"
        );
    }

    #[test]
    fn marks_over_what_is_selected() {
        let mut e = NoteEdit::new("раз два три");
        e.choose("раз д".len(), false);
        e.mark(BOLD);
        e.mark(UNDER);
        assert_eq!(e.write(), "раз **<u>два</u>** три");
        assert_eq!(e.marks(), BOLD | UNDER);
        e.mark(BOLD);
        assert_eq!(e.write(), "раз <u>два</u> три");
        e.clear_marks();
        assert_eq!(e.write(), "раз два три");
        assert!(e.set_link("ondaero.com"));
        assert_eq!(e.write(), "раз [два](https://ondaero.com) три");
        assert_eq!(e.link_here(), Some("https://ondaero.com"));
        assert!(!e.set_link("javascript:alert(1)//x y"));
        e.place("раз дв".len(), false);
        assert!(e.set_link(""));
        assert_eq!(e.write(), "раз два три");
    }

    #[test]
    fn lists_go_deeper_and_back() {
        let mut e = NoteEdit::new("1. а\n2. б\n3. в");
        e.place("а\nб".len(), false);
        assert!(e.tab(false));
        assert_eq!(e.write(), "1. а\n   1. б\n2. в");
        assert!(e.tab(true));
        assert_eq!(e.write(), "1. а\n2. б\n3. в");
        e.home(false, false);
        e.erase(true, false);
        assert_eq!(e.write(), "1. а\nб\n1. в");
        e.erase(true, false);
        assert_eq!(e.write(), "1. аб\n2. в");
        e.all();
        e.make(&Kind::Check(false));
        assert_eq!(e.write(), "- [ ] аб\n- [ ] в");
        e.tick(1);
        assert_eq!(e.write(), "- [ ] аб\n- [x] в");
        e.make(&Kind::Check(false));
        assert_eq!(e.write(), "аб\nв");
    }

    #[test]
    fn tables() {
        let mut e = NoteEdit::new("до");
        e.insert_table(2, 2);
        typed(&mut e, "а");
        e.tab(false);
        typed(&mut e, "б");
        e.tab(false);
        e.tab(false);
        typed(&mut e, "г");
        e.tab(false);
        typed(&mut e, "д");
        assert_eq!(
            e.write(),
            "до\n| а | б |\n| --- | --- |\n|  | г |\n| д |  |"
        );
        e.change_table(Table::Column);
        typed(&mut e, "е");
        e.change_table(Table::DropRow);
        assert_eq!(
            e.write(),
            "до\n| а |  | б |\n| --- | --- | --- |\n|  |  | г |"
        );
        e.change_table(Table::DropColumn);
        sound(&e);
        // Enter in the last row leaves it, and Backspace after it only comes back in.
        e.enter();
        e.enter();
        typed(&mut e, "после");
        e.home(false, false);
        e.erase(true, false);
        assert!(!e.here().cell());
        e.erase(true, false);
        sound(&e);
        assert!(e.here().cell());
        e.all();
        e.erase(true, false);
        assert_eq!(e.write(), "");
        sound(&e);
    }

    #[test]
    fn pictures_and_files_stand_on_their_own_lines() {
        let mut e = NoteEdit::new("слова");
        e.insert(Kind::Picture("p1".into(), "a.png".into(), 100));
        e.insert(Kind::File("f1".into(), "b.pdf".into()));
        typed(&mut e, "ещё");
        assert_eq!(
            e.write(),
            "слова\n![a.png](ondaero://file/p1)\n\u{1F4CE} [b.pdf](ondaero://file/f1)\nещё"
        );
        e.resize(1, 50);
        assert!(e.write().contains("a.png|50%"));
        e.home(false, false);
        e.erase(true, false);
        assert_eq!(e.write(), "слова\n![a.png|50%](ondaero://file/p1)\nещё");
        e.take_out(1);
        assert_eq!(e.write(), "слова\nещё");
        sound(&e);
    }

    #[test]
    fn copied_and_pasted() {
        let mut e = NoteEdit::new("# Имя\n- **раз**\n- два");
        e.all();
        let (words, piece) = e.copy().unwrap();
        assert_eq!(words, "Имя\r\n\u{2022} раз\r\n\u{2022} два");
        e.end(true, false);
        e.enter();
        e.enter();
        e.paste(&piece);
        assert_eq!(
            e.write(),
            "# Имя\n- **раз**\n- два\n# Имя\n- **раз**\n- два"
        );
        let mut e = NoteEdit::new("аб");
        e.place("а".len(), false);
        e.paste_words("один\r\nдва");
        assert_eq!(e.write(), "аодин\nдваб");
        e.undo();
        e.paste_words("- один\n- два");
        assert_eq!(e.note.text, "а\nодин\nдва\nб");
        let mut e = NoteEdit::new("сайт");
        e.all();
        e.paste_words("https://ondaero.com");
        assert_eq!(e.write(), "[сайт](https://ondaero.com)");
    }

    #[test]
    fn a_note_too_long_takes_no_more() {
        let mut e = NoteEdit::new(&"а".repeat(MOST - 1));
        assert!(e.typed("б"));
        assert!(!e.typed("в"));
        assert!(e.write().ends_with("аб"));
    }

    /// Anything done in any order leaves a note that is whole and reads back as it is.
    #[test]
    fn anything_in_any_order_keeps_the_note_whole() {
        let mut seed = 11u64;
        let mut dice = |most: usize| {
            seed = (seed * 1_103_515_245 + 12345) % 2_147_483_648;
            (seed >> 8) as usize % most
        };
        for _ in 0..300 {
            let mut e = NoteEdit::new(
                [
                    "",
                    "# а\n- б\n  - в\n\n> г",
                    "| a | b |\n| --- | --- |\n| c | d |\nхвост",
                    "1. x\n2. y\n```\nк\n\nк\n```",
                    "---\nслово",
                ][dice(5)],
            );
            let mut kept = None;
            for _ in 0..40 {
                let what = dice(24);
                let extend = dice(3) == 0;
                match what {
                    0..=4 => {
                        e.typed(["а", "b", " ", "*", "#", "-", "`"][dice(7)]);
                    }
                    5 | 6 => {
                        e.enter();
                    }
                    7 | 8 => {
                        e.erase(dice(2) == 0, dice(3) == 0);
                    }
                    9 => e.step(dice(2) == 0, dice(2) == 0, extend),
                    10 => e.home(dice(2) == 0, extend),
                    11 => e.end(dice(2) == 0, extend),
                    12 => {
                        let at = dice(e.note.text.len() + 1);
                        e.place(at, extend);
                    }
                    13 => e.mark([BOLD, ITALIC, HIGH, CODE][dice(4)]),
                    14 => e.make(
                        &[
                            Kind::Bullet,
                            Kind::Number(1, true),
                            Kind::Check(false),
                            Kind::Heading(2),
                            Kind::Quote,
                            Kind::Code(String::new(), true),
                        ][dice(6)],
                    ),
                    15 => {
                        e.tab(dice(2) == 0);
                    }
                    16 => {
                        e.insert(Kind::Picture("p".into(), "n".into(), 100));
                    }
                    17 => {
                        e.insert_table(2, 2);
                    }
                    18 => e.change_table(
                        [
                            Table::Row,
                            Table::Column,
                            Table::DropRow,
                            Table::DropColumn,
                            Table::Drop,
                        ][dice(5)],
                    ),
                    19 => kept = e.copy().map(|(_, piece)| piece).or(kept),
                    20 => {
                        if let Some(piece) = &kept {
                            e.paste(piece);
                        }
                    }
                    21 => {
                        e.undo();
                    }
                    22 => {
                        e.cut();
                    }
                    _ => {
                        e.paste_words("один\n- два\n\nтри");
                    }
                }
                sound(&e);
            }
            // Spaces at a line's end may go, and with them what kept a lone sign apart.
            let once = NoteEdit::new(&e.write());
            let text = once.write();
            assert_eq!(NoteEdit::new(&text).write(), text);
            let ends = |e: &NoteEdit| {
                let lines: Vec<String> = e.note.text.lines().map(|l| l.trim().to_owned()).collect();
                lines.join("\n").trim_end().to_owned()
            };
            assert_eq!(ends(&once), ends(&e));
        }
    }
}
