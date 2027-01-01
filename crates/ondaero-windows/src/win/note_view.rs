// SPDX-License-Identifier: GPL-3.0-or-later

//! A task's note as it is seen and typed: its words as they look, its lists, tables, pictures and files, the tools
//! over it, and a picture on the whole window. `crate::note` reads it, `crate::note_edit` changes it.

use std::hash::{DefaultHasher, Hash, Hasher};

use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_AXIS_TAG_WEIGHT, DWRITE_FONT_AXIS_VALUE, DWRITE_FONT_STYLE_ITALIC,
    DWRITE_TEXT_RANGE, IDWriteTextLayout1, IDWriteTextLayout4,
};
use windows::core::Interface;

use super::super::field::{byte_under, clipboard, line_at, parts, point_of, set_clipboard};
use super::super::note_pictures::{self, Picture};
use super::*;
use crate::note::{BOLD, CODE, HIGH, ITALIC, Kind as Line, Look, Note, STRIKE, UNDER};
use crate::note_edit::{NoteEdit, Table};
use crate::typing::Key;

/// The note's sheet: its inner room.
const PAD: f64 = 16.0;
/// A tool's button, and the room between groups of them.
const TOOL: f64 = 30.0;
const GROUP: f64 = 10.0;
/// How far a list's words stand from its sign's left, and each step deeper.
const STEP: f64 = 24.0;
/// A file's card in the words.
const FILE: f64 = 48.0;
/// The tallest a picture stands in the words.
const TALL: f64 = 560.0;

/// What a tool over the note does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    Undo,
    Redo,
    Heading(u8),
    Mark(u8),
    Plain,
    Bullet,
    Number,
    Check,
    Quote,
    Code,
    Link,
    Table,
    Rule,
    File,
}

const TOOLS: [&[Tool]; 6] = [
    &[Tool::Undo, Tool::Redo],
    &[Tool::Heading(1), Tool::Heading(2), Tool::Heading(3)],
    &[
        Tool::Mark(BOLD),
        Tool::Mark(ITALIC),
        Tool::Mark(UNDER),
        Tool::Mark(STRIKE),
        Tool::Mark(HIGH),
        Tool::Plain,
    ],
    &[Tool::Bullet, Tool::Number, Tool::Check],
    &[Tool::Quote, Tool::Code, Tool::Rule],
    &[Tool::Link, Tool::Table, Tool::File],
];

impl Tool {
    fn icon(self) -> &'static str {
        match self {
            Self::Undo => "isle-undo",
            Self::Redo => "isle-redo",
            Self::Heading(1) => "isle-h1",
            Self::Heading(2) => "isle-h2",
            Self::Heading(_) => "isle-h3",
            Self::Mark(BOLD) => "isle-bold",
            Self::Mark(ITALIC) => "isle-italic",
            Self::Mark(UNDER) => "isle-underline",
            Self::Mark(STRIKE) => "isle-strike",
            Self::Mark(_) => "isle-highlight",
            Self::Plain => "isle-plain",
            Self::Bullet => "isle-list",
            Self::Number => "isle-numbers",
            Self::Check => "isle-checks",
            Self::Quote => "isle-quote",
            Self::Code => "isle-code",
            Self::Link => "isle-link",
            Self::Table => "isle-table",
            Self::Rule => "isle-rule",
            Self::File => "isle-paperclip",
        }
    }

    pub(super) fn words(self) -> &'static str {
        match self {
            Self::Undo => "Undo (Ctrl+Z)",
            Self::Redo => "Redo (Ctrl+Y)",
            Self::Heading(1) => "Large heading",
            Self::Heading(2) => "Heading",
            Self::Heading(_) => "Small heading",
            Self::Mark(BOLD) => "Bold (Ctrl+B)",
            Self::Mark(ITALIC) => "Italic (Ctrl+I)",
            Self::Mark(UNDER) => "Underline (Ctrl+U)",
            Self::Mark(STRIKE) => "Strikethrough",
            Self::Mark(_) => "Highlight",
            Self::Plain => "Clear formatting",
            Self::Bullet => "Bulleted list",
            Self::Number => "Numbered list",
            Self::Check => "Checklist",
            Self::Quote => "Quote",
            Self::Code => "Code",
            Self::Link => "Link (Ctrl+K)",
            Self::Table => "Insert a table",
            Self::Rule => "Dividing line",
            Self::File => "Photo or file",
        }
    }
}

const TABLE: [(Table, &str); 5] = [
    (Table::Row, "Add row"),
    (Table::Column, "Add column"),
    (Table::DropRow, "Delete row"),
    (Table::DropColumn, "Delete column"),
    (Table::Drop, "Delete table"),
];

/// What the picture on the whole window offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Viewing {
    Picture,
    Close,
    /// The one before, or the next.
    Turn(bool),
    Zoom(bool),
    Open,
    Save,
}

/// The picture on the whole window.
#[derive(Debug, Clone, Default)]
pub(super) struct Viewer {
    /// The pictures to go through, by id and name, and which is on show.
    all: Vec<(String, String)>,
    at: usize,
    /// 1 as it fits the window.
    zoom: f64,
    /// How far it is moved, and how far it was as the button went down.
    moved: (f64, f64),
    from: (f64, f64),
    /// How far it can be moved.
    room: Cell<(f64, f64)>,
}

/// A line as it was last laid out, for what the pointer and the caret are on.
pub(super) struct Row {
    line: usize,
    range: std::ops::Range<usize>,
    words: String,
    text: Option<Text>,
    /// Where its words start.
    at: (f64, f64),
    /// The room it takes, in whole.
    room: [f64; 4],
}

/// What the note keeps between drawings.
#[derive(Default)]
pub(super) struct Shown {
    rows: RefCell<Vec<Row>>,
    texts: RefCell<std::collections::HashMap<u64, Text>>,
    links: RefCell<Vec<String>>,
    pub(super) pictures: note_pictures::Pictures,
    /// The note's sheet, and the part of it that its tools leave in sight.
    pub(super) sheet: Cell<[f64; 4]>,
    sight: Cell<[f64; 2]>,
    /// The caret is to be brought in sight once it is drawn.
    pub(super) reveal: Cell<bool>,
}

impl Shown {
    pub(super) fn start(&self) {
        self.rows.borrow_mut().clear();
        self.links.borrow_mut().clear();
        self.sheet.set([0.0; 4]);
    }

    /// Where in the note's words (`x`, `y`) is: the nearest place.
    fn at(&self, x: f64, y: f64) -> Option<usize> {
        let rows = self.rows.borrow();
        let inside = |r: &[f64; 4]| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3];
        let row = rows.iter().find(|row| inside(&row.room)).or_else(|| {
            let far = |row: &&Row| {
                let r = row.room;
                let down = (r[1] - y).max(y - r[1] - r[3]).max(0.0);
                let across = (r[0] - x).max(x - r[0] - r[2]).max(0.0);
                down * 1000.0 + across
            };
            rows.iter().min_by(|a, b| far(a).total_cmp(&far(b)))
        })?;
        let within = match &row.text {
            Some(text) => byte_under(text, &row.words, x - row.at.0, y - row.at.1)?,
            None if x > row.room[0] + row.room[2] / 2.0 => row.words.len(),
            None => 0,
        };
        Some(row.range.start + within)
    }

    /// The caret's line at byte `at`: its left, its top and how tall it is.
    pub(super) fn caret(&self, at: usize) -> Option<(f64, f64, f64)> {
        let rows = self.rows.borrow();
        let row = rows
            .iter()
            .find(|row| (row.range.start..=row.range.end).contains(&at))?;
        let within = at - row.range.start;
        Some(match &row.text {
            Some(text) => {
                let (x, y) = point_of(text, &row.words, within);
                let tall = line_at(text, &row.words, within);
                let tall = if tall > 0.0 { tall } else { text.height };
                (row.at.0 + x, row.at.1 + y, tall)
            }
            None => {
                let r = row.room;
                let x = if within == 0 {
                    r[0] - 3.0
                } else {
                    r[0] + r[2] + 1.0
                };
                (x, r[1], r[3])
            }
        })
    }
}

/// The type a line of the note is set in.
struct Type {
    format: Format,
    /// Which, for what is kept.
    id: u8,
}

struct Types {
    body: Type,
    heads: [Type; 3],
    strong: Type,
    code: Type,
}

fn set_look(
    layout: &IDWriteTextLayout1,
    look: Look,
    linked: bool,
    range: DWRITE_TEXT_RANGE,
    size: f32,
) -> windows::core::Result<()> {
    unsafe {
        if look.marks & ITALIC != 0 {
            // Segoe UI Variable has no italic of its own.
            layout.SetFontFamilyName(windows::core::w!("Segoe UI"), range)?;
            layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range)?;
        }
        if look.marks & BOLD != 0 {
            let layout: IDWriteTextLayout4 = layout.cast()?;
            let weight = DWRITE_FONT_AXIS_VALUE {
                axisTag: DWRITE_FONT_AXIS_TAG_WEIGHT,
                value: 700.0,
            };
            layout.SetFontAxisValues(&[weight], range)?;
        }
        if look.marks & CODE != 0 {
            layout.SetFontFamilyName(windows::core::w!("Cascadia Mono"), range)?;
            layout.SetFontSize(size * 0.93, range)?;
        }
        if look.marks & UNDER != 0 || linked {
            layout.SetUnderline(true, range)?;
        }
        if look.marks & STRIKE != 0 {
            layout.SetStrikethrough(true, range)?;
        }
    }
    Ok(())
}

/// A line's words as they are to be drawn: each stretch that looks one way, and the address under it.
struct Stretch {
    range: std::ops::Range<usize>,
    look: Look,
    link: Option<String>,
}

fn stretches(note: &Note, words: &str, looks: &[Look]) -> Vec<Stretch> {
    let chars: Vec<char> = words.chars().collect();
    let found = Note::found(&chars, looks);
    let mut out: Vec<Stretch> = Vec::new();
    let mut at = 0;
    for (i, c) in chars.iter().enumerate() {
        let look = looks.get(i).copied().unwrap_or_default();
        let own = found.iter().find(|(from, to)| (*from..*to).contains(&i));
        let starts = own.is_some_and(|(from, _)| *from == i);
        let link = match own {
            Some((from, to)) => Some(chars[*from..*to].iter().collect()),
            None => note
                .links
                .get(usize::from(look.link).wrapping_sub(1))
                .cloned(),
        };
        let end = at + c.len_utf8();
        match out.last_mut() {
            Some(last) if last.look == look && last.link == link && !starts => {
                last.range.end = end;
            }
            _ => out.push(Stretch {
                range: at..end,
                look,
                link,
            }),
        }
        at = end;
    }
    out
}

/// How a file stands in the note: a picture as itself, the rest by name.
fn line_of(file: &planner::Attachment) -> Line {
    let (id, name) = (file.id.clone(), file.name.clone());
    if note_pictures::shown(&file.mime) {
        Line::Picture(id, name, 100)
    } else {
        Line::File(id, name)
    }
}

impl TasksWindow {
    fn note_types(&self, p: &Painter) -> Option<Types> {
        let s = p.s;
        let head = |size: f64| p.g.display_text((size * s) as f32, 650.0);
        let code = || unsafe {
            p.g.write.CreateTextFormat(
                windows::core::w!("Cascadia Mono"),
                None,
                &[],
                (13.0 * s) as f32,
                p.g.locale(),
            )
        };
        let typed = |id, format: windows::core::Result<Format>| {
            Some(Type {
                format: format.ok()?,
                id,
            })
        };
        Some(Types {
            body: typed(0, p.g.system_text((blocks::BODY * s) as f32, 400.0))?,
            heads: [
                typed(1, head(blocks::TITLE))?,
                typed(2, head(blocks::TASK))?,
                typed(3, head(blocks::HEADING))?,
            ],
            strong: typed(4, p.g.system_text((blocks::BODY * s) as f32, 600.0))?,
            code: typed(5, code())?,
        })
    }

