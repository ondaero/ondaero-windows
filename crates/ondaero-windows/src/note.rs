// SPDX-License-Identifier: GPL-3.0-or-later

//! A task's note, formatted. It is kept as text: the hub, the phone, the site and the assistants all read it as it is,
//! and what is bold or in a list is Markdown in that text, one line for one paragraph. Here it is read and written as
//! the site does it (`noteFormat.ts`), and `note_edit.rs` changes it.

pub const BOLD: u8 = 1;
pub const STRIKE: u8 = 2;
pub const HIGH: u8 = 4;
pub const UNDER: u8 = 8;
pub const ITALIC: u8 = 16;
/// The innermost: nothing is formatted inside it.
pub const CODE: u8 = 32;

/// Around the words, from the outside in.
const WRAPS: [(u8, &str, &str); 6] = [
    (BOLD, "**", "**"),
    (STRIKE, "~~", "~~"),
    (HIGH, "==", "=="),
    (UNDER, "<u>", "</u>"),
    (ITALIC, "*", "*"),
    (CODE, "`", "`"),
];

/// Neither takes room or is seen. After the person's own star or dash: it is only a star.
const J: char = '\u{2060}';
/// Between two things that stand together, so that one's end is not taken for another's beginning.
const K: char = '\u{2063}';

/// What stands for a picture, a file or a line across in the words.
pub const THING: char = '\u{FFFC}';

/// How a letter looks: its marks, and its address in `Note::links` (from 1; 0 for none).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Look {
    pub marks: u8,
    pub link: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Kind {
    Plain,
    Heading(u8),
    Bullet,
    /// Its number, and whether a list begins with it.
    Number(u32, bool),
    Check(bool),
    Quote,
    /// A line of code: its language, and whether a block begins with it.
    Code(String, bool),
    Rule,
    /// The hub's file, its name and its width in percent.
    Picture(String, String, u8),
    File(String, String),
    /// A table's cell: its row, its column, and how many columns there are.
    Cell(usize, usize, usize),
}

impl Kind {
    pub fn list(&self) -> bool {
        matches!(self, Self::Bullet | Self::Number(..) | Self::Check(_))
    }

    /// One thing without words of its own.
    pub fn thing(&self) -> bool {
        matches!(self, Self::Rule | Self::Picture(..) | Self::File(..))
    }

    pub fn cell(&self) -> bool {
        matches!(self, Self::Cell(..))
    }
}

/// A paragraph: a line of `Note::text`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Para {
    pub kind: Kind,
    /// How deep in a list.
    pub depth: u8,
}

impl Para {
    pub fn new(kind: Kind) -> Self {
        Self { kind, depth: 0 }
    }
}

/// The note as it is seen: its words, how each letter looks (one for each character, line breaks too), and what each
/// line is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    pub looks: Vec<Look>,
    pub paras: Vec<Para>,
    pub links: Vec<String>,
}

/// Words that look one way.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Run {
    text: String,
    marks: u8,
    link: Option<String>,
}

fn word(c: char) -> bool {
    c.is_alphanumeric()
}

fn bare(text: impl IntoIterator<Item = char>) -> String {
    text.into_iter().filter(|c| *c != J && *c != K).collect()
}

fn starts(text: &[char], at: usize, sign: &str) -> bool {
    sign.chars()
        .enumerate()
        .all(|(i, c)| text.get(at + i) == Some(&c))
}

/// Whether an address opens from a note: nothing but the web and mail does.
pub fn safe(link: &str) -> bool {
    let low = link.to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|start| low.len() > start.len() && low.starts_with(start))
}

fn host_reads(url: &str) -> bool {
    let rest = url.split_once("://").map_or("", |(_, rest)| rest);
    let host = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let (host, port) = match host.rsplit_once(':') {
        Some((host, port)) if !host.starts_with('[') || host.ends_with(']') => (host, port),
        _ => (host, ""),
    };
    let six = host.starts_with('[') && host.ends_with(']') && host.len() > 4;
    port.chars().all(|c| c.is_ascii_digit())
        && !host.is_empty()
        && (six || !host.contains(['[', ']', '^', '|', '%', ':', '<', '>', '`', '{', '}']))
}

/// The addresses in what people wrote, by where they start and end.
pub fn addresses(text: &[char]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let low: String = text[at..text.len().min(at + 8)]
            .iter()
            .map(char::to_ascii_lowercase)
            .collect();
        let start = if low.starts_with("https://") {
            8
        } else if low.starts_with("http://") {
            7
        } else {
            at += 1;
            continue;
        };
        let end = text[at + start..]
            .iter()
            .position(|c| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
            .map_or(text.len(), |n| at + start + n);
        // The full stop or bracket after an address belongs to the sentence.
        let stop = |c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?');
        let mut last = end;
        while last > at && (stop(text[last - 1]) || matches!(text[last - 1], '\u{bb}' | '\u{201d}'))
        {
            last -= 1;
        }
        let count = |to: usize, sign: char| text[at..to].iter().filter(|c| **c == sign).count();
        while last > at && text[last - 1] == ')' && count(last, '(') < count(last, ')') {
            last -= 1;
            while last > at && stop(text[last - 1]) {
                last -= 1;
            }
        }
        if end > at + start
            && last > at + start
            && host_reads(&text[at..last].iter().collect::<String>())
        {
            found.push((at, last));
        }
        at = end.max(at + 1);
    }
    found
}