    /// A line's words laid out, kept from one drawing to the next.
    fn note_text(
        &self,
        p: &Painter,
        words: &str,
        parts: &[Stretch],
        kind: &Type,
        width: f64,
    ) -> Option<Text> {
        let mut hasher = DefaultHasher::new();
        words.hash(&mut hasher);
        for part in parts {
            (part.range.end, part.look, part.link.is_some()).hash(&mut hasher);
        }
        (kind.id, width.to_bits(), p.s.to_bits()).hash(&mut hasher);
        let key = hasher.finish();
        if let Some(text) = self.noted.texts.borrow().get(&key) {
            return Some(text.clone());
        }
        let size = unsafe { kind.format.GetFontSize() };
        let text = Text::dressed(p.g, words, &kind.format, width, |layout| {
            for part in parts {
                if part.look.marks == 0 && part.link.is_none() {
                    continue;
                }
                let start = crate::edit::utf16_at(words, part.range.start);
                let end = crate::edit::utf16_at(words, part.range.end);
                let range = DWRITE_TEXT_RANGE {
                    startPosition: start,
                    length: end - start,
                };
                set_look(layout, part.look, part.link.is_some(), range, size)?;
            }
            Ok(())
        })
        .ok()?;
        let mut texts = self.noted.texts.borrow_mut();
        if texts.len() > 3000 {
            texts.clear();
        }
        texts.insert(key, text.clone());
        Some(text)
    }