/// Where what opens at `from` ends.
fn closing(text: &[char], from: usize, open: &str, close: &str) -> Option<usize> {
    let first = *text.get(from)?;
    if first == J || first.is_whitespace() {
        return None;
    }
    let size = close.len();
    let sign = open.chars().next()?;
    let mut at = from;
    while at < text.len() {
        if !starts(text, at, close) {
            at += 1;
            continue;
        }
        if at == from {
            if open == "`" {
                return None;
            }
            at += 1;
            continue;
        }
        if open == "*" {
            // Two stars are bold, not the end of this.
            let run = text[at..].iter().take_while(|c| **c == '*').count();
            if run == 2 {
                at += 2;
                continue;
            }
            at += run - 1;
        } else if matches!(open, "**" | "~~" | "==") {
            while text.get(at + 2) == Some(&sign) {
                at += 1;
            }
        }
        let next = text.get(at + size).copied();
        if text[at - 1].is_whitespace()
            || next == Some(J)
            || (open != "<u>" && next.is_some_and(word))
        {
            if open == "`" {
                return None;
            }
            at += 1;
            continue;
        }
        // *.* is a name of files, not a slanted full stop.
        if open == "*" && !text[from..at].iter().copied().any(word) {
            at += 1;
            continue;
        }
        return Some(at);
    }
    None
}

/// `[words](address)` at the start of `text`: where its words end, and where its address does.
fn link_at(text: &[char]) -> Option<(usize, usize)> {
    if text.first() != Some(&'[') || text.get(1) == Some(&J) {
        return None;
    }
    let mut ends = Vec::new();
    let mut at = 1;
    while let Some(c) = text.get(at) {
        match c {
            '\\' if text.get(at + 1) == Some(&']') => {
                ends.push(at + 1);
                at += 2;
            }
            ']' => {
                ends.push(at);
                break;
            }
            '\n' => break,
            _ => at += 1,
        }
    }
    ends.into_iter().rev().find_map(|end| {
        if end < 2 || text.get(end + 1) != Some(&'(') {
            return None;
        }
        let from = end + 2;
        let size = text[from..]
            .iter()
            .position(|c| c.is_whitespace() || *c == ')')?;
        let link: String = text[from..from + size].iter().collect();
        (text[from + size] == ')' && safe(&link)).then_some((end, from + size))
    })
}

fn put(out: &mut Vec<Run>, text: String, marks: u8, link: Option<&str>) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.marks == marks
        && last.link.as_deref() == link
    {
        last.text.push_str(&text);
    } else {
        out.push(Run {
            text,
            marks,
            link: link.map(str::to_owned),
        });
    }
}

fn read_inline(text: &[char], marks: u8, link: Option<&str>, out: &mut Vec<Run>) {
    let urls = if link.is_some() {
        Vec::new()
    } else {
        let seen: Vec<char> = text
            .iter()
            .map(|c| if *c == J || *c == K { ' ' } else { *c })
            .collect();
        addresses(&seen)
    };
    let (mut plain, mut at) = (0, 0);
    while at < text.len() {
        let before = |out: &mut Vec<Run>| {
            put(out, bare(text[plain..at].iter().copied()), marks, link);
        };
        if let Some((_, end)) = urls.iter().find(|(start, _)| *start == at) {
            before(out);
            let url: String = text[at..*end].iter().collect();
            put(out, url.clone(), marks, Some(&url));
            at = *end;
            plain = at;
            continue;
        }
        if link.is_none()
            && let Some((end, last)) = link_at(&text[at..])
        {
            before(out);
            let to: String = text[at + end + 2..at + last].iter().collect();
            let label: String = text[at + 1..at + end].iter().collect();
            let label: Vec<char> = label.replace("\\]", "]").chars().collect();
            read_inline(&label, marks, Some(&to), out);
            at += last + 1;
            plain = at;
            continue;
        }
        // Inside a word a star is a star: 2*3*4.
        let in_word = at > 0 && (word(text[at - 1]) || text[at - 1] == '\\');
        let wrap = WRAPS.iter().find_map(|(mark, open, close)| {
            if !starts(text, at, open) || (in_word && *mark != UNDER) {
                return None;
            }
            if *mark == ITALIC && text.get(at + 1) == Some(&'*') && text.get(at + 2) != Some(&J) {
                return None;
            }
            let from = at + open.len();
            closing(text, from, open, close).map(|end| (*mark, from, end, close.len()))
        });
        if let Some((mark, from, end, size)) = wrap {
            before(out);
            if mark == CODE {
                put(out, bare(text[from..end].iter().copied()), CODE, None);
            } else {
                read_inline(&text[from..end], marks | mark, link, out);
            }
            at = end + size;
            plain = at;
            continue;
        }
        // Stars that open nothing are passed all at once: the second of two is not a new beginning.
        at += if starts(text, at, "**") { 2 } else { 1 };
    }
    let rest = &text[plain.min(text.len())..];
    put(out, bare(rest.iter().copied()), marks, link);
}

/// The person's own signs, made unable to open or close anything.
fn calm(text: &str) -> String {
    let all: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    while at < all.len() {
        let sign = ["*", "~~", "==", "`", "<u>", "</u>", "["]
            .into_iter()
            .find(|sign| starts(&all, at, sign));
        match sign {
            Some(sign) => {
                for c in sign.chars() {
                    out.push(c);
                    out.push(J);
                }
                at += sign.len();
            }
            None => {
                out.push(all[at]);
                at += 1;
            }
        }
    }
    out
}

/// What is seen and can be read back: no marks on a space at an edge, and what looks the same is one piece.
fn tidy(runs: &[Run]) -> Vec<Run> {
    let mut pieces = Vec::new();
    for run in runs {
        let link = run.link.as_deref().filter(|link| safe(link));
        put(&mut pieces, bare(run.text.chars()), run.marks, link);
    }
    let mut out = Vec::new();
    for run in pieces {
        let code = run.marks & CODE != 0 && !run.text.contains('`');
        let mut on = run.marks & !CODE;
        if !run.text.chars().any(word) {
            on &= !ITALIC;
        }
        let link = run.link.as_deref();
        let edge = if code { None } else { link };
        let rest = run.text.trim_start();
        let (head, rest) = run.text.split_at(run.text.len() - rest.len());
        let (body, tail) = rest.split_at(rest.trim_end().len());
        put(&mut out, head.to_owned(), 0, edge);
        let (marks, link) = if code { (CODE, None) } else { (on, link) };
        put(&mut out, body.to_owned(), marks, link);
        put(&mut out, tail.to_owned(), 0, edge);
    }
    out
}

fn write_runs(all: &[Run], careful: bool) -> String {
    let mut out = String::new();
    let mut after = false;
    let join = |out: &mut String, next: &str, on: bool| {
        if careful && on && out.chars().last().is_some_and(|c| !c.is_whitespace()) {
            out.push(K);
        }
        out.push_str(next);
    };
    let mut i = 0;
    while i < all.len() {
        let one = &all[i];
        if let Some(to) = &one.link {
            let mut label = Vec::new();
            while i < all.len() && all[i].link.as_ref() == Some(to) {
                label.push(Run {
                    link: None,
                    ..all[i].clone()
                });
                i += 1;
            }
            if !careful && label.len() == 1 && label[0].marks == 0 && label[0].text == *to {
                out.push_str(to);
                continue;
            }
            let to = to.replace(char::is_whitespace, "%20").replace(')', "%29");
            let words = write_runs(&label, careful).replace(']', "\\]");
            join(&mut out, &format!("[{words}]({to})"), after);
            after = true;
            continue;
        }
        i += 1;
        let text = if one.marks & CODE != 0 || !careful {
            one.text.clone()
        } else {
            calm(&one.text)
        };
        let on = || WRAPS.iter().filter(|(mark, ..)| one.marks & mark != 0);
        let mut next: String = on().map(|(_, open, _)| *open).collect();
        next.push_str(&text);
        next.extend(on().rev().map(|(.., close)| *close));
        // A letter or the same sign right after an ending sign would undo it.
        let marked = one.marks != 0;
        let close = marked || (after && !text.starts_with(char::is_whitespace));
        join(&mut out, &next, close);
        after = marked;
    }
    out
}

fn write_inline(runs: &[Run]) -> String {
    let all = tidy(runs);
    let plain = |runs: &[Run]| {
        let runs: Vec<Run> = runs
            .iter()
            .map(|run| {
                let mut run = run.clone();
                if run.link.as_ref() == Some(&run.text) {
                    (run.link, run.marks) = (None, 0);
                }
                run
            })
            .collect();
        tidy(&runs)
    };
    // As a person would write it; only when that would read as something else, with the unseen signs.
    let text = write_runs(&all, false);
    let mut back = Vec::new();
    read_inline(&text.chars().collect::<Vec<_>>(), 0, None, &mut back);
    if plain(&back) == plain(&all) {
        text
    } else {
        write_runs(&all, true)
    }
}

/// A list's line: how far in it stands, what it is, and its words (none when nothing follows its sign).
struct Item<'a> {
    indent: usize,
    kind: Kind,
    words: Option<&'a str>,
}