    /// The note, on a sheet of its own: its words as they look, typed where they are pressed and kept as they are
    /// typed. Under it is where the next part starts.
    pub(super) fn task_note(
        &self,
        p: &Painter,
        task: &planner::Task,
        [x, y, inner]: [f64; 3],
        full: bool,
    ) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let edit = self.pad.as_ref().filter(|_| self.edit == Some(Edit::Note));
        let writable = self.board.task_writable(task.id);
        let read;
        let note = match edit {
            Some(edit) => &edit.note,
            None => {
                read = Note::read(&task.note);
                &read
            }
        };
        let (left, wide) = (x + PAD * s, inner - 2.0 * PAD * s);
        // On the whole window the tools stand over the words, always; beside the page they come under them as the
        // note is typed in, so nothing moves from under the pointer.
        let tools = if writable && (full || edit.is_some()) {
            self.note_tools(p, edit, wide)
        } else {
            Vec::new()
        };
        let bar = tools.iter().map(|(r, _)| r[1] + r[3]).fold(0.0, f64::max);
        let bar = if tools.is_empty() {
            0.0
        } else {
            bar + 16.0 * s
        };
        let above = if full { bar } else { 0.0 };
        let top = y + above + if above > 0.0 { 12.0 * s } else { PAD * s };
        let Some(rows) = self.note_rows(p, note, [left, top, wide], task) else {
            return y;
        };
        let end = rows
            .iter()
            .map(|r| r.room[1] + r.room[3])
            .fold(top, f64::max);
        let least = if full { 160.0 } else { 24.0 } * s;
        let foot = if edit.is_some() { 24.0 * s } else { 0.0 };
        let height = (end - top).max(least) + (top - y) + PAD * s + foot + bar - above;
        let sheet = [x, y, inner, height];
        let radius = 18.0 * s;
        p.sheet(sheet);
        if edit.is_none() && writable {
            p.ink().tint(sheet, radius, p.state(Hit::Note));
        }
        p.hit(sheet, Hit::Note);
        self.noted.sheet.set(sheet);
        self.draw_note(p, note, &rows, edit, writable, task);
        if edit.is_none() && task.note.trim().is_empty() {
            let words = if writable {
                "Add a note, a photo or a file"
            } else {
                "No note"
            };
            p.text(words, &p.f.body, left, top, ui.muted, wide);
        } else if edit.is_some_and(|e| e.note.text.is_empty()) {
            p.text(
                "Add a note, a photo or a file",
                &p.f.body,
                left + 3.0 * s,
                top,
                ui.muted,
                wide,
            );
        }
        if let Some(edit) = edit {
            let words = format!(
                "{} \u{b7} {} {}",
                tr("Saved as you type"),
                tr("Words:"),
                edit.words()
            );
            let line = y + height - (bar - above) - 30.0 * s;
            p.text(&words, &p.f.small, left, line, ui.muted, wide);
        }
        self.noted.rows.replace(rows);
        if !tools.is_empty() {
            let body = p.clip.get().unwrap_or(sheet);
            // In sight for as long as the note is.
            let at = if full {
                y.max(body[1]).min((y + height - bar).max(y))
            } else {
                (y + height - bar).min(body[1] + body[3] - bar).max(y)
            };
            let under = [x, at, inner, bar];
            let back = [x, at, inner, bar];
            p.fill(back, radius, p.sheet_ink());
            if at > y + 1.0 && full || !full && at + bar < y + height - 1.0 {
                p.fill([x, at, inner, bar], 0.0, p.sheet_ink());
            }
            let line = if full { at + bar - s } else { at };
            p.fill([x, line, inner, s], 0.0, ui.line);
            p.hit(under, Hit::NoteBar);
            for (r, what) in &tools {
                let r = [left + r[0], at + 8.0 * s + r[1], r[2], r[3]];
                self.note_tool(p, r, what, edit);
            }
            if high_contrast() {
                p.stroke(sheet, radius, ui.stroke);
            }
            let sight = if full {
                [at + bar, body[1] + body[3]]
            } else {
                [body[1], at]
            };
            self.noted.sight.set(sight);
        }
        p.ring_if(Hit::Note, sheet, radius);
        y + height
    }

    /// The tools over the note, each by where it stands from the first: in as many rows as the width asks.
    fn note_tools(&self, p: &Painter, edit: Option<&NoteEdit>, wide: f64) -> Vec<([f64; 4], Hit)> {
        let s = p.s;
        let d = TOOL * s;
        let mut out = Vec::new();
        let (mut x, mut y) = (-6.0 * s, 0.0);
        if self.note_link {
            let save = p.ink().capsule_width(false, &tr("Save"));
            let room = wide - save - d - 16.0 * s;
            out.push(([0.0, 0.0, room, 34.0 * s], Hit::NoteAddress));
            out.push(([room + 8.0 * s, s, save, 32.0 * s], Hit::NoteAddressSave));
            out.push(([wide - d, 2.0 * s, d, d], Hit::NoteAddressClose));
            return out;
        }
        for group in TOOLS {
            let size = group.len() as f64 * d;
            if x > 0.0 && x + size > wide + 6.0 * s {
                x = -6.0 * s;
                y += d + 2.0 * s;
            }
            for tool in group {
                out.push(([x, y, d, d], Hit::NoteTool(*tool)));
                x += d;
            }
            x += GROUP * s;
        }
        if edit.is_some_and(|edit| edit.here().cell()) {
            (x, y) = (0.0, y + d + 8.0 * s);
            for (what, words) in TABLE {
                let size = p.ink().capsule_width(false, &tr(words));
                if x > 0.0 && x + size > wide {
                    x = 0.0;
                    y += 36.0 * s;
                }
                out.push(([x, y, size, 30.0 * s], Hit::NoteTable(what)));
                x += size + 6.0 * s;
            }
        }
        out
    }

    fn note_tool(&self, p: &Painter, r: [f64; 4], hit: &Hit, edit: Option<&NoteEdit>) {
        let s = p.s;
        match *hit {
            Hit::NoteAddress => {
                p.field(r, &self.text, "Address, like ondaero.com", true);
                p.hit(r, Hit::NoteAddress);
            }
            Hit::NoteAddressSave => p.main_button(r, "", "Save", Hit::NoteAddressSave),
            Hit::NoteAddressClose => p.button_small(r, "isle-close-symbolic", *hit),
            Hit::NoteTable(what) => {
                let words = TABLE
                    .iter()
                    .find(|(t, _)| *t == what)
                    .map_or("", |(_, w)| *w);
                p.pill_button(r, "", words, *hit, false);
            }
            Hit::NoteTool(tool) => {
                let marks = edit.map_or(0, NoteEdit::marks);
                let here = edit.map_or(&Line::Plain, NoteEdit::here);
                let on = match tool {
                    Tool::Mark(mark) => marks & mark != 0,
                    Tool::Heading(level) => *here == Line::Heading(level),
                    Tool::Bullet => *here == Line::Bullet,
                    Tool::Number => matches!(here, Line::Number(..)),
                    Tool::Check => matches!(here, Line::Check(_)),
                    Tool::Quote => *here == Line::Quote,
                    Tool::Code => marks & CODE != 0 || matches!(here, Line::Code(..)),
                    Tool::Link => edit.is_some_and(|e| e.link_here().is_some()),
                    _ => false,
                };
                let off = match tool {
                    Tool::Undo => !edit.is_some_and(NoteEdit::can_undo),
                    Tool::Redo => !edit.is_some_and(NoteEdit::can_redo),
                    Tool::File => !self.board.online,
                    _ => false,
                };
                let radius = 8.0 * s;
                if on {
                    p.chosen(r, radius);
                }
                if !off {
                    p.ink().tint(r, radius, p.state(*hit));
                }
                let ink = if on {
                    p.ui.accent
                } else if off {
                    D2D1_COLOR_F {
                        a: 0.4,
                        ..p.ui.muted
                    }
                } else {
                    p.ui.text
                };
                let size = 17.0 * s;
                let (dx, dy) = ((r[2] - size) / 2.0, (r[3] - size) / 2.0);
                p.icon(tool.icon(), r[0] + dx, r[1] + dy, size, ink);
                p.hit(r, *hit);
                p.ring_if(*hit, r, radius);
            }
            _ => {}
        }
    }

    /// Each line of the note laid out from (`x`, `y`), `wide` pixels wide.
    fn note_rows(
        &self,
        p: &Painter,
        note: &Note,
        [x, mut y, wide]: [f64; 3],
        task: &planner::Task,
    ) -> Option<Vec<Row>> {
        let s = p.s;
        let types = self.note_types(p)?;
        let lines = note.lines();
        let mut looks = note.looks.as_slice();
        let mut rows: Vec<Row> = Vec::with_capacity(lines.len());
        // A table's row: where it starts, and how tall its tallest cell is.
        let (mut row_top, mut row_tall) = (0.0, 0.0f64);
        let mut before: Option<&Line> = None;
        for (i, (range, para)) in lines.into_iter().zip(&note.paras).enumerate() {
            let words = &note.text[range.clone()];
            let (own, rest) = looks.split_at(words.chars().count().min(looks.len()));
            looks = rest.get(1..).unwrap_or(&[]);
            let first = before.is_none();
            let depth = f64::from(para.depth.min(12));
            let mut push = |text: Option<Text>, at: (f64, f64), room: [f64; 4]| {
                rows.push(Row {
                    line: i,
                    range: range.clone(),
                    words: words.to_owned(),
                    text,
                    at,
                    room,
                });
            };
            let laid = |kind: &Type, width: f64| {
                self.note_text(
                    p,
                    words,
                    &stretches(note, words, own),
                    kind,
                    width.max(20.0),
                )
            };
            match &para.kind {
                Line::Plain | Line::Heading(_) => {
                    let (kind, above) = match para.kind {
                        Line::Heading(n) => (&types.heads[usize::from(n.clamp(1, 3)) - 1], 10.0),
                        _ => (&types.body, 2.0),
                    };
                    if !first {
                        y += above * s;
                    }
                    let text = laid(kind, wide)?;
                    let tall = text.height + 4.0 * s;
                    push(Some(text), (x, y), [x, y, wide, tall]);
                    y += tall;
                }
                Line::Bullet | Line::Number(..) | Line::Check(_) => {
                    let inset = (depth + 1.0) * STEP * s;
                    let text = laid(&types.body, wide - inset)?;
                    let tall = text.height + 6.0 * s;
                    push(Some(text), (x + inset, y + 2.0 * s), [x, y, wide, tall]);
                    y += tall;
                }
                Line::Quote => {
                    let inset = 16.0 * s;
                    if !matches!(before, Some(Line::Quote)) && !first {
                        y += 6.0 * s;
                    }
                    let text = laid(&types.body, wide - inset)?;
                    let tall = text.height + 4.0 * s;
                    push(Some(text), (x + inset, y + 2.0 * s), [x, y, wide, tall]);
                    y += tall;
                }
                Line::Code(_, start) => {
                    let inset = 14.0 * s;
                    if *start {
                        y += 6.0 * s;
                    }
                    let above = if *start { 10.0 * s } else { 0.0 };
                    let text = laid(&types.code, wide - 2.0 * inset)?;
                    let last = !matches!(
                        note.paras.get(i + 1).map(|n| &n.kind),
                        Some(Line::Code(_, false))
                    );
                    let below = if last { 10.0 * s } else { 0.0 };
                    let tall = above + text.height + 2.0 * s + below;
                    push(Some(text), (x + inset, y + above), [x, y, wide, tall]);
                    y += tall + if last { 6.0 * s } else { 0.0 };
                }
                Line::Rule => {
                    push(None, (x, y), [x, y, wide, 21.0 * s]);
                    y += 21.0 * s;
                }
                Line::Picture(id, name, width) => {
                    let most = wide * f64::from(*width) / 100.0;
                    let there = task.attachments.iter().any(|a| a.id == *id);
                    let size = match (there, self.noted.pictures.get(p.c, id, name)) {
                        (true, Picture::Ready(_, (w, h))) => {
                            let (w, h) = (f64::from(w), f64::from(h));
                            let fit = (most / w).min(s).min(TALL * s / h);
                            [w * fit, h * fit]
                        }
                        (true, Picture::Waiting) => [most, (most * 0.56).min(220.0 * s)],
                        _ => [wide.min(420.0 * s), FILE * s],
                    };
                    y += 6.0 * s;
                    push(None, (x, y), [x, y, size[0], size[1]]);
                    y += size[1] + 8.0 * s;
                }
                Line::File(..) => {
                    y += 4.0 * s;
                    push(None, (x, y), [x, y, wide.min(420.0 * s), FILE * s]);
                    y += (FILE + 6.0) * s;
                }
                Line::Cell(row, column, count) => {
                    if (*row, *column) == (0, 0) {
                        y += 8.0 * s;
                    }
                    if *column == 0 {
                        (row_top, row_tall) = (y, 0.0);
                    }
                    let each = wide / *count as f64;
                    let inset = (10.0 * s).min(each * 0.15);
                    let kind = if *row == 0 {
                        &types.strong
                    } else {
                        &types.body
                    };
                    let text = laid(kind, each - 2.0 * inset)?;
                    row_tall = row_tall.max(text.height + 14.0 * s);
                    let left = x + each * *column as f64;
                    push(
                        Some(text),
                        (left + inset, row_top + 7.0 * s),
                        [left, row_top, each, row_tall],
                    );
                    if column + 1 == *count {
                        let from = rows.len() - count.min(&rows.len());
                        for cell in &mut rows[from..] {
                            cell.room[3] = row_tall;
                        }
                        y = row_top + row_tall;
                        if !matches!(note.paras.get(i + 1), Some(n) if n.kind.cell()) {
                            y += 8.0 * s;
                        }
                    }
                }
            }
            before = Some(&para.kind);
        }
        Some(rows)
    }

    /// The lines drawn where `note_rows` put them.
    fn draw_note(
        &self,
        p: &Painter,
        note: &Note,
        rows: &[Row],
        edit: Option<&NoteEdit>,
        writable: bool,
        task: &planner::Task,
    ) {
        let s = p.s;
        let ui = p.ui;
        let selected = edit.map_or(0..0, NoteEdit::selection);
        let mut looks = note.looks.as_slice();
        for row in rows {
            let count = row.words.chars().count().min(looks.len());
            let (own, rest) = looks.split_at(count);
            looks = rest.get(1..).unwrap_or(&[]);
            let r = row.room;
            let kind = &note.paras[row.line].kind;
            if p.in_clip([r[0] - 40.0 * s, r[1], r[2] + 80.0 * s, r[3].max(1.0)])
                .is_none()
            {
                continue;
            }
            let from = selected.start.max(row.range.start);
            let to = selected.end.min(row.range.end);
            let Some(text) = &row.text else {
                self.note_thing(p, row, kind, writable, task);
                if from < to {
                    let tint = D2D1_COLOR_F {
                        a: 0.35,
                        ..ui.accent
                    };
                    p.fill(r, blocks::ROW_RADIUS * s, tint);
                }
                continue;
            };
            let (x, y) = row.at;
            let mut ink = ui.text;
            let first = y + line_at(text, &row.words, 0).max(text.height.min(20.0 * s)) / 2.0;
            match kind {
                Line::Bullet => p.circle(x - 13.0 * s, first, 2.5 * s, ui.text),
                Line::Number(n, _) => {
                    let line = [x - 60.0 * s, y, 60.0 * s, (first - y) * 2.0];
                    p.text_right(&format!("{n}."), &p.f.body, x - 7.0 * s, line, ui.text);
                }
                Line::Check(done) => {
                    let hit = Hit::NoteCheck(row.line);
                    let middle = x - 14.0 * s;
                    p.ink().tick((middle, first), *done, p.state(hit));
                    if *done {
                        ink = ui.muted;
                    }
                }
                Line::Quote => {
                    p.fill([r[0], r[1], 3.0 * s, r[3]], 1.5 * s, ui.accent);
                    ink = ui.muted;
                }
                Line::Code(_, start) => {
                    let last = !matches!(
                        note.paras.get(row.line + 1).map(|n| &n.kind),
                        Some(Line::Code(_, false))
                    );
                    let over = if *start { 0.0 } else { 12.0 * s };
                    let under = if last { 0.0 } else { 12.0 * s };
                    p.clip_inner(r, || {
                        let whole = [r[0], r[1] - over, r[2], r[3] + over + under];
                        p.fill(whole, blocks::ROW_RADIUS * s, ui.island);
                    });
                }
                Line::Cell(line, column, wide) => {
                    if *line == 0 {
                        p.fill(r, 0.0, ui.nav_hover);
                    }
                    let one = s.max(1.0);
                    p.fill([r[0], r[1], r[2], one], 0.0, ui.stroke);
                    p.fill([r[0], r[1] + r[3], r[2] + one, one], 0.0, ui.stroke);
                    p.fill([r[0], r[1], one, r[3]], 0.0, ui.stroke);
                    if column + 1 == *wide {
                        p.fill([r[0] + r[2], r[1], one, r[3]], 0.0, ui.stroke);
                    }
                }
                _ => {}
            }
            let boxes = |range: std::ops::Range<usize>| {
                parts(text, &row.words, range).into_iter().map(move |b| {
                    [
                        x + f64::from(b.left),
                        y + f64::from(b.top),
                        f64::from(b.width),
                        f64::from(b.height),
                    ]
                })
            };
            let all = stretches(note, &row.words, own);
            for part in &all {
                if part.look.marks & HIGH != 0 {
                    for b in boxes(part.range.clone()) {
                        p.fill(b, 3.0 * s, color(0.98, 0.80, 0.25, 0.34));
                    }
                }
                if part.look.marks & CODE != 0 {
                    for b in boxes(part.range.clone()) {
                        p.fill(
                            [b[0] - 2.0 * s, b[1], b[2] + 4.0 * s, b[3]],
                            4.0 * s,
                            ui.island,
                        );
                    }
                }
            }
            if from < to {
                let (from, to) = (from - row.range.start, to - row.range.start);
                p.selection(text, &row.words, from, to, x, y);
            }
            // An address in the accent, and opened with a click; while the note is typed in, it is words.
            let accent = all
                .iter()
                .any(|part| part.link.is_some())
                .then(|| unsafe { p.c.CreateSolidColorBrush(&ui.accent, None).ok() })
                .flatten();
            for part in &all {
                let start = crate::edit::utf16_at(&row.words, part.range.start);
                let end = crate::edit::utf16_at(&row.words, part.range.end);
                let range = DWRITE_TEXT_RANGE {
                    startPosition: start,
                    length: end - start,
                };
                if let (Some(link), Some(brush)) = (&part.link, &accent) {
                    let _ = unsafe { text.layout.SetDrawingEffect(brush, range) };
                    if edit.is_none() {
                        let n = self.noted.links.borrow().len();
                        self.noted.links.borrow_mut().push(link.clone());
                        for b in boxes(part.range.clone()) {
                            p.hit(b, Hit::NoteLink(n));
                            p.ring_if(Hit::NoteLink(n), b, 3.0 * s);
                        }
                    }
                }
            }
            let _ = text.draw(p.c, x, y, ink);
            if accent.is_some() {
                // The brush is this drawing's only.
                let whole = DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: u32::MAX,
                };
                let _ = unsafe { text.layout.SetDrawingEffect(None, whole) };
            }
            if matches!(kind, Line::Check(_)) && writable {
                let hit = Hit::NoteCheck(row.line);
                p.hit([x - 26.0 * s, r[1], 24.0 * s, (first - r[1]) * 2.0], hit);
            }
        }
        if let Some(edit) = edit.filter(|_| !self.note_link) {
            let at = edit.caret;
            let caret = rows
                .iter()
                .find(|row| (row.range.start..=row.range.end).contains(&at));
            if let Some(row) = caret {
                let within = at - row.range.start;
                let (x, y, tall) = match &row.text {
                    Some(text) => {
                        let (x, y) = point_of(text, &row.words, within);
                        let tall = line_at(text, &row.words, within);
                        let tall = if tall > 0.0 { tall } else { text.height };
                        (row.at.0 + x, row.at.1 + y, tall)
                    }
                    None if within == 0 => (row.room[0] - 4.0 * s, row.room[1], row.room[3]),
                    None => (
                        row.room[0] + row.room[2] + 2.0 * s,
                        row.room[1],
                        row.room[3],
                    ),
                };
                p.fill([x, y, 1.5 * s, tall], 0.0, ui.text);
            }
        }
    }

    /// A picture, a file or a line across.
    fn note_thing(
        &self,
        p: &Painter,
        row: &Row,
        kind: &Line,
        writable: bool,
        task: &planner::Task,
    ) {
        let s = p.s;
        let ui = p.ui;
        let r = row.room;
        let radius = 12.0 * s;
        let (open, take) = (Hit::NoteOpen(row.line), Hit::NoteTake(row.line));
        let (less, more) = (
            Hit::NoteSize(row.line, false),
            Hit::NoteSize(row.line, true),
        );
        let over = [open, take, less, more]
            .iter()
            .any(|hit| p.lit(*hit) || p.focus == Some(*hit));
        let (id, name, width) = match kind {
            Line::Picture(id, name, width) => (id, name, Some(*width)),
            Line::File(id, name) => (id, name, None),
            _ => {
                p.fill([r[0], r[1] + r[3] / 2.0, r[2], s.max(1.0)], 0.0, ui.stroke);
                return;
            }
        };
        let file = task.attachments.iter().find(|a| a.id == *id);
        let picture = match (width, file) {
            (Some(_), Some(_)) => Some(self.noted.pictures.get(p.c, id, name)),
            _ => None,
        };
        let mut buttons = vec![(take, "isle-trash")];
        match picture {
            Some(Picture::Ready(bitmap, _)) => {
                let _ = paint::draw_cover_in(p.c, &bitmap, r, radius, 1.0);
                buttons = vec![
                    (less, "isle-zoom-out"),
                    (more, "isle-zoom-in"),
                    (take, "isle-trash"),
                ];
            }
            Some(Picture::Waiting) => {
                p.fill(r, radius, ui.island);
                let words = format!("{} {name}\u{2026}", tr("Loading"));
                p.text_center(&words, &p.f.small, r, ui.muted);
            }
            _ => {
                // A file's card; a picture that cannot be shown is one too.
                p.fill(r, radius, ui.island);
                if file.is_some() {
                    p.ink().tint(r, radius, p.state(open));
                }
                let icon = if width.is_some() {
                    "isle-image"
                } else {
                    "isle-file"
                };
                p.icon(icon, r[0] + 14.0 * s, r[1] + 15.0 * s, 18.0 * s, ui.muted);
                let at = r[0] + 44.0 * s;
                let room = r[2] - 44.0 * s - if over && writable { 48.0 } else { 14.0 } * s;
                let line = [at, r[1] + 5.0 * s, room, 20.0 * s];
                p.text_mid(name, &p.f.task, at, line, ui.text, room);
                let about = match (file, picture) {
                    (None, _) => tr("This file was deleted"),
                    (_, Some(_)) => tr("The picture could not be loaded. Press to open the file"),
                    (Some(file), _) => size_words(file.size),
                };
                let line = [at, r[1] + 24.0 * s, room, 18.0 * s];
                p.text_mid(&about, &p.f.small, at, line, ui.muted, room);
            }
        }
        if file.is_some() {
            p.hit(r, open);
            p.ring_if(open, r, radius);
        } else {
            p.hit(r, Hit::NoteBar);
        }
        if !writable {
            return;
        }
        let d = 30.0 * s;
        let small = r[2] < 120.0 * s;
        let own = buttons.len() as f64 * d;
        let y = r[1]
            + if r[3] < 60.0 * s {
                (r[3] - d) / 2.0
            } else {
                8.0 * s
            };
        let x = if small {
            r[0] + r[2] + 8.0 * s
        } else {
            r[0] + r[2] - own - 8.0 * s
        };
        if over || p.hover == Some(Hit::NoteBar) && file.is_none() {
            p.fill([x, y, own, d], d / 2.0, ui.raised);
        }
        for (i, (hit, icon)) in buttons.into_iter().enumerate() {
            let at = [x + i as f64 * d, y, d, d];
            if over || file.is_none() {
                p.button_small(at, icon, hit);
            } else {
                p.hit_hidden(at, hit);
            }
        }
    }

    // What is pressed and typed.

    /// The note opened to be typed in, its words as they are kept.
    pub(super) fn open_pad(&mut self, note: &str) {
        let mut pad = NoteEdit::new(note);
        pad.changed = false;
        self.pad_from = note.to_owned();
        self.pad = Some(pad);
        self.noted.reveal.set(true);
        self.note_link = false;
        self.note_goal = None;
    }

    /// What was typed in the note so far, into its task.
    pub(super) fn save_pad(&mut self) {
        self.meet_note();
        if let Some(pad) = &mut self.pad
            && std::mem::take(&mut pad.changed)
            && let Side::Task(id) = self.side
            && self.board.task_writable(id)
        {
            let note = pad.write();
            if let Some(task) = self.board.task_mut(id) {
                task.note = note;
                self.pad_from.clone_from(&task.note);
            }
        }
    }

    /// The open note changed elsewhere meanwhile: what came goes into it, beside what is being typed.
    pub(super) fn meet_note(&mut self) {
        let Side::Task(id) = self.side else {
            return;
        };
        let (Some(pad), Some(task)) = (&mut self.pad, self.board.task(id)) else {
            return;
        };
        if task.note == self.pad_from {
            return;
        }
        let base = std::mem::replace(&mut self.pad_from, task.note.clone());
        // The same but for the spaces at its end, which the hub may take off.
        if task.note.trim_end() == base.trim_end() {
            return;
        }
        if pad.changed {
            let (met, both) = crate::note_edit::meet(&base, &pad.write(), &task.note);
            pad.replace(&met);
            pad.changed = true;
            if both {
                self.toast = Some(tr(
                    "This note was changed on another device too. Both versions are kept: remove what is not needed.",
                ));
            }
        } else {
            pad.replace(&task.note);
        }
    }

    /// The note changed: kept a moment after the last letter, the caret in sight.
    pub(super) fn note_typed(&mut self) {
        self.noted.reveal.set(true);
        self.note_goal = None;
        if self.pad.as_ref().is_some_and(|pad| pad.changed) {
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::SetTimer(
                    Some(self.hwnd),
                    NOTE_TIMER,
                    900,
                    None,
                );
            }
        }
    }

    pub(super) fn note_at(&self, x: f64, y: f64) -> Option<usize> {
        self.noted.at(x, y)
    }

    /// Something changed in the note without typing in it: a box ticked, a picture made smaller.
    fn change_note(&mut self, change: impl FnOnce(&mut NoteEdit)) {
        let Side::Task(id) = self.side else {
            return;
        };
        if !self.board.task_writable(id) {
            return;
        }
        if self.edit == Some(Edit::Note)
            && let Some(pad) = &mut self.pad
        {
            change(pad);
            self.note_typed();
            return;
        }
        if let Some(task) = self.board.task_mut(id) {
            let mut pad = NoteEdit::new(&task.note);
            change(&mut pad);
            task.note = pad.write();
        }
    }

    /// The thing on line `line`: its file's id and name, and whether it is a picture.
    fn note_thing_at(&self, line: usize) -> Option<(String, String, bool)> {
        let Side::Task(id) = self.side else {
            return None;
        };
        let read;
        let note = match &self.pad {
            Some(pad) if self.edit == Some(Edit::Note) => &pad.note,
            _ => {
                read = Note::read(&self.board.task(id)?.note);
                &read
            }
        };
        match &note.paras.get(line)?.kind {
            Line::Picture(id, name, _) => Some((id.clone(), name.clone(), true)),
            Line::File(id, name) => Some((id.clone(), name.clone(), false)),
            _ => None,
        }
    }

    /// A press on one of the note's own; whether it was.
    pub(super) fn note_press(&mut self, hit: Hit) -> bool {
        match hit {
            Hit::NoteBar | Hit::NoteAddress => {}
            Hit::NoteCheck(line) => self.change_note(|pad| pad.tick(line)),
            Hit::NoteTake(line) => self.change_note(|pad| pad.take_out(line)),
            Hit::NoteSize(line, more) => self.change_note(|pad| {
                if let Some(Line::Picture(.., now)) = pad.note.paras.get(line).map(|p| &p.kind) {
                    let all = [25u8, 50, 75, 100];
                    let at = all.iter().position(|w| w >= now).unwrap_or(3);
                    let to = if more { (at + 1).min(3) } else { at.max(1) - 1 };
                    pad.resize(line, all[to]);
                }
            }),
            Hit::NoteOpen(line) => {
                if let Some((id, name, picture)) = self.note_thing_at(line) {
                    self.open_kept(&id, &name, picture);
                }
            }
            Hit::NoteLink(i) => {
                let link = self.noted.links.borrow().get(i).cloned();
                if let Some(link) = link
                    && !super::super::ask_for_task(&link)
                {
                    super::super::notifications::open_link(&link);
                }
            }
            Hit::NoteTable(what) => {
                if let Some(pad) = &mut self.pad {
                    pad.change_table(what);
                }
                self.note_typed();
            }
            Hit::NoteTool(tool) => self.use_tool(tool),
            Hit::NoteAddressSave => self.save_address(),
            Hit::NoteAddressClose => self.note_link = false,
            Hit::Viewer(what) => self.view_press(what),
            _ => return false,
        }
        true
    }

    fn use_tool(&mut self, tool: Tool) {
        if self.edit != Some(Edit::Note) {
            self.activate(Hit::Note, false);
        }
        self.focus = Some(Hit::Note);
        let Some(pad) = &mut self.pad else {
            return;
        };
        match tool {
            Tool::Undo => {
                pad.undo();
            }
            Tool::Redo => {
                pad.redo();
            }
            Tool::Heading(level) => pad.make(&Line::Heading(level)),
            Tool::Mark(mark) => pad.mark(mark),
            Tool::Plain => pad.clear_marks(),
            Tool::Bullet => pad.make(&Line::Bullet),
            Tool::Number => pad.make(&Line::Number(1, true)),
            Tool::Check => pad.make(&Line::Check(false)),
            Tool::Quote => pad.make(&Line::Quote),
            // Words in a line as code; whole lines as a block of it.
            Tool::Code => {
                let chosen = pad.selection();
                let lines = pad.line_of(chosen.start) != pad.line_of(chosen.end);
                if !chosen.is_empty() && !lines {
                    pad.mark(CODE);
                } else {
                    pad.make(&Line::Code(String::new(), true));
                }
            }
            Tool::Link => {
                self.text = pad.link_here().unwrap_or_default().to_owned();
                self.note_link = true;
                return;
            }
            Tool::Table => {
                pad.insert_table(3, 3);
            }
            Tool::Rule => {
                pad.insert(Line::Rule);
            }
            Tool::File => {
                if let Side::Task(id) = self.side
                    && self.board.online
                {
                    self.wants_pick = Some(Pick::Attach(id, true));
                }
                return;
            }
        }
        self.note_typed();
    }

    fn save_address(&mut self) {
        let to = std::mem::take(&mut self.text);
        let taken = self.pad.as_mut().is_none_or(|pad| pad.set_link(&to));
        if taken {
            self.note_link = false;
            self.note_typed();
        } else {
            self.text = to;
            self.toast = Some(tr("This address can\u{2019}t be opened. Check it"));
        }
    }

    /// A letter for the note; whether it is being typed in.
    pub(super) fn note_letter(&mut self, c: char) -> bool {
        if self.edit != Some(Edit::Note) || self.note_link {
            return false;
        }
        if let Some(pad) = &mut self.pad
            && !pad.typed(c.encode_utf8(&mut [0; 4]))
        {
            self.toast = Some(tr("The note is as long as it can be"));
        }
        self.note_typed();
        true
    }

    /// A key for the note being typed in; whether it took it.
    pub(super) fn note_key(&mut self, vk: u16, shift: bool, control: bool) -> bool {
        if self.edit != Some(Edit::Note) {
            return false;
        }
        if self.note_link {
            if vk == VK_RETURN.0 {
                self.save_address();
                return true;
            }
            return false;
        }
        let alt = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x12) } < 0;
        if control && !alt {
            let tool = match (vk, shift) {
                (0x42, false) => Some(Tool::Mark(BOLD)),
                (0x49, false) => Some(Tool::Mark(ITALIC)),
                (0x55, false) => Some(Tool::Mark(UNDER)),
                (0x58, true) => Some(Tool::Mark(STRIKE)),
                (0x48, true) => Some(Tool::Mark(HIGH)),
                (0x4B, false) => Some(Tool::Link),
                (0x38, true) => Some(Tool::Bullet),
                (0x37, true) => Some(Tool::Number),
                (0x39, true) => Some(Tool::Check),
                _ => None,
            };
            if let Some(tool) = tool {
                self.use_tool(tool);
                return true;
            }
        }
        if vk == VK_RETURN.0 && !control {
            if let Some(pad) = &mut self.pad {
                pad.enter();
            }
            self.note_typed();
            return true;
        }
        if vk == VK_TAB.0 && !control {
            let took = self.pad.as_mut().is_some_and(|pad| pad.tab(shift));
            if took {
                self.note_typed();
            }
            return took;
        }
        // A picture copied, as a screenshot is.
        if super::super::field::pasting(self.hwnd, vk)
            && let Side::Task(id) = self.side
            && let Some(path) = super::super::shelf::clipboard::copied_picture(self.hwnd)
        {
            let path = path.to_string_lossy().into_owned();
            return self.attach(id, vec![path], true);
        }
        let Some((key, control, shift)) = super::super::field::typing_key(self.hwnd, vk) else {
            return false;
        };
        if matches!(key, Key::Up | Key::Down) && !control {
            self.note_line_step(key == Key::Down, shift);
            return true;
        }
        let Some(pad) = &mut self.pad else {
            return false;
        };
        match key {
            Key::Left => pad.step(false, control, shift),
            Key::Right => pad.step(true, control, shift),
            Key::Home => pad.home(control, shift),
            Key::End => pad.end(control, shift),
            Key::Back => {
                pad.erase(true, control);
            }
            Key::Delete if shift && !control => {
                self.note_copy(true);
            }
            Key::Delete => {
                pad.erase(false, control);
            }
            Key::All => pad.all(),
            Key::Copy => self.note_copy(false),
            Key::Cut => self.note_copy(true),
            Key::Undo => {
                pad.undo();
            }
            Key::Redo => {
                pad.redo();
            }
            Key::Paste(_) => {
                // What was copied from a note comes back as it looked.
                let words = clipboard(self.hwnd).unwrap_or_default();
                let taken = match &self.pad_copy {
                    Some((same, piece)) if *same == words => pad.paste(piece),
                    _ => words.is_empty() || pad.paste_words(&words),
                };
                if !taken {
                    self.toast = Some(tr("The note is as long as it can be"));
                }
            }
            Key::Up | Key::Down => return false,
        }
        self.note_typed();
        true
    }

    fn note_copy(&mut self, cut: bool) {
        if let Some(pad) = &mut self.pad
            && let Some((words, piece)) = pad.copy()
        {
            set_clipboard(self.hwnd, &words);
            self.pad_copy = Some((words, piece));
            if cut {
                pad.cut();
            }
        }
    }

    /// Up or Down: the line above or below as it is seen, as far across as the caret was.
    fn note_line_step(&mut self, down: bool, extend: bool) {
        let Some(pad) = &mut self.pad else {
            return;
        };
        let Some((x, y, tall)) = self.noted.caret(pad.caret) else {
            return;
        };
        let goal = self.note_goal.unwrap_or(x);
        let mut gap = 4.0;
        // Past the room between lines, to the first that is not this one.
        let to = loop {
            let at = if down { y + tall + gap } else { y - gap };
            let to = self.noted.at(goal, at);
            let moved = to.and_then(|to| self.noted.caret(to));
            match (to, moved) {
                (Some(to), Some((_, top, _)))
                    if (top > y + 1.0) == down && (top - y).abs() > 1.0 =>
                {
                    break Some(to);
                }
                _ if gap > 400.0 => break None,
                _ => gap += 8.0,
            }
        };
        match to {
            Some(to) => pad.place(to, extend),
            None if down => pad.end(true, extend),
            None => pad.home(true, extend),
        }
        self.noted.reveal.set(true);
        self.note_goal = Some(goal);
    }

    /// The button went down on the note's words: the caret goes there; twice on a word, it is chosen.
    pub(super) fn note_pressed(&mut self, x: f64, y: f64) {
        let at = self.note_at(x, y);
        if self.edit != Some(Edit::Note) {
            self.activate(Hit::Note, false);
        }
        self.focus = Some(Hit::Note);
        // Nothing moves from under the pointer before the button is let go.
        self.noted.reveal.set(false);
        self.note_link = false;
        self.note_goal = None;
        let shift = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) } < 0;
        let near = self.note_click.filter(|(when, px, py, _)| {
            when.elapsed().as_millis()
                <= unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() }
                    as u128
                && (x - px).abs().max((y - py).abs()) <= 4.0 * self.scale()
        });
        let clicks = near.map_or(1, |(.., n)| n % 3 + 1);
        self.note_click = Some((Instant::now(), x, y, clicks));
        if let Some(pad) = &mut self.pad {
            let at = at.unwrap_or(pad.note.text.len());
            match clicks {
                1 => pad.place(at, shift),
                n => pad.choose(at, n == 3),
            }
            // Chosen by clicks, it stays so as the button goes up.
            self.selecting = clicks == 1;
        }
    }

    /// The pointer went on with the button held.
    pub(super) fn note_dragged(&mut self, x: f64, y: f64) {
        if let (Some(at), Some(pad)) = (self.noted.at(x, y), &mut self.pad) {
            pad.place(at, true);
            self.noted.reveal.set(true);
        }
    }

    /// After a drawing: whether to draw again, for the caret to be in sight or a part that became shorter.
    pub fn settle_sight(&mut self) -> bool {
        let before = (self.panel_scroll, self.talk_scroll, self.scroll);
        // The page shorter than where it was left, or than before something went from it.
        self.scroll = self.scroll.min(self.most_scroll.get());
        self.panel_scroll = self.panel_scroll.min(self.most_panel.get());
        self.talk_scroll = self.talk_scroll.min(self.most_talk.get());
        if self.noted.reveal.take()
            && self.edit == Some(Edit::Note)
            && let Some(pad) = &self.pad
            && let Some((_, top, tall)) = self.noted.caret(pad.caret)
        {
            let [from, to] = self.noted.sight.get();
            let room = (8.0 * self.scale()).min((to - from) / 4.0);
            let under = (top + tall.min(to - from) + room - to).max(0.0);
            // A short note is brought in sight with its tools, as far as the caret stays in it.
            let sheet = self.noted.sheet.get();
            let panel = self.panel_rect.get();
            let whole = (sheet[1] + sheet[3] + room - panel[1] - panel[3]).min(top - from - room);
            let under = if self.full_task() {
                under
            } else {
                under.max(whole)
            };
            let over = (from + room - top).max(0.0);
            let to = self.panel_scroll + if over > 0.0 { -over } else { under };
            self.panel_scroll = to.clamp(0.0, self.most_panel.get().max(self.panel_scroll));
        }
        before != (self.panel_scroll, self.talk_scroll, self.scroll)
    }

    /// The pictures shown for the first time, to be fetched.
    pub fn pictures_wanted(&self) -> Vec<(String, String)> {
        self.noted.pictures.take_wanted()
    }

    /// The hub is back: what could not be fetched is asked for again.
    pub fn pictures_again(&self) {
        self.noted.pictures.again();
    }

    // Files.

    /// A file put on the task `task` for its note: shown in its words, where the caret is or at their end.
    pub fn file_came(&mut self, one: &crate::uploads::Upload, file: planner::Attachment) {
        let task = one.task.as_str();
        let open = matches!(self.side, Side::Task(id) if self.board.task_by_hub(task) == Some(id));
        // In the open card it is there to be seen: no more "Sending".
        self.toast =
            (!open).then(|| format!("{} \u{201C}{}\u{201D}", tr("File added:"), file.name));
        if !one.note {
            return;
        }
        if self.edit == Some(Edit::Note)
            && let Some(id) = self.board.task_by_hub(task)
            && self.side == Side::Task(id)
            && let Some(pad) = &mut self.pad
        {
            pad.insert(line_of(&file));
            if let Some(task) = self.board.task_mut(id)
                && !task.attachments.iter().any(|a| a.id == file.id)
            {
                task.attachments.push(file);
            }
            self.note_typed();
            return;
        }
        Self::put_in_note(&mut self.board, task, file);
    }

    /// The same where the note is not being typed in.
    pub fn put_in_note(board: &mut Board, task: &str, file: planner::Attachment) {
        let Some(task) = board.task_by_hub(task).and_then(|id| board.task_mut(id)) else {
            return;
        };
        let mut pad = NoteEdit::new(&task.note);
        pad.end(true, false);
        pad.insert(line_of(&file));
        task.note = pad.write();
        if !task.attachments.iter().any(|a| a.id == file.id) {
            task.attachments.push(file);
        }
    }

    /// A file of the task opened: a picture here, over the whole window, and the rest as Windows opens them.
    pub(super) fn open_kept(&mut self, id: &str, name: &str, picture: bool) {
        let Side::Task(task) = self.side else {
            return;
        };
        let Some(task) = self.board.task(task) else {
            return;
        };
        if !picture {
            let words = format!("{} \u{201C}{name}\u{201D}\u{2026}", tr("Opening"));
            self.toast = Some(words);
            self.board.asks.push(Ask::Open {
                id: id.to_owned(),
                name: name.to_owned(),
            });
            return;
        }
        // As they stand in the note, then the rest of the task's.
        let there = |id: &str| task.attachments.iter().any(|a| a.id == id);
        let mut all: Vec<(String, String)> = Vec::new();
        let note = Note::read(&task.note);
        let noted = note.paras.iter().filter_map(|para| match &para.kind {
            Line::Picture(id, name, _) if there(id) => Some((id.clone(), name.clone())),
            _ => None,
        });
        let kept = task
            .attachments
            .iter()
            .filter(|a| note_pictures::shown(&a.mime))
            .map(|a| (a.id.clone(), a.name.clone()));
        for one in noted.chain(kept) {
            if !all.iter().any(|(id, _)| *id == one.0) {
                all.push(one);
            }
        }
        let at = all.iter().position(|(own, _)| own == id);
        if at.is_none() {
            all.insert(0, (id.to_owned(), name.to_owned()));
        }
        self.finish_edit(true);
        self.viewer = Viewer {
            all,
            at: at.unwrap_or(0),
            zoom: 1.0,
            ..Viewer::default()
        };
        self.over_from = self.focus;
        self.over = Some(Over::Viewer);
        self.focus = Some(Hit::Viewer(Viewing::Close));
    }

    fn view_press(&mut self, what: Viewing) {
        match what {
            Viewing::Picture => {}
            Viewing::Close => self.close_over(false),
            Viewing::Turn(next) => {
                let count = self.viewer.all.len().max(1);
                let step = if next { 1 } else { count - 1 };
                self.viewer.at = (self.viewer.at + step) % count;
                self.viewer.zoom = 1.0;
                self.viewer.moved = (0.0, 0.0);
            }
            Viewing::Zoom(more) => {
                self.view_zoom(if more { 1.5 } else { 1.0 / 1.5 });
            }
            Viewing::Open | Viewing::Save => {
                if let Some((id, name)) = self.viewer.all.get(self.viewer.at).cloned() {
                    let open = what == Viewing::Open;
                    let words = if open {
                        "Opening"
                    } else {
                        "Saving to Downloads:"
                    };
                    self.toast = Some(format!("{} \u{201C}{name}\u{201D}\u{2026}", tr(words)));
                    self.board.asks.push(if open {
                        Ask::Open { id, name }
                    } else {
                        Ask::Save { id, name }
                    });
                }
            }
        }
    }

    fn view_zoom(&mut self, by: f64) -> bool {
        let before = self.viewer.zoom;
        let viewer = &mut self.viewer;
        viewer.zoom = (viewer.zoom * by).clamp(1.0, 8.0);
        if viewer.zoom < 1.02 {
            viewer.zoom = 1.0;
        }
        let k = viewer.zoom / before;
        viewer.moved = (viewer.moved.0 * k, viewer.moved.1 * k);
        before != viewer.zoom
    }

    pub(super) fn view_wheel(&mut self, step: f64) -> bool {
        self.view_zoom(1.0 + (step / self.scale() / 48.0).clamp(-3.0, 3.0) * 0.14)
    }

    /// The picture held and moved.
    pub(super) fn view_drag(&mut self, start: bool, x: f64, y: f64) {
        let viewer = &mut self.viewer;
        if start {
            viewer.from = viewer.moved;
            return;
        }
        let room = viewer.room.get();
        viewer.moved = (
            (viewer.from.0 + x - self.press_at.0).clamp(-room.0, room.0),
            (viewer.from.1 + y - self.press_at.1).clamp(-room.1, room.1),
        );
    }

    /// A key while a picture is on the whole window; whether it took it.
    pub(super) fn view_key(&mut self, key: u16) -> bool {
        match key {
            k if k == VK_LEFT.0 => self.view_press(Viewing::Turn(false)),
            k if k == VK_RIGHT.0 => self.view_press(Viewing::Turn(true)),
            0xBB | 0x6B => self.view_press(Viewing::Zoom(true)),
            0xBD | 0x6D => self.view_press(Viewing::Zoom(false)),
            _ => return false,
        }
        true
    }

    /// A picture on the whole window, on black, its name and what can be done with it over it.
    pub(super) fn draw_viewer(&self, p: &Painter) {
        let p = &p.on_island();
        let s = p.s;
        let ui = p.ui;
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        // Under the window's bar, whose buttons stay in the page's own colours.
        let edge = (BAR + 2.0) * s;
        p.ink()
            .black([0.0, edge, w, h - edge + blocks::ISLAND_RADIUS * s]);
        p.hit([0.0, 0.0, w, h], Hit::Viewer(Viewing::Close));
        let viewer = &self.viewer;
        let Some((id, name)) = viewer.all.get(viewer.at) else {
            return;
        };
        let top = edge + 10.0 * s;
        let many = viewer.all.len() > 1;
        let side = if many { 64.0 } else { 24.0 } * s;
        let area = [side, top + 48.0 * s, w - 2.0 * side, h - top - 72.0 * s];
        match self.noted.pictures.get(p.c, id, name) {
            Picture::Ready(bitmap, (pw, ph)) => {
                let (pw, ph) = (f64::from(pw), f64::from(ph));
                // A small picture as large as it is, no more.
                let fit = (area[2] / pw).min(area[3] / ph).min(s.max(1.0)) * viewer.zoom;
                let size = (pw * fit, ph * fit);
                let room = (
                    ((size.0 - area[2]) / 2.0).max(0.0),
                    ((size.1 - area[3]) / 2.0).max(0.0),
                );
                viewer.room.set(room);
                let x = area[0] + (area[2] - size.0) / 2.0 + viewer.moved.0.clamp(-room.0, room.0);
                let y = area[1] + (area[3] - size.1) / 2.0 + viewer.moved.1.clamp(-room.1, room.1);
                let r = [x, y, size.0, size.1];
                p.clip([0.0, top + 44.0 * s, w, h - top - 44.0 * s]);
                let radius = if viewer.zoom > 1.0 { 0.0 } else { 8.0 * s };
                let _ = paint::draw_cover_in(p.c, &bitmap, r, radius, 1.0);
                p.hit(r, Hit::Viewer(Viewing::Picture));
                p.unclip();
            }
            Picture::Waiting => {
                let words = format!("{} {name}\u{2026}", tr("Loading"));
                p.text_center(&words, &p.f.body, area, ui.muted);
            }
            Picture::Failed => {
                let words = tr("The picture could not be loaded");
                p.text_center(&words, &p.f.body, area, ui.muted);
            }
        }
        let d = 36.0 * s;
        let mut right = w - 20.0 * s;
        for (what, icon) in [
            (Viewing::Close, "isle-close-symbolic"),
            (Viewing::Save, "isle-save-symbolic"),
            (Viewing::Open, "isle-open"),
            (Viewing::Zoom(true), "isle-zoom-in"),
            (Viewing::Zoom(false), "isle-zoom-out"),
        ] {
            right -= d;
            p.button_icon([right, top, d, d], icon, Hit::Viewer(what));
            right -= 4.0 * s;
        }
        let line = [24.0 * s, top, right - 36.0 * s, d];
        let mut x = line[0];
        x += p.text_mid(
            name,
            &p.f.nav.strong,
            x,
            line,
            ui.text,
            (line[2] - 90.0 * s).max(40.0),
        ) + 12.0 * s;
        if many {
            let count = format!("{} / {}", viewer.at + 1, viewer.all.len());
            p.text_mid(&count, &p.f.body, x, line, ui.muted, 90.0 * s);
            let y = area[1] + (area[3] - 44.0 * s) / 2.0;
            for (next, icon, x) in [
                (false, "isle-chevron-left-symbolic", 12.0 * s),
                (true, "isle-chevron-right-symbolic", w - 56.0 * s),
            ] {
                let r = [x, y, 44.0 * s, 44.0 * s];
                p.fill(r, blocks::BLOCK_RADIUS * s, p.sheet_ink());
                p.button_icon(r, icon, Hit::Viewer(Viewing::Turn(next)));
            }
        }
        if let Some(words) = &self.toast {
            self.draw_toast(p, words, false);
        }
    }

    pub(super) fn note_tip(hit: Hit) -> Option<&'static str> {
        Some(match hit {
            Hit::NoteTool(tool) => tool.words(),
            Hit::NoteTake(_) => "Remove from the note",
            Hit::NoteSize(_, false) => "Smaller",
            Hit::NoteSize(_, true) => "Larger",
            Hit::NoteAddressClose => "Cancel",
            Hit::Viewer(what) => match what {
                Viewing::Close => "Close",
                Viewing::Save => "Save to Downloads",
                Viewing::Open => "Open in another program",
                Viewing::Zoom(true) => "Zoom in",
                Viewing::Zoom(false) => "Zoom out",
                Viewing::Turn(false) => "Previous picture",
                Viewing::Turn(true) => "Next picture",
                Viewing::Picture => return None,
            },
            _ => return None,
        })
    }
}