fn item(line: &str) -> Option<Item<'_>> {
    let rest = line.trim_start_matches([' ', '\t']);
    let indent = line[..line.len() - rest.len()]
        .chars()
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum();
    let words = |rest: &'_ str| -> Option<Option<usize>> {
        match rest.chars().next() {
            None => Some(None),
            Some(' ') => Some(Some(line.len() - rest.len() + 1)),
            Some(_) => None,
        }
    };
    let made = |kind: Kind, from: Option<usize>| {
        Some(Item {
            indent,
            kind,
            words: from.map(|from| &line[from..]),
        })
    };
    if let Some(after) = rest.strip_prefix(['-', '*']) {
        for (sign, done) in [(" [ ]", false), (" [x]", true), (" [X]", true)] {
            if let Some(after) = after.strip_prefix(sign)
                && let Some(from) = words(after)
            {
                return made(Kind::Check(done), from);
            }
        }
        return made(Kind::Bullet, words(after)?);
    }
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits)
        && let Some(after) = rest[digits..].strip_prefix('.')
    {
        return made(
            Kind::Number(rest[..digits].parse().ok()?, true),
            words(after)?,
        );
    }
    None
}

fn row(line: &str) -> bool {
    let line = line.trim_end();
    line.len() >= 2 && line.starts_with('|') && line.ends_with('|')
}

fn ruler(line: &str) -> bool {
    let line = line.strip_prefix(' ').unwrap_or(line);
    let line = line.strip_prefix('|').unwrap_or(line);
    let mut parts: Vec<&str> = line.split('|').collect();
    if parts.len() > 1 && parts.last().is_some_and(|p| p.trim_matches(' ').is_empty()) {
        parts.pop();
    }
    parts.iter().all(|part| {
        let part = part.trim_matches(' ');
        let part = part.strip_prefix(':').unwrap_or(part);
        let part = part.strip_suffix(':').unwrap_or(part);
        part.len() >= 3 && part.chars().all(|c| c == '-')
    })
}

fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = match line.strip_suffix('|') {
        Some(rest) if !rest.ends_with('\\') => rest,
        _ => line,
    };
    let mut out = vec![String::new()];
    let mut before = ' ';
    for c in line.chars() {
        if c == '|' && before != '\\' {
            out.push(String::new());
        } else if let Some(last) = out.last_mut() {
            last.push(c);
        }
        before = c;
    }
    out.iter()
        .map(|cell| cell.trim().replace("\\|", "|"))
        .collect()
}

/// `start[name](ondaero://file/id)`: its name and id.
fn kept<'a>(line: &'a str, start: &str) -> Option<(&'a str, &'a str)> {
    let rest = line.strip_prefix(start)?.strip_prefix('[')?;
    let (name, id) = rest.split_once("](ondaero://file/")?;
    let id = id.strip_suffix(')')?;
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    (!name.contains([']', '\n']) && !id.is_empty() && id.chars().all(plain)).then_some((name, id))
}

fn thing(line: &str) -> Option<Kind> {
    if line == "---" {
        return Some(Kind::Rule);
    }
    if let Some((name, id)) = kept(line, "!") {
        let sized = [25u8, 50, 75]
            .into_iter()
            .find_map(|width| Some((name.strip_suffix(&format!("|{width}%"))?, width)));
        let (name, width) = sized.unwrap_or((name, 100));
        return Some(Kind::Picture(id.to_owned(), name.to_owned(), width));
    }
    kept(line, "\u{1F4CE} ").map(|(name, id)| Kind::File(id.to_owned(), name.to_owned()))
}

fn heading(line: &str) -> Option<(u8, &str)> {
    let level = line.chars().take_while(|c| *c == '#').count();
    (1..=3)
        .contains(&level)
        .then(|| line[level..].strip_prefix(' '))
        .flatten()
        .map(|rest| (level as u8, rest))
}

/// Three or more ` and a language: where code begins.
fn fence(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim_start_matches('`');
    let signs = line.len() - rest.len();
    let plain = |c: char| c.is_ascii_alphanumeric() || "_+#.-".contains(c);
    (signs >= 3 && rest.chars().all(plain)).then(|| line.split_at(signs))
}

/// The lists open above a line: how far in each stands, and its last line's kind.
#[derive(Default)]
struct Levels(Vec<(usize, Kind)>);

/// Whether `next` goes on the list `last` is in.
fn goes_on(last: &Kind, next: &Kind) -> bool {
    match (last, next) {
        (Kind::Number(a, _), Kind::Number(b, _)) => *b == a + 1,
        (Kind::Bullet, Kind::Bullet) | (Kind::Check(_), Kind::Check(_)) => true,
        _ => false,
    }
}

impl Levels {
    /// The line's place in its list, or none when it is words after all.
    fn take(&mut self, item: &Item) -> Option<Para> {
        while self.0.len() > 1 && self.0.last().is_some_and(|(at, _)| item.indent < *at) {
            self.0.pop();
        }
        let same = match self.0.last() {
            Some((at, _)) if item.indent > *at => {
                self.0.push((item.indent, item.kind.clone()));
                false
            }
            Some((at, last)) if item.indent == *at => goes_on(last, &item.kind),
            _ => false,
        };
        if self.0.len() <= 1 && !same {
            item.words?;
            self.0 = vec![(item.indent, item.kind.clone())];
        }
        let kind = match item.kind {
            Kind::Number(n, _) => Kind::Number(n, !same),
            ref kind => kind.clone(),
        };
        if let Some(last) = self.0.last_mut() {
            last.1 = kind.clone();
        }
        Some(Para {
            kind,
            depth: (self.0.len() - 1).min(200) as u8,
        })
    }
}

impl Default for Note {
    fn default() -> Self {
        Self::read("")
    }
}

impl Note {
    fn empty() -> Self {
        Self {
            text: String::new(),
            looks: Vec::new(),
            paras: Vec::new(),
            links: Vec::new(),
        }
    }

    /// The address `link` among the note's, kept once.
    pub fn link(&mut self, link: &str) -> u16 {
        let at = self.links.iter().position(|one| one == link);
        let at = at.unwrap_or_else(|| {
            self.links.push(link.to_owned());
            self.links.len() - 1
        });
        u16::try_from(at + 1).unwrap_or(0)
    }

    fn push(&mut self, para: Para, runs: &[Run]) {
        if !self.paras.is_empty() {
            self.text.push('\n');
            self.looks.push(Look::default());
        }
        self.paras.push(para);
        let start = self.text.len();
        let first = self.looks.len();
        let mut own = Vec::new();
        for run in runs {
            if run.link.as_ref() == Some(&run.text) {
                let at = self.looks.len();
                own.push((at, at + run.text.chars().count()));
            }
            let link = run.link.as_ref().map_or(0, |link| self.link(link));
            self.text.push_str(&run.text);
            let look = Look {
                marks: run.marks,
                link,
            };
            self.looks.extend(run.text.chars().map(|_| look));
        }
        // An address that is its own words is found again when it is shown, and follows what is typed in it.
        let words: Vec<char> = self.text[start..].chars().collect();
        for (from, to) in own {
            let link = self.looks[from].link;
            self.looks[from..to].iter_mut().for_each(|l| l.link = 0);
            if !Self::found(&words, &self.looks[first..]).contains(&(from - first, to - first)) {
                self.looks[from..to].iter_mut().for_each(|l| l.link = link);
            }
        }
    }

    fn push_words(&mut self, para: Para, words: &str) {
        let mut runs = Vec::new();
        read_inline(&words.chars().collect::<Vec<_>>(), 0, None, &mut runs);
        self.push(para, &runs);
    }

    pub fn read(note: &str) -> Self {
        let note = note.replace("\r\n", "\n").replace('\r', "\n");
        let lines: Vec<&str> = note.split('\n').collect();
        let mut out = Self::empty();
        let plain = |text: &str| Run {
            text: text.to_owned(),
            marks: 0,
            link: None,
        };
        let mut levels = Levels::default();
        let mut at = 0;
        while at < lines.len() {
            let line = lines[at];
            if let Some((signs, language)) = fence(line)
                && let Some(size) = lines[at + 1..].iter().position(|one| *one == signs)
            {
                levels = Levels::default();
                let code = &lines[at + 1..at + 1 + size];
                for (i, words) in code.iter().enumerate() {
                    let kind = Kind::Code(language.to_owned(), i == 0);
                    out.push(Para::new(kind), &[plain(words)]);
                }
                if code.is_empty() {
                    out.push(Para::new(Kind::Code(language.to_owned(), true)), &[]);
                }
                at += size + 2;
                continue;
            }
            if let Some(item) = item(line)
                && let Some(para) = levels.take(&item)
            {
                out.push_words(para, item.words.unwrap_or(""));
                at += 1;
                continue;
            }
            levels = Levels::default();
            let wide = cells(line).len();
            if row(line)
                && let Some(next) = lines.get(at + 1)
                && ruler(next)
                && cells(next).len() == wide
            {
                let rest = lines[at + 2..].iter().take_while(|one| row(one)).count();
                let rows = std::iter::once(&line).chain(&lines[at + 2..at + 2 + rest]);
                for (r, line) in rows.enumerate() {
                    let own = cells(line);
                    for c in 0..wide {
                        let words = own.get(c).map_or("", String::as_str);
                        out.push_words(Para::new(Kind::Cell(r, c, wide)), words);
                    }
                }
                at += rest + 2;
                continue;
            }
            if let Some((level, words)) = heading(line) {
                out.push_words(Para::new(Kind::Heading(level)), words);
            } else if let Some(kind) = thing(line) {
                out.push(Para::new(kind), &[plain(&THING.to_string())]);
            } else if line == ">" {
                out.push(Para::new(Kind::Quote), &[]);
            } else if let Some(words) = line.strip_prefix("> ") {
                out.push_words(Para::new(Kind::Quote), words);
            } else {
                out.push_words(Para::new(Kind::Plain), line);
            }
            at += 1;
        }
        out
    }