#[cfg(test)]
impl TasksWindow {
    /// With an account on a test hub (`onboarding`'s test): a photo put in a task's note goes to the hub, comes into
    /// the words, and is fetched back to be seen there.
    pub fn a_photo_goes_in_a_note(home: &std::path::Path) {
        use super::super::shelf::tests::{picture, run_for};
        use super::super::{App, with_app};
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
        };
        // Waits for the hub: whether `came` within ten seconds.
        let wait = |came: &dyn Fn(&TasksWindow) -> bool| {
            (0..100).any(|_| {
                run_for(100);
                let mut there = false;
                window(&mut |w| there = came(w));
                there
            })
        };
        with_app(App::open_tasks);
        assert!(wait(&|w| w.board.online && !w.board.lists.is_empty()));
        let mut id = 0;
        window(&mut |w| {
            let list = w.capture_list().unwrap();
            id = w.board.add("Витрина", list, 0, None, false).unwrap();
            w.board.task_mut(id).unwrap().note = "# Вот фото\nи что под ним".into();
        });
        with_app(App::tasks_tell);
        // The hub has it once it has said the task back.
        assert!(wait(&|w| w.takes_files(id)));
        run_for(1500);
        let photo = home.join("Витрина (1).jpg");
        std::fs::write(&photo, include_bytes!("testdata/turned.jpg")).unwrap();
        window(&mut |w| {
            w.open_task(id, None);
            w.expanded = true;
            w.activate(Hit::Note, false);
            w.pad.as_mut().unwrap().end(false, false);
            assert!(w.attach(id, vec![photo.to_string_lossy().into_owned()], true));
        });
        with_app(App::tasks_tell);
        assert!(wait(&|w| w
            .pad
            .as_ref()
            .is_some_and(|pad| pad.write().contains("ondaero://file/"))));
        assert!(wait(&|w| {
            let file = &w.board.task(id).unwrap().attachments[0];
            assert_eq!(file.mime, "image/jpeg");
            note_pictures::ready(&file.id)
        }));
        with_app(App::draw_tasks);
        let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd))
            .unwrap()
            .unwrap();
        picture("7-photo", hwnd);
        window(&mut |w| {
            w.finish_edit(true);
            let note = &w.board.task(id).unwrap().note;
            assert!(
                note.contains("![Витрина (1).jpg](ondaero://file/"),
                "{note}"
            );
        });
        with_app(App::tasks_tell);
        run_for(500);
        // A big file let go on its way does not get to the task, and the one after it does.
        let big = home.join("Видео.mp4");
        std::fs::write(&big, vec![7u8; 24 << 20]).unwrap();
        let after = home.join("Смета.txt");
        std::fs::write(&after, "1").unwrap();
        window(&mut |w| {
            w.activate(Hit::UploadStop(0), false);
            let files = [&big, &after].map(|path| path.to_string_lossy().into_owned());
            assert!(w.attach(id, files.into(), false));
        });
        with_app(App::tasks_tell);
        window(&mut |w| {
            let hub = w.board.task(id).unwrap().hub.clone();
            let number = w.board.uploads.of(&hub).next().unwrap().number;
            w.activate(Hit::UploadStop(number), false);
        });
        with_app(App::tasks_tell);
        let named = |w: &TasksWindow, name: &str| {
            let files = &w.board.task(id).unwrap().attachments;
            files.iter().any(|file| file.name == name)
        };
        assert!(wait(
            &|w| named(w, "Смета.txt") && w.board.uploads.is_empty()
        ));
        run_for(1500);
        window(&mut |w| {
            assert!(!named(w, "Видео.mp4"));
            // Taken off after a yes.
            w.activate(Hit::FileRemove(0), false);
            w.activate(Hit::DialogYes, false);
        });
        with_app(App::tasks_tell);
        assert!(wait(&|w| !named(w, "Витрина (1).jpg")));
    }

    /// A card put in the finished column is done at the test hub too, and open again out of it.
    pub fn a_card_is_done_by_its_column(title: &str) {
        use super::super::shelf::tests::run_for;
        use super::super::{App, with_app};
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
        };
        let mut ids = [0; 2];
        window(&mut |w| {
            let list = w.capture_list().unwrap();
            for name in ["Сделать", "В работе", "Готово"] {
                assert!(w.board.add_column(list, name));
            }
            ids = ["in", "out"].map(|end| {
                let title = format!("{title} {end}");
                w.board.add(&title, list, 0, None, false).unwrap()
            });
        });
        let tell = || {
            with_app(App::tasks_tell);
            run_for(1500);
        };
        tell();
        window(&mut |w| {
            for id in ids {
                let list = w.board.task(id).unwrap().list;
                let last = w.board.list(list).unwrap().columns.len() - 1;
                assert_eq!(w.board.put_in_column(id, last), Some(true));
            }
        });
        tell();
        window(&mut |w| assert_eq!(w.board.put_in_column(ids[1], 0), Some(false)));
        tell();
        window(&mut |w| assert!(w.board.task(ids[0]).unwrap().done));
    }

    /// The first task made here; then a browser (told of in a file) signs in with the same e-mail, is allowed here once
    /// its number is the same, sees the task, and a task made there comes here.
    pub fn a_second_device_comes(home: &std::path::Path, email: &str) {
        use super::super::shelf::tests::{picture, run_for};
        use super::super::{App, with_app};
        use crate::onboarding::Act;
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
        };
        run_for(900);
        window(&mut |w| {
            let list = w.capture_list().unwrap();
            w.board.add("Первая задача", list, 0, None, false).unwrap();
            w.go(View::MyDay);
        });
        with_app(App::tasks_tell);
        run_for(1500);
        if let Some(hwnd) = with_app(|app| app.shell.as_ref().map(|s| s.hwnd)).unwrap() {
            picture("7-empty-day", hwnd);
        }
        std::fs::write(home.join("second"), email).unwrap();
        let asked = (0..300).any(|_| {
            run_for(100);
            !crate::panel::hub_note().approvals.is_empty()
        });
        assert!(asked, "nobody asked to come in");
        let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd))
            .unwrap()
            .unwrap();
        run_for(900);
        picture("7-second-asks", hwnd);
        let check = crate::panel::hub_note().approvals[0].check.clone();
        std::fs::write(home.join("check"), check).unwrap();
        super::super::onboarding::press(Act::Allow);
        let came = (0..300).any(|_| {
            run_for(100);
            let mut there = false;
            window(&mut |w| there = w.board.tasks.iter().any(|t| t.title == "Задача с сайта"));
            there
        });
        assert!(came, "the browser's task did not come");
        picture("8-second-in", hwnd);
    }

    /// A space the same person hides on the web leaves this window; brought back and left out of All tasks here, it is
    /// so there. Its task keeps its reminder and who has it all along.
    pub fn what_the_web_hides_is_hidden(home: &std::path::Path) {
        use super::super::shelf::tests::{picture, run_for};
        use super::super::{App, with_app};
        use crate::visibility::{Kind as What, Switch};
        const SPACE: &str = "Склад на Подоле";
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
        };
        let wait = |what: &str, is: &dyn Fn(&mut TasksWindow) -> bool| {
            let came = (0..250).any(|_| {
                run_for(100);
                let mut so = false;
                window(&mut |w| so = is(w));
                so
            });
            assert!(came, "{what}");
        };
        let space = |w: &TasksWindow| {
            let space = w.board.spaces.iter().find(|s| s.name == SPACE);
            space.map(|s| s.id.clone())
        };
        let task = |w: &TasksWindow| {
            let task = w.board.tasks.iter().find(|t| t.title == "Сверить остатки");
            task.cloned()
        };
        std::fs::write(home.join("hiding"), "go").unwrap();
        wait("no space came", &|w| {
            space(w).is_some() && task(w).is_some_and(|t| t.remind.is_some())
        });
        let mut before = None;
        window(&mut |w| {
            assert!(w.board.seen.is_some());
            w.go(View::All);
            before = task(w);
            assert!(w.visible_task(before.as_ref().unwrap(), now().day));
        });
        std::fs::write(home.join("hide"), "go").unwrap();
        wait("still in sight", &|w| {
            space(w).is_some_and(|id| w.board.space_hidden(&id))
        });
        with_app(App::draw_tasks);
        let hwnd = with_app(|app| app.tasks_window.as_ref().unwrap().hwnd).unwrap();
        run_for(600);
        picture("vis-hidden", hwnd);
        window(&mut |w| {
            assert!(!w.visible_task(before.as_ref().unwrap(), now().day));
            // Whoever it is assigned to still finds it among their own.
            assert_eq!(task(w), before);
            let id = space(w).unwrap();
            w.board.turn_seen(What::Space, &id, Switch::Hidden, false);
            w.board.turn_seen(What::Space, &id, Switch::InAll, false);
        });
        with_app(App::tasks_tell);
        std::fs::write(home.join("back"), "go").unwrap();
        wait("the hub did not answer", &|w| {
            w.board.seen_told() && !w.board.space_hidden(&space(w).unwrap())
        });
        wait("the web did not see it", &|_| home.join("seen").exists());
        window(&mut |w| assert_eq!(task(w), before));
    }

    /// Out of the space joined above with the page of its list open, back in by a new invitation, then off a board shared
    /// alone. The other side (files tell it) sees that the work stays, with nobody gone on it.
    pub fn a_space_and_a_board_are_left(home: &std::path::Path) {
        use super::super::shelf::tests::{picture, run_for};
        use super::super::{App, with_app};
        const SPACE: &str = "Пекарня на Садовой";
        const BOARD: &str = "Меню на февраль";
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
        };
        let wait = |what: &str, came: &dyn Fn(&TasksWindow) -> bool| {
            let there = (0..250).any(|_| {
                run_for(100);
                let mut there = false;
                window(&mut |w| there = came(w));
                there
            });
            assert!(there, "{what}");
        };
        let named = |w: &TasksWindow, name: &str| {
            let spaces = w.board.shared_spaces();
            let all: Vec<_> = (0..spaces.len())
                .filter(|i| spaces[*i].name == name)
                .collect();
            assert!(all.len() < 2, "{name} twice");
            all.first().copied()
        };
        let hwnd = with_app(|app| app.tasks_window.as_ref().unwrap().hwnd).unwrap();
        let leave = |name: &str, shot: &str| {
            window(&mut |w| {
                let i = named(w, name).unwrap();
                let id = w.board.shared_spaces()[i].id.clone();
                let list = w.board.lists.iter().find(|l| l.space == id).unwrap().id;
                w.go(View::List(list));
                w.activate(Hit::LeaveSpace(i), false);
                assert_eq!(w.focus, Some(Hit::DialogNo), "Enter does not leave");
            });
            with_app(App::draw_tasks);
            run_for(700);
            picture(shot, hwnd);
            window(&mut |w| w.activate(Hit::DialogYes, false));
            with_app(App::tasks_tell);
            wait("still in", &|w| {
                named(w, name).is_none() && w.toast.is_some()
            });
            run_for(300);
            window(&mut |w| {
                assert!(w.dialog.is_none() && w.team_request.is_none());
                assert!(!matches!(w.view, View::List(l) if w.board.list(l).is_none()));
            });
            with_app(App::draw_tasks);
            run_for(700);
            picture(&format!("{shot}-done"), hwnd);
        };
        std::fs::write(home.join("assign"), "").unwrap();
        wait("no task came", &|w| {
            let mine = |t: &planner::Task| {
                t.title == "Заказать муку" && t.assignees == [w.board.me.0.clone()]
            };
            w.board.tasks.iter().any(mine)
        });
        leave(SPACE, "14-leave");
        window(&mut |w| assert!(w.board.tasks.iter().all(|t| t.title != "Заказать муку")));
        std::fs::write(home.join("left"), "").unwrap();
        wait("no new invitations", &|w| w.board.invites.items.len() == 2);
        for left in [1, 0] {
            window(&mut |w| w.activate(Hit::AcceptInvite(0), false));
            with_app(App::tasks_tell);
            wait("not accepted", &|w| w.board.invites.items.len() == left);
        }
        wait("not back in", &|w| {
            named(w, SPACE).is_some() && w.board.lists.iter().any(|l| l.name == BOARD)
        });
        let mut board = String::new();
        window(&mut |w| {
            let list = w.board.lists.iter().find(|l| l.name == BOARD).unwrap();
            board = w.board.space_name(&list.space);
            assert!(list.space.starts_with("board:"));
        });
        leave(&board, "15-leave-board");
        window(&mut |w| {
            assert!(named(w, SPACE).is_some());
            assert!(w.board.lists.iter().all(|l| l.name != BOARD));
        });
        std::fs::write(home.join("left-board"), "").unwrap();
        assert!((0..100).any(|_| {
            run_for(100);
            home.join("all-well").exists()
        }));
    }

    /// A viewer on one board is then asked into its whole space as an editor: the space is there once, with its board
    /// and the task, and another space of the same name stays another one. So it is after connecting again.
    pub fn a_guest_joins_the_whole_space(home: &std::path::Path) {
        use super::super::shelf::tests::{picture, run_for};
        use super::super::{App, with_app};
        const SPACE: &str = "Склад";
        const BOARD: &str = "Меню на февраль";
        const TASK: &str = "Сверить меню";
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
        };
        let wait = |what: &str, came: &dyn Fn(&TasksWindow) -> bool| {
            let there = (0..250).any(|_| {
                run_for(100);
                let mut there = false;
                window(&mut |w| there = came(w));
                there
            });
            assert!(there, "{what}");
        };
        let accept = || {
            window(&mut |w| w.activate(Hit::AcceptInvite(0), false));
            with_app(App::tasks_tell);
            wait("not accepted", &|w| w.board.invites.items.is_empty());
        };
        let hwnd = with_app(|app| app.tasks_window.as_ref().unwrap().hwnd).unwrap();
        std::fs::write(home.join("guest"), "").unwrap();
        wait("no board's invitation", &|w| {
            w.board.invites.items.len() == 1
        });
        accept();
        wait("no board", &|w| {
            let list = w.board.lists.iter().find(|l| l.name == BOARD);
            list.is_some_and(|l| l.space.starts_with("board:") && !w.board.writable(l.id))
                && w.board.tasks.iter().any(|t| t.title == TASK)
        });
        let mut old = String::new();
        window(&mut |w| {
            let list = w.board.lists.iter().find(|l| l.name == BOARD).unwrap();
            old = list.space.clone();
            let id = list.id;
            w.go(View::List(id));
        });
        for invited in ["whole", "twin"] {
            std::fs::write(home.join(invited), "").unwrap();
            wait("no space's invitation", &|w| {
                w.board.invites.items.len() == 1
            });
            accept();
        }
        let count = |w: &TasksWindow| {
            let spaces = w.board.spaces.iter();
            spaces.filter(|s| s.name == SPACE).count()
        };
        wait("the spaces did not come", &|w| count(w) == 2);
        let well = |w: &TasksWindow| {
            let list = w.board.lists.iter().find(|l| l.name == BOARD);
            count(w) == 2
                && w.board.spaces.iter().all(|s| s.id != old)
                && w.board.members.iter().all(|m| m.space != old)
                && list.is_some_and(|l| {
                    w.board.space_name(&l.space) == SPACE
                        && w.board.role(&l.space) == "editor"
                        && w.board.writable(l.id)
                        && w.board
                            .tasks
                            .iter()
                            .any(|t| t.title == TASK && t.list == l.id)
                })
        };
        wait("seen twice, or something is gone", &well);
        window(&mut |w| {
            let list = w.board.lists.iter().find(|l| l.name == BOARD).unwrap().id;
            assert_eq!(w.view, View::List(list), "the open page stays");
        });
        with_app(App::draw_tasks);
        run_for(700);
        picture("16-once", hwnd);
        std::fs::write(home.join("well"), "").unwrap();
        run_for(1500);
        window(&mut |w| assert!(well(w)));
        picture("16-once-more", hwnd);
    }

    /// This person's own space: somebody from another one is invited, may only look, then is taken out and their work
    /// handed on, and comes back; an invitation mailed is taken back. The web says what it sees of each.
    pub fn a_member_is_managed(home: &std::path::Path) {
        use super::super::shelf::tests::{picture, run_for};
        use super::super::{App, with_app};
        const SPACE: &str = "Кондитерская";
        const TASK: &str = "Испечь торт";
        const MAILED: &str = "nobody@example.invalid";
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
        };
        let wait = |what: &str, came: &dyn Fn(&TasksWindow) -> bool| {
            let there = (0..250).any(|_| {
                run_for(100);
                let mut there = false;
                window(&mut |w| there = came(w));
                there
            });
            let mut seen = String::new();
            window(&mut |w| {
                let space = w.board.spaces.iter().find(|s| s.name == SPACE);
                let task = w.board.tasks.iter().find(|t| t.title == TASK);
                let of = task.map(|t| (&t.hub, &t.assignees, w.board.marks(t)));
                let here = |m: &&planner::Member| space.is_some_and(|s| s.id == m.space);
                let members: Vec<_> = w.board.members.iter().filter(here).collect();
                seen = format!("online {}, {of:?}, {members:?}", w.board.online);
            });
            assert!(there, "{what}: {seen}");
        };
        let hwnd = with_app(|app| app.tasks_window.as_ref().unwrap().hwnd).unwrap();
        let shot = |name: &str| {
            with_app(App::draw_tasks);
            run_for(700);
            picture(name, hwnd);
        };
        let press = |hit: Hit| {
            window(&mut |w| w.activate(hit, false));
            with_app(App::tasks_tell);
        };
        let of = |w: &TasksWindow| {
            let space = w.board.spaces.iter().find(|s| s.name == SPACE);
            space.map(|s| s.id.clone())
        };
        let list = |w: &TasksWindow| {
            let space = of(w)?;
            let list = w.board.lists.iter().find(|l| l.space == space);
            list.map(|l| (l.id, l.hub.clone()))
        };
        let member = |w: &TasksWindow| {
            let (space, me) = (of(w)?, w.board.me.0.clone());
            let of = |m: &&planner::Member| m.space == space && m.person != me;
            w.board
                .members
                .iter()
                .find(of)
                .map(|m| (m.person.clone(), m.role.clone()))
        };
        let quiet = |w: &TasksWindow| w.team_request.is_none() && w.mailed_ask.is_none();
        window(&mut |w| {
            w.start_edit(Edit::NewWorkspace, SPACE.into());
            w.commit();
        });
        with_app(App::tasks_tell);
        wait("no space of their own", &|w| of(w).is_some());
        window(&mut |w| {
            let space = of(w).unwrap();
            if list(w).is_none() {
                w.board.add_to_space(&space, "Заказы").unwrap();
            }
        });
        with_app(App::tasks_tell);
        wait("no list", &|w| list(w).is_some_and(|l| !l.1.is_empty()));
        // Invited as somebody known from another space.
        let invite = || {
            window(&mut |w| {
                let id = list(w).unwrap().0;
                let person = w.board.members.iter().find(|m| m.name.starts_with("Анна"));
                let person = person.unwrap().person.clone();
                w.open_team(id, false, true);
                w.recipient = Some(person);
                w.activate(Hit::SendInvite, false);
            });
            with_app(App::tasks_tell);
            wait("not invited", &|w| quiet(w) && w.over.is_none());
        };
        invite();
        std::fs::write(home.join("member"), "").unwrap();
        wait("no member", &|w| {
            member(w).is_some_and(|m| m.1 == "editor")
                && w.board
                    .tasks
                    .iter()
                    .any(|t| t.title == TASK && !t.assignees.is_empty())
        });
        // Its priority goes to the hub, which says it back to every device.
        let urgent = |w: &TasksWindow| {
            let task = w.board.tasks.iter().find(|t| t.title == TASK).unwrap();
            (task.id, task.hub.clone(), w.board.marks(task).0)
        };
        window(&mut |w| {
            let (id, ..) = urgent(w);
            w.board.prioritize(id, Some(1));
        });
        with_app(App::tasks_tell);
        window(&mut |w| {
            assert_eq!(urgent(w).2, Some(1));
        });
        wait("the hub did not take the priority", &|w| {
            urgent(w).2 == Some(1) && !w.board.marks_wait()
        });
        let mut anchor = 0;
        window(&mut |w| {
            anchor = list(w).unwrap().0;
            w.go(View::List(anchor));
            w.open_team(anchor, false, true);
            w.start_edit(Edit::InviteEmail(anchor), MAILED.into());
            w.activate(Hit::SendInvite, false);
        });
        with_app(App::tasks_tell);
        wait("not mailed", &|w| quiet(w) && w.over.is_none());
        window(&mut |w| w.open_team(anchor, false, false));
        with_app(App::tasks_tell);
        wait("the mailed one is not listed", &|w| {
            w.line_count(anchor) == 3
        });
        shot("15-people");
        press(Hit::TeamLine(2));
        shot("15-invited");
        press(Hit::MemberOut);
        wait("not taken back", &|w| quiet(w) && w.line_count(anchor) == 2);
        let line = || {
            let mut at = 0;
            window(&mut |w| {
                let space = of(w).unwrap();
                let here = w.board.members.iter().filter(|m| m.space == space);
                at = here
                    .enumerate()
                    .find(|(_, m)| m.person != w.board.me.0)
                    .unwrap()
                    .0;
            });
            Hit::TeamLine(at)
        };
        press(line());
        press(Hit::MemberRole(true));
        wait("still an editor", &|w| {
            quiet(w) && member(w).is_some_and(|m| m.1 == "viewer")
        });
        shot("15-viewer");
        std::fs::write(home.join("looks"), "").unwrap();
        wait("the web did not say so", &|_| home.join("looked").exists());
        press(Hit::MemberOut);
        press(Hit::NextHands(1));
        shot("15-take-out");
        press(Hit::MemberOutYes);
        wait("still in, or the task is nobody's", &|w| {
            let me = [w.board.me.0.clone()];
            quiet(w)
                && member(w).is_none()
                && w.board
                    .tasks
                    .iter()
                    .any(|t| t.title == TASK && t.assignees == me)
        });
        shot("15-out");
        window(&mut |w| w.close_over(false));
        // Invited again: there once.
        invite();
        std::fs::write(home.join("again"), "").unwrap();
        wait("not back in", &|w| {
            member(w).is_some_and(|m| m.1 == "editor")
        });
        window(&mut |w| {
            let space = of(w).unwrap();
            assert_eq!(
                w.board.members.iter().filter(|m| m.space == space).count(),
                2
            );
        });
        std::fs::write(home.join("managed"), "").unwrap();
    }

    /// This person, Claude and Codex write under one task, all with this account (the two from outside, once the files
    /// ask them to): three writers are seen, whoever has the task then.
    pub fn three_write_in_one_task(home: &std::path::Path) {
        use super::super::shelf::tests::{picture, run_for};
        use super::super::{App, with_app};
        const TITLE: &str = "Первая задача";
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
        };
        // Who wrote each comment as it is shown, and who has the task.
        let seen = || {
            let mut seen = (Vec::new(), None);
            window(&mut |w| {
                let task = w.board.tasks.iter().find(|t| t.title == TITLE).unwrap();
                let held = w.board.holder(task, super::super::tasks_hub::now_ms());
                let by = |c: &planner::Comment| {
                    c.agent
                        .as_ref()
                        .map_or("me".to_owned(), |agent| agent.name.clone())
                };
                let said = w.board.comments.get(&task.id);
                seen = (
                    said.into_iter().flatten().map(by).collect(),
                    held.map(|held| held.name.clone()),
                );
            });
            seen
        };
        let wait = |who: &[&str], held: Option<&str>| {
            let came = (0..250).any(|_| {
                run_for(100);
                let (said, holds) = seen();
                said == who && holds.as_deref() == held
            });
            assert!(came, "{:?}, not {who:?} {held:?}", seen());
        };
        let open = || {
            let mut hub = String::new();
            window(&mut |w| {
                let task = w.board.tasks.iter().find(|t| t.title == TITLE).unwrap();
                hub = task.hub.clone();
                w.panel_scroll = 1e6;
            });
            with_app(|app| app.open_task_window(Some(&hub)));
            window(&mut |w| w.go(View::All));
            window(&mut |w| {
                let id = w.board.tasks.iter().find(|t| t.hub == hub).unwrap().id;
                w.open_task(id, None);
            });
            with_app(App::tasks_tell);
        };
        // A window nobody sees does not fade: the last view's picture would stay over this one's.
        let picture = |name: &str, hwnd| {
            window(&mut |w| w.ghost.visual.SetIsVisible(false).unwrap());
            run_for(300);
            picture(name, hwnd);
        };
        let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd))
            .unwrap()
            .unwrap();
        open();
        run_for(800);
        window(&mut |w| {
            let Side::Task(id) = w.side else {
                panic!("no task open")
            };
            w.text = "Начинайте со склада на Подоле.".into();
            w.post_comment(id);
        });
        with_app(App::tasks_tell);
        wait(&["me"], None);
        std::fs::write(home.join("claude"), "go").unwrap();
        wait(&["me", "Claude"], Some("Claude"));
        // The island has heard of it too.
        let island = || {
            let work = with_app(|app| app.island.reminders.work().to_vec()).unwrap();
            let mut work = work.into_iter().filter(|one| one.title == TITLE);
            work.next().map(|one| one.holder.name)
        };
        assert_eq!(island().as_deref(), Some("Claude"));
        run_for(900);
        picture("9-claude", hwnd);
        std::fs::write(home.join("codex"), "go").unwrap();
        wait(&["me", "Claude", "Codex"], Some("Codex"));
        // Closed and opened again, its comments asked of the hub anew.
        window(&mut |w| w.close_side(false));
        run_for(500);
        open();
        wait(&["me", "Claude", "Codex"], Some("Codex"));
        run_for(900);
        picture("9-codex", hwnd);
        std::fs::write(home.join("free"), "go").unwrap();
        wait(&["me", "Claude", "Codex", "me"], None);
        assert_eq!(island(), None);
        run_for(900);
        picture("9-free", hwnd);
    }

    /// Someone on the test hub invites this account (asked for in a file) to a space and to a board: both are told of
    /// and wait under the bell; one is accepted, the other declined.
    pub fn invitations_are_answered(home: &std::path::Path, email: &str) {
        use super::super::shelf::tests::{picture, run_for};
        use super::super::{App, with_app};
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
        };
        let wait = |came: &dyn Fn(&TasksWindow) -> bool| {
            (0..250).any(|_| {
                run_for(100);
                let mut there = false;
                window(&mut |w| there = came(w));
                there
            })
        };
        window(&mut |w| w.expanded = false);
        std::fs::write(home.join("invite-me"), email).unwrap();
        assert!(wait(&|w| w.board.invites.items.len() == 2));
        with_app(|app| app.open_invites());
        let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd))
            .unwrap()
            .unwrap();
        run_for(900);
        picture("8-invites", hwnd);
        for (hit, left) in [
            (Hit::AcceptInvite as fn(usize) -> Hit, 1),
            (Hit::DeclineInvite, 0),
        ] {
            window(&mut |w| {
                let at = w.board.invites.items.iter().position(|one| !one.board);
                w.activate(hit(at.unwrap_or(0)), false);
            });
            with_app(App::tasks_tell);
            assert!(wait(&|w| w.board.invites.items.len() == left));
            run_for(900);
            picture(&format!("9-left-{left}"), hwnd);
        }
        window(&mut |w| {
            assert!(
                w.board
                    .spaces
                    .iter()
                    .any(|s| s.name == "Пекарня на Садовой")
            );
            assert!(w.board.lists.iter().all(|l| l.name != "Меню на февраль"));
        });
    }

    /// The space joined above is offered to this account twice (asked for in files): declined, then taken; then handed
    /// back from here: taken back once, and offered again until the other side says yes.
    pub fn a_space_changes_hands(home: &std::path::Path) {
        use super::super::shelf::tests::{picture, run_for};
        use super::super::{App, with_app};
        let window = |use_it: &mut dyn FnMut(&mut TasksWindow)| {
            with_app(|app| use_it(app.tasks_window.as_mut().unwrap())).unwrap();
        };
        let wait = |came: &dyn Fn(&TasksWindow) -> bool| {
            (0..250).any(|_| {
                run_for(100);
                let mut there = false;
                window(&mut |w| there = came(w));
                there
            })
        };
        let tell = || {
            with_app(App::tasks_tell);
        };
        let mut space = String::new();
        window(&mut |w| {
            let of = |s: &&planner::Space| s.name == "Пекарня на Садовой";
            space = w.board.spaces.iter().find(of).unwrap().id.clone();
        });
        let hwnd = with_app(|app| app.shell.as_ref().map(|s| s.hwnd))
            .unwrap()
            .unwrap();
        for (file, hit) in [
            ("offer-1", Hit::DeclineInvite as fn(usize) -> Hit),
            ("offer-2", Hit::AcceptInvite),
        ] {
            std::fs::write(home.join(file), "").unwrap();
            assert!(wait(&|w| w.board.invites.items.iter().any(|i| i.owner)));
            with_app(|app| app.open_invites());
            run_for(900);
            picture(&format!("10-{file}"), hwnd);
            window(&mut |w| w.activate(hit(0), false));
            tell();
            assert!(wait(&|w| w.board.invites.items.is_empty()));
        }
        assert!(wait(&|w| w.board.role(&space) == "owner"));
        window(&mut |w| w.close_over(false));
        for taken_back in [true, false] {
            window(&mut |w| {
                w.open_hand_over(&space);
                w.activate(Hit::DialogPick(0), false);
                w.activate(Hit::DialogSure, false);
            });
            run_for(600);
            picture("11-hand-over", hwnd);
            window(&mut |w| w.activate(Hit::DialogYes, false));
            tell();
            assert!(wait(&|w| w.board.invites.given_for(&space).is_some()));
            window(&mut |w| assert!(w.over.is_none() && w.dialog.is_none() && w.toast.is_some()));
            run_for(600);
            if taken_back {
                window(&mut |w| w.open_hand_over(&space));
                run_for(600);
                picture("12-offered", hwnd);
                window(&mut |w| w.activate(Hit::DialogYes, false));
                tell();
                assert!(wait(&|w| w.board.invites.given_for(&space).is_none()));
            }
        }
        std::fs::write(home.join("take-it"), "").unwrap();
        assert!(wait(&|w| w.board.role(&space) == "editor"));
        run_for(900);
        window(&mut |w| {
            assert!(w.over.is_none() && w.dialog.is_none());
            assert!(
                w.board
                    .feed
                    .iter()
                    .any(|n| n.text.contains("Пекарня на Садовой"))
            );
        });
        // Drawn by what the hub said, with nothing pressed here.
        window(&mut |w| assert!(!w.focusable().contains(&Hit::DialogYes)));
        picture("13-editor-again", hwnd);
        window(&mut |w| {
            assert!(!w.may_hand_over(&space) && w.board.invites.given_for(&space).is_none())
        });
    }
}