    /// The words of each line, by where they start and end in `text`.
    pub fn lines(&self) -> Vec<std::ops::Range<usize>> {
        let mut from = 0;
        self.text
            .split('\n')
            .map(|line| {
                let range = from..from + line.len();
                from = range.end + 1;
                range
            })
            .collect()
    }

    /// The addresses in a line's words that stand as they are: not in code, nor under words with their own.
    pub fn found(words: &[char], looks: &[Look]) -> Vec<(usize, usize)> {
        let own = |look: &Look| look.link != 0 || look.marks & CODE != 0;
        let seen: Vec<char> = words
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if looks.get(i).is_some_and(own) {
                    ' '
                } else {
                    *c
                }
            })
            .collect();
        addresses(&seen)
    }

    /// The line's words as they look, its addresses found.
    fn runs(&self, words: &str, looks: &[Look]) -> Vec<Run> {
        let chars: Vec<char> = words.chars().collect();
        let mut out = Vec::new();
        let mut at = 0;
        let own = |i: usize| {
            let look = looks.get(i).copied().unwrap_or_default();
            let link = self
                .links
                .get(usize::from(look.link).wrapping_sub(1))
                .cloned();
            (look.marks, link)
        };
        let put_to = |out: &mut Vec<Run>, from: usize, to: usize| {
            for (i, c) in chars.iter().enumerate().take(to).skip(from) {
                let (marks, link) = own(i);
                put(out, c.to_string(), marks, link.as_deref());
            }
        };
        for (from, to) in Self::found(&chars, looks) {
            put_to(&mut out, at, from);
            let url: String = chars[from..to].iter().collect();
            for (i, c) in chars.iter().enumerate().take(to).skip(from) {
                put(&mut out, c.to_string(), own(i).0, Some(&url));
            }
            at = to;
        }
        put_to(&mut out, at, chars.len());
        out
    }

    pub fn write(&self) -> String {
        let ranges = self.lines();
        let mut looks = self.looks.as_slice();
        let words: Vec<(&str, &[Look])> = ranges
            .iter()
            .map(|range| {
                let words = &self.text[range.clone()];
                let (own, rest) = looks.split_at(words.chars().count().min(looks.len()));
                looks = rest.get(1..).unwrap_or(&[]);
                (words, own)
            })
            .collect();
        let inline = |i: usize| write_inline(&self.runs(words[i].0, words[i].1));
        let mut lines: Vec<String> = Vec::new();
        let mut pads: Vec<&str> = Vec::new();
        let mut i = 0;
        while i < self.paras.len() {
            let para = &self.paras[i];
            if !para.kind.list() {
                pads.clear();
            }
            match &para.kind {
                Kind::Heading(level) => {
                    lines.push(format!("{} {}", "#".repeat(usize::from(*level)), inline(i)));
                }
                Kind::Bullet | Kind::Number(..) | Kind::Check(_) => {
                    pads.truncate(usize::from(para.depth));
                    let (sign, pad) = match para.kind {
                        Kind::Number(n, _) => (format!("{n}. "), "   "),
                        Kind::Check(true) => ("- [x] ".to_owned(), "  "),
                        Kind::Check(false) => ("- [ ] ".to_owned(), "  "),
                        _ => ("- ".to_owned(), "  "),
                    };
                    lines.push(format!("{}{sign}{}", pads.concat(), inline(i)));
                    pads.push(pad);
                }
                Kind::Quote => lines.push(format!("> {}", inline(i)).trim_end().to_owned()),
                Kind::Rule => lines.push("---".to_owned()),
                Kind::Picture(id, name, width) => {
                    let name = name.replace(['[', ']', '\n', '|'], " ");
                    let size = if *width < 100 {
                        format!("|{width}%")
                    } else {
                        String::new()
                    };
                    lines.push(format!("![{name}{size}](ondaero://file/{id})"));
                }
                Kind::File(id, name) => {
                    let name = name.replace(['[', ']', '\n'], " ");
                    lines.push(format!("\u{1F4CE} [{name}](ondaero://file/{id})"));
                }
                Kind::Code(language, _) => {
                    let more = self.paras[i + 1..]
                        .iter()
                        .take_while(|p| matches!(p.kind, Kind::Code(_, false)))
                        .count();
                    let code: Vec<&str> = words[i..=i + more].iter().map(|w| w.0).collect();
                    let mut signs = "```".to_owned();
                    while code.contains(&signs.as_str()) {
                        signs.push('`');
                    }
                    lines.push(format!("{signs}{language}"));
                    if code.iter().any(|line| !line.is_empty()) || code.len() > 1 {
                        lines.extend(code.iter().map(|line| (*line).to_owned()));
                    }
                    lines.push(signs);
                    i += more;
                }
                Kind::Cell(r, _, wide) => {
                    let last = (i + wide).min(self.paras.len());
                    let own: Vec<String> = (i..last)
                        .map(|cell| inline(cell).trim().replace('|', "\\|"))
                        .collect();
                    lines.push(format!("| {} |", own.join(" | ")));
                    if *r == 0 {
                        lines.push(format!("|{}", " --- |".repeat(own.len())));
                    }
                    i = last - 1;
                }
                Kind::Plain => {
                    let text = inline(i);
                    let list = item(&text).is_some_and(|item| item.words.is_some());
                    let other = heading(&text).is_some()
                        || text.starts_with("> ")
                        || text == ">"
                        || thing(&text).is_some();
                    let table =
                        lines.last().is_some_and(|last| row(last)) && (row(&text) || ruler(&text));
                    let code = fence(&text).is_some()
                        && self.paras[i + 1..].iter().zip(&words[i + 1..]).any(
                            |(para, (words, _))| match para.kind {
                                Kind::Code(..) => true,
                                Kind::Plain => words.len() >= 3 && words.chars().all(|c| c == '`'),
                                _ => false,
                            },
                        );
                    lines.push(if list || other || table || code {
                        format!("{J}{text}")
                    } else {
                        text
                    });
                }
            }
            i += 1;
        }
        lines.join("\n")
    }
}

/// The note's words without their signs, for where only plain words fit: a search, a row.
pub fn words_of(note: &str) -> String {
    let note = Note::read(note);
    let mut out = Vec::new();
    for (para, line) in note.paras.iter().zip(note.text.split('\n')) {
        out.push(match &para.kind {
            Kind::Picture(_, name, _) | Kind::File(_, name) => name.as_str(),
            Kind::Rule => "",
            _ => line,
        });
    }
    out.join("\n")
}

/// What `text` typed up to the caret reads as, when its last sign closed some marks: the words and how each looks.
pub(crate) fn closed(text: &str) -> Option<(String, Vec<u8>)> {
    let mut runs = Vec::new();
    read_inline(&text.chars().collect::<Vec<_>>(), 0, None, &mut runs);
    let last = runs.last()?;
    if last.marks == 0
        || runs
            .iter()
            .any(|r| r.link.as_ref().is_some_and(|l| *l != r.text))
    {
        return None;
    }
    let words: String = runs.iter().map(|r| r.text.as_str()).collect();
    let marks = runs
        .iter()
        .flat_map(|r| r.text.chars().map(|_| r.marks))
        .collect();
    (words.len() < text.len()).then_some((words, marks))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn again(text: &str) -> String {
        Note::read(text).write()
    }

    struct Dice(u64);
    impl Dice {
        fn next(&mut self, most: usize) -> usize {
            self.0 = (self.0 * 1_103_515_245 + 12345) % 2_147_483_648;
            (self.0 >> 8) as usize % most
        }
    }

    #[test]
    fn plain_notes_stay_as_they_were() {
        for text in [
            "",
            "Привет",
            "a\n\nb\n",
            "  отступ",
            "2*3*4 = 24",
            "a == b && c == d",
            "del C:\\*.*",
            "__init__ и snake_case",
            "#хештег",
            "-5 градусов",
            "\\\\server\\share",
            "x | y",
            "```\nне закрыт",
            "1) раз\n2) два",
            "https://ondaero.com/a_b*c, дальше",
            "↗ [Ondaero](ondaero://board/ab-1)",
            "<b>x</b> [x] (y)",
            "5 * 4 * 3",
            "***",
        ] {
            assert_eq!(again(text), text);
        }
    }

    #[test]
    fn formatted_notes_stay_as_they_were() {
        let text = [
            "# План",
            "Это **важно**, а *это* ~~нет~~ и ==вот== <u>так</u> `код`",
            "- раз",
            "  - глубже",
            "- два",
            "3. три",
            "4. четыре",
            "   - внутри",
            "- [ ] купить",
            "- [x] сделать",
            "> цитата",
            ">",
            "---",
            "| a | b |",
            "| --- | --- |",
            "| **1** | x\\|y |",
            "```sh",
            "# не заголовок",
            "```",
            "![чек|50%](ondaero://file/f-1)",
            "\u{1F4CE} [Договор.pdf](ondaero://file/f-2)",
            "[сайт](https://ondaero.com)",
        ]
        .join("\n");
        assert_eq!(again(&text), text);
        let note = Note::read(&text);
        assert!(
            note.text
                .starts_with("План\nЭто важно, а это нет и вот так код\nраз\nглубже")
        );
        assert!(
            note.paras
                .contains(&Para::new(Kind::Picture("f-1".into(), "чек".into(), 50)))
        );
        assert!(!note.text.contains("**"));
    }

    #[test]
    fn only_safe_addresses_open() {
        let note = Note::read("[x](javascript:alert(1)) [y](data:text/html,1) [z](https://a.bc)");
        assert_eq!(note.links, ["https://a.bc"]);
    }

    #[test]
    fn whatever_is_typed_stays() {
        let bits = [
            "*",
            "**",
            "~~",
            "==",
            "`",
            "```",
            "<u>",
            "</u>",
            "[",
            "]",
            "(",
            ")",
            "https://a.bc",
            " ",
            " ",
            "\n",
            "\n",
            "#",
            "# ",
            "- ",
            "1. ",
            "> ",
            "---",
            "|",
            "- [ ] ",
            "а",
            "b",
            "слово",
            "7",
            "\\",
            "!",
        ];
        let mut dice = Dice(7);
        for _ in 0..6000 {
            let size = 1 + dice.next(14);
            let text: String = (0..size).map(|_| bits[dice.next(bits.len())]).collect();
            // Typed as it is, sign for sign, and not meant as formatting.
            let mut note = Note::empty();
            for line in text.split('\n') {
                let run = Run {
                    text: line.to_owned(),
                    marks: 0,
                    link: None,
                };
                note.push(Para::new(Kind::Plain), &[run]);
            }
            let back = Note::read(&note.write());
            assert_eq!(back.text, text, "{text:?}");
            assert!(back.paras.iter().all(|p| p.kind == Kind::Plain), "{text:?}");
            // And what was read once does not drift when it is saved again and again.
            let once = again(&text);
            assert_eq!(again(&once), once, "{text:?}");
        }
    }

    #[test]
    fn any_formatting_stays() {
        let words = [
            "а",
            "слово",
            "b2",
            " ",
            "*",
            "**",
            "==",
            "`",
            "[x]",
            "]",
            "два слова",
            "<u>",
            "~",
            "|",
            ".",
            "(я)",
        ];
        // What each letter wears; spaces wear nothing that is seen, and slanted signs alone are not kept.
        let look = |note: &Note| -> Vec<(char, u8, String)> {
            note.text
                .chars()
                .zip(&note.looks)
                .map(|(c, look)| {
                    let marks = match c {
                        ' ' => 0,
                        c if word(c) => look.marks,
                        _ => look.marks & !ITALIC,
                    };
                    let link = note.links.get(usize::from(look.link).wrapping_sub(1));
                    let link = link.filter(|_| c != ' ').cloned().unwrap_or_default();
                    (c, marks, link)
                })
                .collect()
        };
        let mut dice = Dice(3);
        for _ in 0..6000 {
            let mut runs = Vec::new();
            for _ in 0..1 + dice.next(5) {
                let mut text = words[dice.next(words.len())].to_owned();
                if dice.next(2) == 0 {
                    text += words[dice.next(words.len())];
                }
                let mut marks = 0;
                for (mark, ..) in WRAPS {
                    if dice.next(10) > 6 && !(mark == CODE && text.contains('`')) {
                        marks |= mark;
                    }
                }
                let linked = dice.next(10) > 7;
                let (marks, link) = if marks & CODE != 0 {
                    (CODE, None)
                } else {
                    (marks, linked.then(|| "https://ondaero.com/x".to_owned()))
                };
                runs.push(Run { text, marks, link });
            }
            let mut note = Note::empty();
            note.push(Para::new(Kind::Plain), &runs);
            let text = note.write();
            assert_eq!(look(&Note::read(&text)), look(&note), "{text:?} {runs:?}");
            assert_eq!(again(&text), text);
        }
    }

    /// The site's own answers to the same notes, made by `scripts` of the day: a file named by NOTE_SAME.
    #[test]
    fn the_site_reads_it_the_same() {
        let Ok(file) = std::env::var("NOTE_SAME") else {
            return;
        };
        let all: Vec<(String, String, String)> =
            serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        let mut wrong = 0;
        for (text, back, words) in &all {
            let note = Note::read(text);
            if (&note.write(), &words_of(text)) != (back, words) {
                wrong += 1;
                if wrong < 12 {
                    println!("{text:?}\n site {back:?}\n here {:?}", note.write());
                }
            }
        }
        assert_eq!(wrong, 0, "of {}", all.len());
    }

    #[test]
    fn plain_words() {
        assert_eq!(words_of("# Заголовок\n- **раз**"), "Заголовок\nраз");
        let words: Vec<char> =
            "Смотри https://a.example/x?y=1, и (http://b.example). httpd https://"
                .chars()
                .collect();
        let looks = vec![Look::default(); words.len()];
        let links: Vec<String> = Note::found(&words, &looks)
            .into_iter()
            .map(|(from, to)| words[from..to].iter().collect())
            .collect();
        assert_eq!(links, ["https://a.example/x?y=1", "http://b.example"]);
    }
}
