// SPDX-License-Identifier: GPL-3.0-or-later

//! The Tasks window's planner: the hub's spaces, lists and tasks (a due date and a separate reminder, My day, pins,
//! tags, subtasks, assignees, files and comments), search and the window's own feed. What the hub says is taken in
//! as it comes (`hub_*`); what is changed here goes out as the hub's own messages (`changes`), compared with what
//! the hub last had, so no edit has to remember to tell it.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::again::Rule;
use crate::calendar::Day;
use crate::drafts::{Drafts, Place, Words};
use crate::own_menu::{OwnMenu, Part};
use crate::unsent::{Deleted, Unsent, UnsentList, UnsentTask};
use crate::visibility::{self, Switch, Turn, Visibility};

/// A moment on the wall clock: a day and the minutes into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct At {
    pub day: Day,
    pub minute: u32,
}

impl At {
    pub fn new(day: Day, hour: u32, minute: u32) -> Self {
        Self {
            day,
            minute: (hour * 60 + minute).min(24 * 60 - 1),
        }
    }
}

/// When a task is due: a day, and a time if it has one (else all day).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Due {
    pub day: Day,
    pub minute: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Never,
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

pub const REPEATS: [Repeat; 5] = [
    Repeat::Never,
    Repeat::Daily,
    Repeat::Weekly,
    Repeat::Monthly,
    Repeat::Yearly,
];

impl Repeat {
    pub fn name(self) -> &'static str {
        match self {
            Repeat::Never => "Does not repeat",
            Repeat::Daily => "Every day",
            Repeat::Weekly => "Every week",
            Repeat::Monthly => "Every month",
            Repeat::Yearly => "Every year",
        }
    }
}

/// A reminder: its own moment, apart from the due date, and how it repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Remind {
    pub at: At,
    pub repeat: Repeat,
    /// So many minutes before the due time: then `at` goes with that (`Task::remind_before`).
    pub before: Option<u32>,
}

impl Remind {
    /// A repeating one's next time after `now`, on the wall clock: 9:00 stays 9:00 as the clocks change, and the 31st
    /// is the last day of a shorter month.
    fn next(&self, clock: &Clock, now: i64) -> Option<At> {
        let day = self.at.day;
        let on = |step: i32| match self.repeat {
            Repeat::Never => None,
            Repeat::Daily => Some(day.add(i64::from(step))),
            Repeat::Weekly => Some(day.add(i64::from(step) * 7)),
            Repeat::Monthly | Repeat::Yearly => {
                let months = if self.repeat == Repeat::Monthly {
                    step
                } else {
                    step * 12
                };
                let (year, month) = crate::calendar::add_months(day.year, day.month, months);
                let last = crate::calendar::days_in_month(year, month);
                Day::new(year, month, day.day.min(last))
            }
        };
        (1..=20_000)
            .map_while(on)
            .map(|day| At { day, ..self.at })
            .find(|at| (clock.ms_of)(*at).is_some_and(|ms| ms > now))
    }
}

/// What is offered to be reminded before the due time, in minutes.
pub const BEFORE: [u32; 4] = [0, 30, 60, 24 * 60];

/// So many minutes before this is due; a day without an hour counts as due at 9:00, as on the hub.
pub fn before_due(due: Due, minutes: u32) -> At {
    let at = i64::from(due.minute.unwrap_or(MORNING)) - i64::from(minutes);
    At {
        day: due.day.add(at.div_euclid(24 * 60)),
        minute: u32::try_from(at.rem_euclid(24 * 60)).unwrap_or(0),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subtask {
    /// Its id on the hub (made here for a new one).
    pub id: String,
    pub title: String,
    pub done: bool,
}

/// A file on a task, kept by the hub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub mime: String,
    pub by: String,
}

impl Attachment {
    /// As the hub says it.
    pub fn of(value: &Value) -> Self {
        Self {
            id: text(value, "id"),
            name: text(value, "name"),
            size: value["size"].as_u64().unwrap_or(0),
            mime: text(value, "mime"),
            by: text(value, "by"),
        }
    }
}

/// A comment on a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub id: String,
    pub text: String,
    /// Its writer's person id, and name.
    pub by: String,
    pub by_name: String,
    /// The integration that wrote it with that person's account; `None`: they did, or it is not known.
    pub agent: Option<CommentAgent>,
    pub created_ms: i64,
    pub updated_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentAgent {
    pub name: String,
    /// An assistant that signed in, not an API key that anything may use.
    pub ai: bool,
}

/// The agent on a task, and when its time is over by this computer's clock (`None`: given to it by a person).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    pub name: String,
    pub until_ms: Option<i64>,
}

/// An open task an agent has, as the island lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentWork {
    /// The task's id on the hub.
    pub task: String,
    pub title: String,
    pub holder: Holder,
    /// It cannot go on without a person.
    pub waits: bool,
}

/// An open hot task, as the island lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotWork {
    /// The task's id on the hub.
    pub task: String,
    pub title: String,
    /// Its board or list.
    pub place: String,
    pub due: Option<Due>,
}

impl CommentAgent {
    /// Its mark, by the name it signed in with; one we do not know gets the plain one.
    pub fn icon(&self) -> &'static str {
        Self::icon_of(&self.name)
    }

    pub fn icon_of(name: &str) -> &'static str {
        let name = name.to_lowercase();
        if name.contains("claude") {
            "isle-claude"
        } else if ["codex", "chatgpt", "openai"]
            .iter()
            .any(|known| name.contains(known))
        {
            "isle-openai"
        } else {
            "isle-sparkle-symbolic"
        }
    }
}

/// A space this person is in, and their role there (`owner`, `editor` or `viewer`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Space {
    pub id: String,
    pub name: String,
    pub role: String,
    /// What AI may do here: its owners' word and this person's own, whichever is stricter.
    pub ai: AiAccess,
}

/// What a space lets AI do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum AiAccess {
    Off,
    Read,
    /// Also where a hub says nothing of it (one before `ai` in `spaces`).
    #[default]
    Write,
}

impl AiAccess {
    fn of(space: &Value) -> Self {
        match &space["ai"] {
            Value::Null => Self::Write,
            word if word == "write" => Self::Write,
            word if word == "read" => Self::Read,
            // `off`, or a word this version does not know.
            _ => Self::Off,
        }
    }
}

/// Someone in a space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub space: String,
    pub person: String,
    pub name: String,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: u32,
    pub title: String,
    pub list: u32,
    /// Its column, on a board.
    pub column: usize,
    pub note: String,
    pub subtasks: Vec<Subtask>,
    pub tags: Vec<String>,
    pub due: Option<Due>,
    pub remind: Option<Remind>,
    /// The reminder's moment as the hub has it, beside the time it was here when it came. Windows' time zone
    /// changed, the moment is still that one: it is never told anew unless someone sets another.
    remind_ms: Option<(At, i64)>,
    pub my_day: bool,
    pub done: bool,
    /// Its id on the hub (empty: new here, not yet told).
    pub hub: String,
    /// The day it was planned for (My day is that day being today).
    pub plan_day: Option<Day>,
    pub pinned: bool,
    /// Person ids.
    pub assignees: Vec<String>,
    pub attachments: Vec<Attachment>,
    pub done_at_ms: Option<i64>,
    /// Its place in its list's order made by hand; none until someone moves it.
    pub rank: Option<String>,
    /// When it was made, by the hub (0: not told yet).
    pub created_ms: i64,
    /// How it comes again once it is done; only with a due date.
    pub repeat: Option<Rule>,
    /// The hub knows of it, or it was set here: only then is it told.
    repeat_told: bool,
    /// The hub knows of reminders before the due time: what is said of them here goes to it.
    before_told: bool,
}

impl Task {
    /// Due on another day: a repeat means that day of the month from here on, and without a day there is none.
    pub fn set_due(&mut self, due: Option<Due>) {
        let day = due.map(|due| due.day);
        if self.due.map(|due| due.day) != day {
            match (day, &mut self.repeat) {
                (Some(day), Some(rule)) => rule.on(day),
                _ => self.repeat = None,
            }
        }
        self.due = due;
        self.follow_due();
    }

    /// A reminder before the due time goes where that went, and away with it; one at its own moment stays.
    pub fn follow_due(&mut self) {
        if let Some(before) = self.remind.and_then(|remind| remind.before) {
            self.remind_before(before);
        }
    }

    /// A reminder so many minutes before the due time, which there must be.
    pub fn remind_before(&mut self, before: u32) {
        self.remind = self.due.map(|due| Remind {
            at: before_due(due, before),
            repeat: Repeat::Never,
            before: Some(before),
        });
    }

    pub fn set_repeat(&mut self, mut rule: Option<Rule>) {
        if let (Some(rule), Some(due)) = (&mut rule, self.due)
            && rule.day.is_none()
        {
            rule.on(due.day);
        }
        self.repeat = rule.filter(|_| self.due.is_some());
        self.repeat_told = true;
    }

    /// When the next one is due, if it is done on `today`.
    pub fn next_due(&self, today: Day) -> Option<Day> {
        self.repeat.as_ref()?.next(self.due?.day, today)
    }

    pub fn pc_reminder(&self, person: &str) -> bool {
        !self.done
            && self.tags.iter().any(|tag| tag == "ondaero-pc")
            && (self.assignees.is_empty() || self.assignees.iter().any(|id| id == person))
    }

    pub fn toggle_device(&mut self, tag: &str) -> bool {
        let remove = self.tags.iter().any(|t| t == tag);
        self.tags
            .retain(|t| t != "ondaero-pc" && t != "ondaero-phone");
        if !remove {
            if self.tags.len() >= MOST_TAGS {
                return false;
            }
            self.tags.push(tag.to_owned());
        }
        true
    }

    /// A tag as the hub keeps it: without its #, once whatever its case.
    pub fn add_tag(&mut self, typed: &str) -> Tagged {
        let tag: String = typed.trim_start().trim_start_matches('#').trim().into();
        let tag: String = tag.chars().take(TAG).collect();
        let low = tag.to_lowercase();
        if tag.is_empty() || self.tags.iter().any(|t| t.to_lowercase() == low) {
            return Tagged::Same;
        }
        if self.tags.len() >= MOST_TAGS {
            return Tagged::Full;
        }
        self.tags.push(tag);
        Tagged::Added
    }

    fn new(id: u32, title: &str, list: u32) -> Self {
        Self {
            id,
            title: title.to_owned(),
            list,
            column: 0,
            note: String::new(),
            subtasks: Vec::new(),
            tags: Vec::new(),
            due: None,
            remind: None,
            remind_ms: None,
            my_day: false,
            done: false,
            hub: String::new(),
            plan_day: None,
            pinned: false,
            assignees: Vec::new(),
            attachments: Vec::new(),
            done_at_ms: None,
            rank: None,
            created_ms: 0,
            repeat: None,
            repeat_told: false,
            before_told: false,
        }
    }
}

/// What a list is: one of My lists, a board of a space, or a heading in the space that only groups boards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Personal,
    Board,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct List {
    pub id: u32,
    pub name: String,
    /// One of the island's icons, by its file's name.
    pub icon: &'static str,
    pub kind: Kind,
    /// How deep in the space's tree (0 at the top).
    pub depth: u8,
    /// A board's columns, in their order.
    pub columns: Vec<Column>,
    /// Its id on the hub, and its space's.
    pub hub: String,
    pub space: String,
    /// The hub's default list (the `Tasks` of a person's own Personal space): never deleted.
    pub default: bool,
    /// Its place in its space, by the hub (none: not told).
    pub position: Option<i64>,
}

/// A board's column: its id on the hub (empty: new here, not yet told) and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub hub: String,
    pub name: String,
}

impl Column {
    /// Whether it is the one for finished work, by its name (the hub's own names for it, `work::column_for`).
    pub fn finished(&self) -> bool {
        let name = self.name.to_lowercase().replace(['_', '-'], " ");
        ["done", "готово", "сделано", "выполнено"].contains(&name.trim())
    }

    #[cfg(test)]
    fn new(name: &str) -> Self {
        Self {
            hub: String::new(),
            name: name.to_owned(),
        }
    }
}

/// How many columns a board has at most, and how long a column's name is (as the hub keeps them).
pub const MOST_COLUMNS: usize = 12;
pub const COLUMN_NAME: usize = 40;

/// The most characters the hub keeps of a task's or a step's title, a tag, a list's or a workspace's name and a
/// comment; and the most tags and steps on a task.
pub const TITLE: usize = 500;
pub const TAG: usize = 32;
pub const LIST_NAME: usize = 100;
pub const COMMENT: usize = 10_000;
pub const MOST_TAGS: usize = 20;
pub const MOST_STEPS: usize = 100;

/// What came of a tag typed for a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tagged {
    Added,
    /// Nothing typed, or the task has it.
    Same,
    /// The task has as many as it takes.
    Full,
}

/// A column's name as the hub keeps it: trimmed and cut; none if nothing is left.
fn column_name(name: &str) -> Option<String> {
    let name: String = name.trim().chars().take(COLUMN_NAME).collect();
    let name = name.trim_end().to_owned();
    (!name.is_empty()).then_some(name)
}

/// The columns of a list as the hub sends them (`columns`); none if it doesn't say.
fn columns_of(value: &Value) -> Option<Vec<Column>> {
    let columns = value.get("columns")?.as_array()?;
    Some(
        columns
            .iter()
            .filter_map(|c| {
                Some(Column {
                    hub: text(c, "id"),
                    name: column_name(&text(c, "name"))?,
                })
            })
            .collect(),
    )
}

/// What the middle of the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    MyDay,
    Next7,
    /// What is to be done before the rest (`hot`).
    Hot,
    All,
    Calendar,
    List(u32),
    /// A view made with "Create view": tasks by due date.
    Custom(u32),
}

/// How a board is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoardLook {
    #[default]
    Columns,
    Rows,
    Calendar,
}

/// One status, date or tag filter, optionally combined with an assignee.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Filter {
    #[default]
    Everything,
    Overdue,
    NoDate,
    Open,
    Completed,
    /// In My day or pinned: for one list, as All tasks has the My day page for it.
    Today,
}

/// What All tasks was narrowed to, kept under a name (views.rs).
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SavedView {
    pub id: u32,
    /// Whose it is: another person signed in here does not see it.
    pub who: String,
    pub name: String,
    pub filter: Filter,
    pub tag: Option<String>,
    /// A space's id; empty: the person's own lists.
    pub scope: Option<String>,
    /// Somebody's id; empty: tasks of nobody.
    pub person: Option<String>,
    pub more: crate::views::More,
    /// Its id at the hub; empty: the hub never heard of it.
    pub hub: String,
    /// Changed here, and the hub was not told yet.
    pub unsent: bool,
    /// Deleted here, and the hub was not told yet: seen nowhere.
    pub gone: bool,
}

/// What parts a list's rows: when they are due (in an order made by hand, nothing), or something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupBy {
    #[default]
    Due,
    Column,
    Person,
    Priority,
}

/// Where a group stands among the others (a column's place, a priority, 4 for none; 1 for nobody's), and the names
/// of its people (an empty one: someone who is gone).
pub type PartKey = (usize, Vec<String>);

/// A group of a list's rows.
pub struct RowGroup<'a> {
    pub key: PartKey,
    pub tasks: Vec<&'a Task>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    #[default]
    Auto,
    Light,
    Dark,
}

/// The window's own preferences (kept while it is open).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prefs {
    pub theme: Theme,
    /// The week's first day, 0 Sunday (as Windows' region has it).
    pub week_start: u32,
    pub start_view: View,
    pub show_done: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: Theme::Auto,
            week_start: 1,
            start_view: View::MyDay,
            show_done: true,
        }
    }
}

/// One line of the window's feed: what was done here, never a claim that anything was delivered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    pub task: Option<u32>,
    pub seen: bool,
}

#[derive(Debug, Clone)]
pub struct Board {
    pub lists: Vec<List>,
    pub tasks: Vec<Task>,
    pub feed: Vec<Note>,
    /// Invitations that wait for this person's answer.
    pub invites: crate::invites::Invites,
    pub approvals: crate::approvals::Approvals,
    /// The assistant's work on the open task.
    pub work: crate::task_work::Shown,
    /// This person's own time on their tasks.
    pub time: crate::my_time::MyTime,
    /// The window of what a task said before, or of the bin.
    pub past: crate::past::Past,
    /// What the hub finds in comments and reports for the search.
    pub said: crate::said::Search,
    /// The window of automations.
    pub automations: crate::automations::Automations,
    /// The person's own routine, as their phone shares it.
    pub routine: crate::my_routine::Routine,
    pub prefs: Prefs,
    /// Whether the page in sight shows its done tasks, where that was chosen for it; else `prefs` say.
    pub page_done: Option<bool>,
    /// The day on the clock here of a moment (ms UTC); the app gives its own, with the time zone.
    pub day_of_ms: fn(i64) -> Option<Day>,
    next: u32,
    /// This person, as the hub knows them: their id and name.
    pub me: (String, String),
    pub spaces: Vec<Space>,
    pub members: Vec<Member>,
    /// Comments by task, as the hub last sent them (asked for when a task opens).
    pub comments: HashMap<u32, Vec<Comment>>,
    /// The agents on tasks now, by the task's hub id, and how far the hub's clock is ahead.
    holders: HashMap<String, Holder>,
    holder_offset_ms: i64,
    /// How important tasks are (0 to 3) and whether they are blocked, by the task's hub id.
    marks: HashMap<String, (Option<u8>, bool)>,
    /// The hot ones, by the task's hub id.
    hot: HashSet<String>,
    /// What was said here of a task's priority and of its being hot, over what the hub says, until it has it.
    wanted: BTreeMap<String, Wanted>,
    /// The hub keeps them (an older one says nothing of them).
    marks_kept: bool,
    /// The tasks whose comments are all here since the hub last connected (others may have a few, told live).
    pub comments_read: HashSet<u32>,
    /// Whether the hub has spoken (its tasks are here).
    pub online: bool,
    /// The authenticated Hub explicitly announced a configured mail invitation path.
    pub email_invites: bool,
    /// What the hub said it offers beyond v0.5.1's tasks (`team_capabilities` in `welcome`); none from an older
    /// hub, which drops `t:"team"` and `t:"assistant_chat"` without a word.
    pub team: Option<TeamCapabilities>,
    /// The tasks and lists as the hub last had them, by id here: what `changes` compares with.
    told_tasks: HashMap<u32, Value>,
    /// When, by the hub, each task was last changed there, as far as is known here.
    told_at: HashMap<u32, i64>,
    // The hub left these cards unassigned. They appear in the first column.
    implicit_column: HashSet<u32>,
    told_lists: HashMap<u32, Value>,
    /// What was sent of them and the hub has not answered yet: it answers a change it took with the thing as it
    /// then is, and says nothing of one it did not take. `changes` compares with these first.
    sent_tasks: HashMap<u32, Sent>,
    /// Those of them told again after another's change, until the hub takes one: not over and over.
    passed_over: HashSet<u32>,
    sent_lists: HashMap<u32, Sent>,
    /// Task deletes sent and not answered, by the hub's id: when.
    sent_deletes: HashMap<String, i64>,
    /// Comments sent and not answered.
    sent_comments: Vec<Value>,
    /// Kept from the app's last run, until the hub's lists are here to put it in.
    kept: Option<Unsent>,
    /// What the hub last announced, also while its line is down.
    last_team: Option<TeamCapabilities>,
    /// New tasks typed and not added yet, by where they were being typed.
    pub quick_drafts: HashMap<Place, String>,
    /// What the last run kept and whose list or task is not here (yet).
    kept_words: Vec<Words>,
    /// Whose the drafts are.
    pub drafts_of: String,
    /// Changed here and elsewhere meanwhile: the task, and the other's title if that is what both changed.
    pub met: Vec<(u32, Option<String>)>,
    /// Changed or made here, and not to be had at the hub: said once the window is there to say it.
    pub unkept: Vec<Unkept>,
    /// How many changes wait for the hub.
    pub unsent_count: usize,
    /// Comments typed and not sent yet, by task.
    pub comment_drafts: HashMap<u32, String>,
    /// The day `my_day` was last read for.
    today: Option<Day>,
    pub layouts: HashMap<u32, BoardLook>,
    pending_layouts: HashMap<u32, BoardLook>,
    /// The person's own menu; none with a hub that does not keep it. It stays while the hub is out of reach.
    pub menu: Option<OwnMenu>,
    /// What they changed in it that the hub was not told yet.
    menu_changes: Vec<Part>,
    /// Both as sent and not answered yet, by the request: sent again if the line drops first.
    sent_layouts: HashMap<String, (u32, BoardLook)>,
    /// Orders asked of the hub and not answered yet, by their requests.
    sent_order: HashMap<String, OrderAsked>,
    /// A task asked for by a link before the hub said what there is: shown once it has.
    pub wanted_task: Option<String>,
    sent_menus: HashMap<String, Vec<Part>>,
    /// The person's views as the hub just said them.
    pub views_heard: Option<Vec<Value>>,
    /// What it has yet to hear of them: by their id, none for a deleted one. Then as sent, by the request.
    pub views_out: Vec<(String, Option<Value>)>,
    sent_views: HashMap<String, (String, Value)>,
    /// What the person hides from themselves (visibility.rs); none where the hub does not keep it.
    pub seen: Option<Visibility>,
    /// Its switches turned here that the hub has yet to hear of, and those it was told of, by their request.
    seen_turns: Vec<Turn>,
    sent_seen: HashMap<String, Turn>,
    /// The views this person sees in the order made by hand: lists by the hub's id, and `MY_DAY`.
    /// Those not sorted by itself, by due date.
    sorts: HashMap<String, Sort>,
    /// Their own places in My day, by the task's hub id.
    day_ranks: HashMap<String, String>,
    private_plans: HashMap<String, Day>,
    private_plan_query: Option<String>,
    private_plan_pending: HashMap<String, String>,
    private_plan_ready: bool,
    /// Messages for the hub made here beyond `changes` (comments, asking for them).
    pub outbox: Vec<Value>,
    /// What the app is to do for the window (files).
    pub asks: Vec<Ask>,
    /// Files on their way to tasks.
    pub uploads: crate::uploads::Uploads,
    /// Files to and from the people one shares a space or a board with.
    pub files: crate::people_files::Book,
    /// Tasks deleted here whose delete is held back while it can be undone: not told to the hub yet.
    held: Vec<u32>,
    /// Lists deleted here, to be (or being) asked of the hub.
    list_deletes: Vec<ListDelete>,
}

/// A change sent to the hub: the thing as it was sent, and when.
#[derive(Debug, Clone)]
struct Sent {
    wire: Value,
    at: i64,
}

/// A list deleted here: its hub id, when, and (once asked of the hub) the request's id.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ListDelete {
    hub: String,
    updated_ms: i64,
    request: Option<String>,
}

/// A comment, among the places drafts are kept by.
const COMMENT_PLACE: &str = "comment";

/// The hub answers a change it took at once; after this long it did not take it.
pub const ANSWER_MS: i64 = 15_000;

/// How long a delete can be undone.
pub const UNDO_FOR: std::time::Duration = std::time::Duration::from_secs(6);
/// The longest a pointer on the toast holds it: a delete waits for the hub meanwhile.
const UNDO_HELD: std::time::Duration = std::time::Duration::from_secs(60);

/// Deletes that can still be undone, the newest last: the tasks they took, and until when.
#[derive(Debug, Clone, Default)]
pub struct Undos {
    items: Vec<Undo>,
}

#[derive(Debug, Clone)]
pub struct Undo {
    /// What the toast says ("Task deleted").
    pub words: String,
    pub tasks: Vec<Task>,
    /// A move or a change instead: nothing is held back for it, each task is put as it was.
    pub moved: Vec<(Placed, Placed)>,
    pub until: std::time::Instant,
    most: std::time::Instant,
}

/// A task as it was at a moment, with its place in the person's own order of My day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    task: Task,
    /// Its column by the hub's id: others may move the columns meanwhile.
    column: String,
    day_rank: Option<String>,
    /// Its priority, and whether it is hot.
    marks: (Option<u8>, bool),
}

/// Marks of a task as the hub's `PATCH …/work` has them (`priority`, `hot`), and those of them on their way.
#[derive(Debug, Clone, Default)]
struct Wanted {
    change: Map<String, Value>,
    sent: Option<Value>,
    /// When it was first sent (0: not yet), by the hub's clock.
    since: i64,
    /// The hub could not take it just now: how many times, and when it is sent once more.
    failed: u32,
    again: i64,
}

/// The first wait before marks the hub could not take just now are sent again; twice as long each time, to a limit.
const MARKS_AGAIN_MS: i64 = 3_000;
const MARKS_AGAIN_TIMES: u32 = 5;

/// "P0" to "P3" as a number.
fn priority_of(value: &Value) -> Option<u8> {
    let n = value.as_str()?.strip_prefix('P')?.parse().ok()?;
    (n <= 3).then_some(n)
}

/// How a list's tasks follow one another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Due,
    /// P0 first, without a priority last; in each by due date.
    Priority,
    Hand,
}

impl Sort {
    pub const ALL: [Self; 3] = [Self::Due, Self::Priority, Self::Hand];

    fn wire(self) -> &'static str {
        match self {
            Self::Due => "auto",
            Self::Priority => "priority",
            Self::Hand => "manual",
        }
    }

    fn of(wire: &Value) -> Self {
        let known = Self::ALL.into_iter().find(|one| *wire == one.wire());
        known.unwrap_or_default()
    }
}

/// An own order asked of the hub, for when it says no.
#[derive(Debug, Clone)]
enum OrderAsked {
    /// How a view was asked to be sorted, and how it was before.
    Sort(String, Sort, Sort),
    /// A task's place in My day: what was asked, and the one it had.
    Day(String, String, Option<String>),
}

impl Undos {
    /// A delete that can be undone for `UNDO_FOR` from `now`.
    pub fn push(&mut self, words: String, tasks: Vec<Task>, now: std::time::Instant) {
        if tasks.is_empty() {
            return;
        }
        self.items.push(Undo {
            words,
            tasks,
            moved: Vec::new(),
            until: now + UNDO_FOR,
            most: now + UNDO_HELD,
        });
    }

    /// Tasks changed, each from the first to the second, to be put back for as long.
    pub fn push_move(
        &mut self,
        words: String,
        moved: Vec<(Placed, Placed)>,
        now: std::time::Instant,
    ) {
        self.items.push(Undo {
            words,
            tasks: Vec::new(),
            moved,
            until: now + UNDO_FOR,
            most: now + UNDO_HELD,
        });
    }

    /// The newest delete still undoable: what the toast shows.
    pub fn last(&self, now: std::time::Instant) -> Option<&Undo> {
        self.items.last().filter(|undo| undo.until > now)
    }

    /// The newest is being read: it stays until then, though not for ever.
    pub fn hold(&mut self, until: std::time::Instant) {
        if let Some(undo) = self.items.last_mut() {
            undo.until = undo.until.max(until.min(undo.most));
        }
    }

    /// The newest delete still undoable, taken to be undone (Undo, Ctrl+Z).
    pub fn undo(&mut self, now: std::time::Instant) -> Option<Undo> {
        self.last(now)?;
        self.items.pop()
    }

    /// The deletes whose time has passed, let go: their tasks' ids (their deletes now go to the hub).
    pub fn expire(&mut self, now: std::time::Instant) -> Vec<u32> {
        let (gone, kept): (Vec<Undo>, Vec<Undo>) =
            self.items.drain(..).partition(|undo| undo.until <= now);
        self.items = kept;
        gone.iter()
            .flat_map(|u| u.tasks.iter().map(|t| t.id))
            .collect()
    }

    /// Every delete let go at once (the window closing): their tasks' ids.
    pub fn drain(&mut self) -> Vec<u32> {
        self.items
            .drain(..)
            .flat_map(|u| u.tasks.into_iter().map(|t| t.id))
            .collect()
    }

    pub fn count(&self) -> usize {
        self.items.len()
    }

    /// When the next delete's time passes.
    pub fn next(&self) -> Option<std::time::Instant> {
        self.items.iter().map(|u| u.until).min()
    }
}

/// The features a hub announces in `welcome` as `team_capabilities`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TeamCapabilities {
    pub team: bool,
    pub personal_plan: bool,
    pub list_layouts: bool,
    /// The hub keeps the person's own menu (own_menu.rs).
    pub navigation: bool,
    /// The hub keeps what the person hides from themselves (visibility.rs).
    pub visibility: bool,
    pub invite_email: bool,
    pub assistant_chat: bool,
    /// The hub deletes a whole list (`t:"list"`, `op:"delete"`) and answers with `list_result`.
    pub list_delete: bool,
    pub space_manage: bool,
    /// The hub keeps boards' columns (a list's `columns`, a task's `column_id`).
    pub board_columns: bool,
    pub board_invites: bool,
    /// An invitation may be declined (`invite_decline`).
    pub invite_decline: bool,
    /// A space may be handed over to another of its people (`owner_offer`).
    pub owner_offers: bool,
    /// The hub keeps who did what with a space's people, and hands on the work of whoever is taken out.
    pub space_journal: bool,
    /// The hub keeps the order made by hand (order.rs).
    pub task_order: bool,
    /// A task may come again (again.rs).
    pub task_repeats: bool,
    /// The hub keeps the person's views of All tasks (views.rs).
    pub saved_views: bool,
    /// The hub tells what a task said before, and keeps deleted tasks for a while (past.rs).
    pub task_past: bool,
    /// Tasks may be marked as hot.
    pub hot_tasks: bool,
    /// A reminder may be so long before the due time.
    pub remind_before: bool,
    pub sort_priority: bool,
    /// The hub works by a person's rules (automations.rs).
    pub automations: bool,
    /// The hub is an Ondaero account's (a cloud hub): its devices sign in by e-mail, and it may delete the account.
    pub account: bool,
}

impl TeamCapabilities {
    /// From a `welcome`; none if the hub doesn't announce any (an older hub).
    pub fn of(welcome: &Value) -> Option<Self> {
        let said = welcome.get("team_capabilities")?.as_object()?;
        let on = |key: &str| said.get(key) == Some(&Value::Bool(true));
        Some(Self {
            team: on("team"),
            personal_plan: on("personal_plan"),
            list_layouts: on("list_layouts"),
            navigation: on("navigation"),
            visibility: on("visibility"),
            invite_email: on("invite_email"),
            assistant_chat: on("assistant_chat"),
            list_delete: on("list_delete"),
            space_manage: on("space_manage"),
            board_columns: on("board_columns"),
            board_invites: on("board_invites"),
            invite_decline: on("invite_decline"),
            owner_offers: on("owner_offers"),
            space_journal: on("space_journal"),
            task_order: on("task_order"),
            task_repeats: on("task_repeats"),
            saved_views: on("saved_views"),
            task_past: on("task_past"),
            hot_tasks: on("hot_tasks"),
            remind_before: on("remind_before"),
            sort_priority: on("sort_priority"),
            automations: on("automations"),
            account: on("account"),
        })
    }
}

/// A demo board's space (tests only).
#[cfg(test)]
pub const SPACE: &str = "Team";

#[cfg(test)]
pub const PERSONAL: u32 = 1;
#[cfg(test)]
pub const WORK: u32 = 2;
#[cfg(test)]
pub const SHOPPING: u32 = 3;

/// My day among the views put in order by hand, as the hub names it.
const MY_DAY: &str = "my_day";

impl Board {
    /// Everyone one shares a space or a board with: id and name, each once, by name.
    pub fn file_people(&self) -> Vec<(String, String)> {
        let mut people: Vec<(String, String)> = Vec::new();
        for member in &self.members {
            if !member.person.is_empty()
                && member.person != self.me.0
                && !people.iter().any(|(id, _)| *id == member.person)
            {
                people.push((
                    member.person.clone(),
                    crate::people_files::plain(&member.name),
                ));
            }
        }
        people.sort_by_key(|(_, name)| name.to_lowercase());
        people
    }

    /// The file at `path` to be offered to the person `to`, called `name`; `aloud` when the island is to say how it
    /// went. Not one larger than a person may get.
    pub fn offer_file(&mut self, to: String, name: String, path: std::path::PathBuf, aloud: bool) {
        let book = &mut self.files;
        book.trouble = None;
        if std::fs::metadata(&path).is_ok_and(|file| file.len() > crate::people_files::MOST) {
            book.trouble = Some(crate::people_files::not_sent(413));
            return;
        }
        let file = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let number = book.number();
        if aloud {
            book.aloud.insert(number);
        }
        book.sending.push((number, file, name));
        self.asks.push(Ask::Offer { number, to, path });
    }

    /// Words to be offered to the person `to`, called `name`; as `offer_file`.
    pub fn offer_text(&mut self, to: String, name: String, text: String, aloud: bool) {
        let book = &mut self.files;
        book.trouble = None;
        let number = book.number();
        if aloud {
            book.aloud.insert(number);
        }
        book.sending
            .push((number, crate::people_files::TEXT_NAME.to_owned(), name));
        self.asks.push(Ask::OfferText { number, to, text });
    }

    /// An offer said yes to, or one accepted here and not fetched yet. Whether it was asked for now.
    pub fn take_offer(&mut self, item: crate::people_files::Item) -> bool {
        let book = &mut self.files;
        if (item.waits() || book.here(&item)) && book.busy.insert(item.id.clone()) {
            book.trouble = None;
            self.asks.push(Ask::Take { item });
            return true;
        }
        false
    }

    /// Made-up tasks around `today`, for the tests.
    #[cfg(test)]
    pub fn demo(today: Day) -> Self {
        let personal = |id, name: &str, icon| List {
            id,
            name: name.to_owned(),
            icon,
            kind: Kind::Personal,
            depth: 0,
            columns: Vec::new(),
            hub: format!("l{id}"),
            space: "mine".to_owned(),
            default: false,
            position: None,
        };
        let board = |id, name: &str, icon, depth, columns: &[&str]| List {
            id,
            name: name.to_owned(),
            icon,
            kind: Kind::Board,
            depth,
            columns: columns.iter().map(|c| Column::new(c)).collect(),
            hub: format!("l{id}"),
            space: "team".to_owned(),
            default: false,
            position: None,
        };
        let flow = ["To do", "In progress", "Done"];
        let lists = vec![
            personal(PERSONAL, "Personal errands", "isle-home"),
            personal(WORK, "Work projects", "isle-laptop-symbolic"),
            personal(SHOPPING, "Shopping list", "isle-shelf"),
            board(
                10,
                "Weekend trips",
                "isle-globe",
                0,
                &["Ideas", "Booked", "Packed"],
            ),
            board(11, "Mountain cabin", "isle-sun-symbolic", 1, &flow),
            board(12, "Music & gear", "isle-music", 0, &flow),
            board(
                13,
                "Home cooking: recipes to try before the holidays and the long weekend",
                "isle-home-fill",
                0,
                &flow,
            ),
            board(14, "Side ideas", "isle-sparkle-symbolic", 0, &flow),
        ];
        let mut b = Self {
            lists,
            next: 100,
            ..Self::empty()
        };
        b.spaces = vec![
            Space {
                id: "mine".to_owned(),
                name: "Personal".to_owned(),
                role: "owner".to_owned(),
                ai: AiAccess::Write,
            },
            Space {
                id: "team".to_owned(),
                name: SPACE.to_owned(),
                role: "owner".to_owned(),
                ai: AiAccess::Write,
            },
        ];
        let d = |n: i64| today.add(n);
        let mut add = |title: &str, list, column, due: Option<Due>, my_day, tags: &[&str]| {
            let id = b.next;
            b.next += 1;
            b.tasks.push(Task {
                column,
                tags: tags.iter().map(|t| (*t).to_owned()).collect(),
                due,
                my_day,
                ..Task::new(id, title, list)
            });
            id
        };
        let at = |day, h: u32| {
            Some(Due {
                day,
                minute: Some(h * 60),
            })
        };
        let all_day = |day| Some(Due { day, minute: None });
        let water = add("Water the plants", PERSONAL, 0, all_day(d(0)), true, &[]);
        add(
            "Pick up the dry cleaning",
            PERSONAL,
            0,
            at(d(0), 17),
            false,
            &[],
        );
        add(
            "Call the dentist about the check-up",
            PERSONAL,
            0,
            all_day(d(-1)),
            false,
            &["Priority"],
        );
        add(
            "Renew the library card",
            PERSONAL,
            0,
            all_day(d(4)),
            false,
            &[],
        );
        let deck = add(
            "Draft the quarterly review deck",
            WORK,
            0,
            at(d(0), 11),
            true,
            &["Priority"],
        );
        add(
            "Reply to the supplier's quote",
            WORK,
            0,
            at(d(1), 10),
            false,
            &[],
        );
        add(
            "Plan the team offsite agenda",
            WORK,
            0,
            all_day(d(2)),
            false,
            &["Team"],
        );
        add("Tidy the shared drive", WORK, 0, None, false, &[]);
        add("Oat milk", SHOPPING, 0, None, false, &[]);
        add("Lemons", SHOPPING, 0, None, false, &[]);
        add("Coffee beans", SHOPPING, 0, all_day(d(1)), false, &[]);
        add(
            "Compare train and bus prices",
            10,
            0,
            None,
            false,
            &["Travel"],
        );
        add(
            "Book the cabin for two nights",
            11,
            1,
            all_day(d(3)),
            false,
            &["Travel"],
        );
        add(
            "Pack the warm sleeping bag",
            11,
            0,
            all_day(d(5)),
            false,
            &[],
        );
        add("Check the weather in the hills", 11, 2, None, false, &[]);
        add(
            "Restring the guitar",
            12,
            0,
            at(d(1), 19),
            false,
            &["Music"],
        );
        add("Sell the old headphones", 12, 1, None, false, &[]);
        add("Try the lentil soup", 13, 0, all_day(d(6)), false, &[]);
        if let Some(task) = b.tasks.iter_mut().find(|t| t.id == deck) {
            task.note = "Numbers from the dashboard, three slides at most.".to_owned();
            task.subtasks = vec![
                Subtask {
                    id: "s1".to_owned(),
                    title: "Collect the numbers".to_owned(),
                    done: true,
                },
                Subtask {
                    id: "s2".to_owned(),
                    title: "Write the summary slide".to_owned(),
                    done: false,
                },
            ];
        }
        if let Some(task) = b.tasks.iter_mut().find(|t| t.id == water) {
            task.remind = Some(Remind {
                at: At::new(d(0), 18, 0),
                repeat: Repeat::Weekly,
                before: None,
            });
        }
        b.feed.push(Note {
            text: "Welcome to Tasks. These tasks are made up; changes stay in this window."
                .to_owned(),
            task: None,
            seen: false,
        });
        b
    }

    pub fn list(&self, id: u32) -> Option<&List> {
        self.lists.iter().find(|l| l.id == id)
    }

    pub fn task(&self, id: u32) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
    }

    pub fn task_mut(&mut self, id: u32) -> Option<&mut Task> {
        self.tasks.iter_mut().find(|t| t.id == id)
    }

    /// Whether `task` belongs in `view` (done or not).
    fn in_view(&self, task: &Task, view: View, today: Day) -> bool {
        match view {
            View::MyDay => task.my_day || (task.pinned && !task.done),
            View::All | View::Custom(_) => true,
            // Of a list left out of All tasks: only what is this person's to do.
            View::Hot => {
                self.mark_of(&task.hub).2
                    && (self.in_all(task.list) || task.assignees.contains(&self.me.0))
            }
            View::List(id) => task.list == id,
            View::Next7 => task.due.is_some_and(|d| d.day <= today.add(6)),
            View::Calendar => task.due.is_some(),
        }
    }

    /// The tasks of a list or view, open ones first (by due date), done ones last.
    pub fn tasks_in(&self, view: View, today: Day) -> Vec<&Task> {
        self.tasks_for_filter(view, today, &Filter::Everything)
    }

    /// Whether a task has a place in the lists. Done ones may be hidden, but not those of today: a task just ticked
    /// would seem to be lost. One not stamped yet was ticked a moment ago.
    fn shows(&self, task: &Task, today: Day) -> bool {
        let day = || task.done_at_ms.and_then(self.day_of_ms);
        self.shows_done() || !task.done || day().is_none_or(|day| day >= today)
    }

    /// Whether the page in sight shows its done tasks of any day.
    pub fn shows_done(&self) -> bool {
        self.page_done.unwrap_or(self.prefs.show_done)
    }

    /// The tags of a page's own tasks, by name.
    pub fn tags_in(&self, view: View, today: Day) -> Vec<String> {
        // All tasks is "Assigned to me" too, which has every list's.
        let shown = |t: &&Task| {
            view != View::All || self.in_all(t.list) || t.assignees.contains(&self.me.0)
        };
        let here = self.tasks.iter().filter(|t| self.in_view(t, view, today));
        let here = here.filter(shown);
        let mut tags: Vec<String> = here.flat_map(|t| t.tags.iter().cloned()).collect();
        tags.sort_by_key(|tag| tag.to_lowercase());
        tags.dedup();
        tags
    }

    pub fn tasks_for_filter(&self, view: View, today: Day, filter: &Filter) -> Vec<&Task> {
        // An explicit completed-only filter temporarily overrides the display preference.
        let show_done = |t: &Task| *filter == Filter::Completed || self.shows(t, today);
        let mut tasks: Vec<&Task> = self
            .tasks
            .iter()
            .filter(|t| self.in_view(t, view, today) && show_done(t) && passes(filter, t, today))
            .collect();
        // My day by what matters first, as on the web; without a priority a task is an ordinary one.
        let weight = |t: &Task| match view {
            View::MyDay | View::Hot => (!self.is_hot(t), self.marks(t).0.unwrap_or(2)),
            _ => (false, 0),
        };
        tasks.sort_by_key(|t| (t.done, !t.pinned, weight(t), t.due.is_none(), t.due, t.id));
        if self.sort_of(view) == Sort::Priority {
            tasks.sort_by_key(|t| (t.done, self.rank_of(t)));
        }
        if self.by_hand(view) {
            tasks.sort_by_cached_key(|t| (t.done, self.place_key(t, view), t.hub.clone()));
        }
        tasks
    }

    // The order made by hand (order.rs)

    /// The hub's name for a view that can be put in order by hand; none for one that can't.
    fn order_view(&self, view: View) -> Option<String> {
        if !self.last_team.is_some_and(|team| team.task_order) {
            return None;
        }
        match view {
            View::MyDay => Some(MY_DAY.to_owned()),
            View::List(id) => self
                .list(id)
                .filter(|l| l.space != LOCAL_SPACE && !l.hub.is_empty())
                .map(|l| l.hub.clone()),
            _ => None,
        }
    }

    pub fn may_order(&self, view: View) -> bool {
        self.online && self.order_view(view).is_some()
    }

    /// Whether this person sees `view` in the order made by hand.
    pub fn by_hand(&self, view: View) -> bool {
        self.sort_of(view) == Sort::Hand
    }

    pub fn sort_of(&self, view: View) -> Sort {
        self.order_view(view)
            .and_then(|view| self.sorts.get(&view).copied())
            .unwrap_or_default()
    }

    /// A task's place by its priority: without one it is the last.
    pub fn rank_of(&self, task: &Task) -> u8 {
        self.mark_of(&task.hub).0.unwrap_or(u8::MAX)
    }

    /// Whether the hub sorts this view by priority too. My day has its own order, by what matters first.
    pub fn may_sort_by_priority(&self, view: View) -> bool {
        matches!(view, View::List(_)) && self.last_team.is_some_and(|team| team.sort_priority)
    }

    fn sorted(&mut self, view: String, sort: Sort) {
        if sort == Sort::Due {
            self.sorts.remove(&view);
        } else {
            self.sorts.insert(view, sort);
        }
    }

    pub fn set_sort(&mut self, view: View, sort: Sort, request: String) {
        let was = self.sort_of(view);
        if !self.online || was == sort {
            return;
        }
        if let Some(view) = self.order_view(view) {
            self.sent_order
                .insert(request.clone(), OrderAsked::Sort(view.clone(), sort, was));
            self.outbox
                .push(json!({"t": "team", "op": "sort_set", "request_id": request,
                "view": view, "sort": sort.wire()}));
            self.sorted(view, sort);
        }
    }

    fn place_key(&self, task: &Task, view: View) -> String {
        let own = match view {
            View::MyDay => self.day_ranks.get(&task.hub),
            _ => task.rank.as_ref(),
        };
        own.cloned().unwrap_or_else(|| {
            // One the hub has not dated yet was made just now: after the rest.
            let made = if task.created_ms > 0 {
                task.created_ms
            } else {
                9_999_999_999_999
            };
            crate::order::born_at(made, &task.hub)
        })
    }

    /// Puts a task right after `prev`, else right before `next`, in `view`'s order; whether it moved.
    pub fn put_between(
        &mut self,
        id: u32,
        view: View,
        (prev, next): (Option<u32>, Option<u32>),
        now_ms: i64,
        request: String,
    ) -> bool {
        if !self.may_order(view) {
            return false;
        }
        let Some(hub) = self
            .task(id)
            .map(|t| t.hub.clone())
            .filter(|h| !h.is_empty())
        else {
            return false;
        };
        let mut all: Vec<(u32, String, &str)> = self
            .tasks
            .iter()
            .filter(|t| t.id != id && (view == View::MyDay || view == View::List(t.list)))
            .map(|t| (t.id, self.place_key(t, view), t.hub.as_str()))
            .collect();
        all.sort_by(|a, b| (&a.1, a.2).cmp(&(&b.1, b.2)));
        let all: Vec<(u32, String)> = all.into_iter().map(|(id, key, _)| (id, key)).collect();
        let last = crate::order::born_at(now_ms, &hub);
        let salt = hub.bytes().fold(now_ms as usize, |sum, b| {
            sum.wrapping_mul(31).wrapping_add(usize::from(b))
        });
        let Some(rank) = crate::order::place_for(&all, prev, next, last, salt) else {
            return false;
        };
        if view == View::MyDay {
            self.ask_day_rank(hub, Some(rank), request);
        } else if let Some(task) = self.task_mut(id) {
            task.rank = Some(rank);
        }
        true
    }

    fn ask_day_rank(&mut self, hub: String, rank: Option<String>, request: String) {
        self.outbox.push(json!({"t": "team", "op": "day_rank_set",
            "request_id": request, "task_id": hub, "rank": rank}));
        let was = match &rank {
            Some(rank) => self.day_ranks.insert(hub.clone(), rank.clone()),
            None => self.day_ranks.remove(&hub),
        };
        let asked = OrderAsked::Day(hub, rank.unwrap_or_default(), was);
        self.sent_order.insert(request, asked);
    }

    /// The hub's answer to an order asked of it: refused, the order is as it was, unless it was changed again since.
    fn order_reply(&mut self, request: &str, ok: bool) {
        let asked = self.sent_order.remove(request);
        if ok {
            return;
        }
        // One asked after it goes back to what was before both.
        if let Some(OrderAsked::Day(hub, rank, was)) = &asked {
            for later in self.sent_order.values_mut() {
                if let OrderAsked::Day(other, _, before) = later
                    && other == hub
                    && before.as_deref().unwrap_or_default() == rank
                {
                    before.clone_from(was);
                }
            }
        }
        match asked {
            Some(OrderAsked::Sort(view, sort, was))
                if self.sorts.get(&view).copied().unwrap_or_default() == sort =>
            {
                self.sorted(view, was);
            }
            Some(OrderAsked::Day(hub, rank, was))
                if self.day_ranks.get(&hub).map_or("", String::as_str) == rank =>
            {
                match was {
                    Some(was) => self.day_ranks.insert(hub, was),
                    None => self.day_ranks.remove(&hub),
                };
            }
            _ => {}
        }
    }

    /// Where a task is now, to put it back there (`move_back`).
    pub fn placed(&self, id: u32) -> Option<Placed> {
        let task = self.task(id)?.clone();
        Some(Placed {
            column: self
                .list(task.list)
                .and_then(|l| l.columns.get(task.column))
                .map(|c| c.hub.clone())
                .unwrap_or_default(),
            day_rank: self.day_ranks.get(&task.hub).cloned(),
            marks: {
                let (priority, _, hot) = self.mark_of(&task.hub);
                (priority, hot)
            },
            task,
        })
    }

    /// A task moved from `was` to `is` put where it was; whether it could be. Only what the move changed goes back,
    /// and not what was changed again since.
    pub fn move_back(&mut self, was: &Placed, is: &Placed, request: String) -> bool {
        let (id, listed) = (was.task.id, was.task.list != is.task.list);
        if !self.task_writable(id) || !self.writable(was.task.list) {
            return false;
        }
        // Another list takes off the people who may not edit there.
        let column = self
            .list(was.task.list)
            .and_then(|l| l.columns.iter().position(|c| c.hub == was.column))
            .unwrap_or(was.task.column);
        let Some(task) = self.task_mut(id) else {
            return false;
        };
        if listed && task.list == is.task.list {
            task.list = was.task.list;
            task.column = column;
            task.assignees.clone_from(&was.task.assignees);
            task.rank.clone_from(&was.task.rank);
        } else if !listed && task.list == was.task.list {
            if was.task.column != is.task.column && task.column == is.task.column {
                task.column = column;
            }
            if task.rank == is.task.rank {
                task.rank.clone_from(&was.task.rank);
            }
        }
        if task.done == is.task.done {
            task.done = was.task.done;
        }
        if task.due == is.task.due {
            task.due = was.task.due;
            if task.remind == is.task.remind {
                task.remind = was.task.remind;
            }
        }
        if task.repeat == is.task.repeat {
            task.repeat.clone_from(&was.task.repeat);
        }
        if task.my_day == is.task.my_day {
            task.my_day = was.task.my_day;
        }
        if task.subtasks == is.task.subtasks {
            task.subtasks.clone_from(&was.task.subtasks);
        }
        let hub = task.hub.clone();
        let (priority, _, hot) = self.mark_of(&hub);
        if priority == is.marks.0 {
            self.prioritize(id, was.marks.0);
        }
        if hot == is.marks.1 {
            self.heat(id, was.marks.1);
        }
        if was.day_rank != is.day_rank && self.day_ranks.get(&hub) == is.day_rank.as_ref() {
            self.ask_day_rank(hub, was.day_rank.clone(), request);
        }
        true
    }

    /// This person changed their own order on another device.
    pub fn order_changed(&mut self, message: &Value) {
        let view = text(message, "view");
        if !view.is_empty() {
            self.sorted(view, Sort::of(&message["sort"]));
            return;
        }
        let task = text(message, "task_id");
        match message["rank"].as_str() {
            Some(rank) => self.day_ranks.insert(task, rank.to_owned()),
            None => self.day_ranks.remove(&task),
        };
    }

    /// A step dragged to another place among its task's; whether it moved.
    pub fn move_step(&mut self, id: u32, from: usize, to: usize) -> bool {
        if !self.task_writable(id) {
            return false;
        }
        let Some(task) = self.task_mut(id) else {
            return false;
        };
        if from == to || from >= task.subtasks.len() || to >= task.subtasks.len() {
            return false;
        }
        let step = task.subtasks.remove(from);
        task.subtasks.insert(to, step);
        true
    }

    /// The lines of a pasted text as steps (their bullets and ticks left out); how many there was room for.
    pub fn add_steps(&mut self, id: u32, words: &str) -> usize {
        if !self.task_writable(id) {
            return 0;
        }
        let Some(task) = self.task_mut(id) else {
            return 0;
        };
        let room = MOST_STEPS.saturating_sub(task.subtasks.len());
        let steps: Vec<Subtask> = step_lines(words)
            .take(room)
            .map(|title| Subtask {
                id: String::new(),
                title,
                done: false,
            })
            .collect();
        let count = steps.len();
        task.subtasks.extend(steps);
        count
    }

    /// The done tasks "Clear completed" takes from `view` (shown or not): only those this person may change.
    pub fn completed_in(&self, view: View, today: Day) -> Vec<u32> {
        self.tasks
            .iter()
            .filter(|t| t.done && self.in_view(t, view, today) && self.writable(t.list))
            .map(|t| t.id)
            .collect()
    }

    /// The tasks due on `day` (in Next 7 days, today's block takes the overdue too).
    pub fn due_on(&self, day: Day, today: Day) -> Vec<&Task> {
        let mut tasks: Vec<&Task> = self
            .tasks
            .iter()
            .filter(|t| self.shows(t, today) && t.due.is_some())
            .filter(|t| {
                let due = t.due.map(|d| d.day).unwrap_or(day);
                due == day || (day == today && due < today && !t.done)
            })
            .collect();
        tasks.sort_by_key(|t| (t.done, t.due, t.id));
        tasks
    }

    /// All tasks grouped as "Overdue", "Today" (with those done late), "Tomorrow", "Upcoming", "No date".
    pub fn groups(&self, tasks: &[&Task], today: Day) -> [Vec<u32>; 5] {
        let mut groups: [Vec<u32>; 5] = Default::default();
        for t in tasks {
            let index = match t.due.map(|d| d.day) {
                Some(day) if day < today && !t.done => 0,
                Some(day) if day <= today => 1,
                Some(day) if day == today.add(1) => 2,
                Some(_) => 3,
                None => 4,
            };
            groups[index].push(t.id);
        }
        groups
    }

    /// What a list's rows may be grouped by, other than when they are due.
    pub fn groupings(&self, list: u32) -> Vec<GroupBy> {
        let Some(l) = self.list(list) else {
            return Vec::new();
        };
        let mut all = vec![GroupBy::Due];
        if !l.columns.is_empty() {
            all.push(GroupBy::Column);
        }
        if l.kind == Kind::Board {
            all.push(GroupBy::Person);
        }
        if self.marks_kept && !l.hub.is_empty() {
            all.push(GroupBy::Priority);
        }
        all
    }

    /// What a list is known by where its choices are kept; a list of this computer's own has only its name.
    pub fn list_key(&self, list: u32) -> String {
        self.list(list).map_or_else(String::new, |l| {
            if l.hub.is_empty() {
                format!("local:{}", l.name)
            } else {
                l.hub.clone()
            }
        })
    }

    /// Which group a task belongs to, each to one: that of several people stands under all their names. The groups
    /// stand in this order.
    pub fn part_of(&self, task: &Task, by: GroupBy) -> PartKey {
        match by {
            GroupBy::Due => (0, Vec::new()),
            GroupBy::Column => (task.column, Vec::new()),
            GroupBy::Priority => (self.marks(task).0.map_or(4, usize::from), Vec::new()),
            GroupBy::Person if task.assignees.is_empty() => (1, Vec::new()),
            GroupBy::Person => {
                let people = task.assignees.iter();
                let mut names: Vec<String> = people.map(|id| self.person_name(id)).collect();
                names.sort_by_key(|name| name.to_lowercase());
                (0, names)
            }
        }
    }

    /// A list's tasks parted by `by`, as they come within each.
    pub fn parts<'a>(&self, tasks: &[&'a Task], by: GroupBy) -> Vec<RowGroup<'a>> {
        let mut parts: BTreeMap<PartKey, Vec<&'a Task>> = BTreeMap::new();
        for task in tasks {
            parts.entry(self.part_of(task, by)).or_default().push(task);
        }
        parts
            .into_iter()
            .map(|(key, tasks)| RowGroup { key, tasks })
            .collect()
    }

    /// Open tasks that could go into My day: hot, overdue, due today or within two days. Shown, never added on their own.
    pub fn suggestions(&self, today: Day) -> Vec<&Task> {
        let mut tasks: Vec<&Task> = self
            .tasks
            .iter()
            .filter(|t| !t.my_day && !t.done)
            .filter(|t| self.hot_for_me(t) || t.due.is_some_and(|d| d.day <= today.add(2)))
            .collect();
        tasks.sort_by_key(|t| (!self.hot_for_me(t), t.due.is_none(), t.due, t.id));
        tasks
    }

    /// How many open tasks are overdue, and due today, that My day doesn't show.
    pub fn due_unpicked(&self, today: Day) -> (usize, usize) {
        let days: Vec<Day> = self
            .tasks
            .iter()
            .filter(|t| !t.done && !self.in_view(t, View::MyDay, today))
            .filter_map(|t| t.due.map(|due| due.day))
            .collect();
        (
            days.iter().filter(|day| **day < today).count(),
            days.iter().filter(|day| **day == today).count(),
        )
    }

    /// A new task in `list` (a board's first column, or `column`); none without a title.
    pub fn add(
        &mut self,
        title: &str,
        list: u32,
        column: usize,
        due: Option<Due>,
        my_day: bool,
    ) -> Option<u32> {
        let title = title.trim();
        if title.is_empty() || self.list(list).is_none() {
            return None;
        }
        if !self.writable(list) {
            return None;
        }
        let id = self.next;
        self.next += 1;
        self.tasks.push(Task {
            column,
            due,
            my_day,
            ..Task::new(id, title, list)
        });
        Some(id)
    }

    /// Parse only a trailing schedule so titles such as "Tomorrow is Friday"
    /// and arbitrary numbers in a title are left alone.
    pub fn quick_add(
        &mut self,
        input: &str,
        list: u32,
        column: usize,
        day: Option<Day>,
        my_day: bool,
        today: Day,
    ) -> Option<u32> {
        let mut title = input.trim();
        let mut device = None;
        let mut tags = Vec::new();
        while let Some((rest, word)) = title.rsplit_once(char::is_whitespace) {
            match word.to_lowercase().as_str() {
                "@pc" | "@пк" => {
                    device.get_or_insert("ondaero-pc");
                }
                "@phone" | "@телефон" => {
                    device.get_or_insert("ondaero-phone");
                }
                _ if word.starts_with('#')
                    && word.len() > 1
                    && word.chars().count() <= 33
                    && tags.len() < 19 =>
                {
                    let tag = word[1..].to_string();
                    if !tags.contains(&tag) {
                        tags.push(tag);
                    }
                }
                _ => break,
            }
            title = rest.trim_end();
        }
        tags.reverse();
        let time = title
            .rsplit_once(char::is_whitespace)
            .and_then(|(rest, word)| {
                let (h, m) = word.split_once(':')?;
                if h.len() > 2
                    || m.len() != 2
                    || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit())
                {
                    return None;
                }
                let (hour, minute) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
                (hour < 24 && minute < 60).then_some((rest.trim_end(), hour * 60 + minute))
            });
        let mut due = day.map(|day| Due { day, minute: None });
        // "tomorrow at 10:00" / "завтра в 10:00": the little word before the time goes with it.
        let before = time.map_or(title, |(text, _)| without_last(text, &["at", "в", "во"]));
        if let Some((rest, day)) = day_said(before, today) {
            due = Some(Due {
                day,
                minute: time.map(|(_, m)| m),
            });
            title = rest;
        }
        let id = self.add(title, list, column, due, my_day)?;
        let task = self.task_mut(id)?;
        task.tags = tags;
        if let Some(tag) = device {
            task.tags.retain(|t| t != tag);
            task.toggle_device(tag);
        }
        Some(id)
    }

    pub fn add_list(&mut self, name: &str) -> Option<u32> {
        let space = self.own_space()?;
        self.add_list_in(name, space, Kind::Personal)
    }

    /// Add a board to the space represented by this existing shared list, never to one's personal space.
    pub fn add_team_list(&mut self, anchor: u32, name: &str) -> Option<u32> {
        let list = self.list(anchor)?;
        if list.kind != Kind::Board || !self.teams() || !self.writable(anchor) {
            return None;
        }
        self.add_list_in(name, list.space.clone(), Kind::Board)
    }

    pub fn add_to_space(&mut self, space: &str, name: &str) -> Option<u32> {
        if !self.teams()
            || space.starts_with("board:")
            || !matches!(self.role(space), "editor" | "owner")
            || !self.shared_spaces().iter().any(|s| s.id == space)
        {
            return None;
        }
        self.add_list_in(name, space.to_string(), Kind::Board)
    }

    /// A space's lists by their places; one not placed yet stays after them.
    fn arrange_lists(&mut self, space: &str) {
        let at: Vec<usize> = (0..self.lists.len())
            .filter(|i| self.lists[*i].space == space)
            .collect();
        let mut lists: Vec<List> = at.iter().map(|i| self.lists[*i].clone()).collect();
        lists.sort_by_key(|l| l.position.unwrap_or(i64::MAX));
        for (i, list) in at.into_iter().zip(lists) {
            self.lists[i] = list;
        }
    }

    /// Whether a list can be dragged among those of its space: the order is one for everyone in it.
    pub fn list_movable(&self, id: u32) -> bool {
        self.list(id).is_some_and(|list| {
            self.writable(id)
                && (list.space == LOCAL_SPACE || (self.online && !list.hub.is_empty()))
                && self.lists.iter().filter(|l| l.space == list.space).count() > 1
        })
    }

    /// A list dragged to `to` among the others of its space; whether it moved.
    pub fn place_list(&mut self, id: u32, to: usize) -> bool {
        if !self.list_movable(id) {
            return false;
        }
        let Some(space) = self.list(id).map(|l| l.space.clone()) else {
            return false;
        };
        let at: Vec<usize> = (0..self.lists.len())
            .filter(|i| self.lists[*i].space == space)
            .collect();
        let mut lists: Vec<List> = at.iter().map(|i| self.lists[*i].clone()).collect();
        let Some(from) = lists.iter().position(|l| l.id == id) else {
            return false;
        };
        let list = lists.remove(from);
        let to = to.min(lists.len());
        lists.insert(to, list);
        for (n, (i, mut list)) in at.into_iter().zip(lists).enumerate() {
            if space != LOCAL_SPACE {
                list.position = Some(n as i64);
            }
            self.lists[i] = list;
        }
        from != to
    }

    /// Where `place_list` puts a list for it to go one up or down among those shown; none at the end.
    pub fn list_beside(&self, id: u32, up: bool) -> Option<usize> {
        if !self.list_movable(id) {
            return None;
        }
        let space = &self.list(id)?.space;
        let all: Vec<&List> = self.lists.iter().filter(|l| l.space == *space).collect();
        let shown: Vec<usize> = (0..all.len())
            .filter(|at| all[*at].id == id || !self.list_hidden(all[*at]))
            .collect();
        let at = shown.iter().position(|at| all[*at].id == id)?;
        let beside = if up { at.checked_sub(1)? } else { at + 1 };
        shown.get(beside).copied()
    }

    fn add_list_in(&mut self, name: &str, space: String, kind: Kind) -> Option<u32> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let id = self.next;
        self.next += 1;
        // After the last of My lists, before the space's boards.
        let at = self
            .lists
            .iter()
            .position(|l| l.kind == Kind::Board)
            .unwrap_or(self.lists.len());
        self.lists.insert(
            at,
            List {
                id,
                name: name.to_owned(),
                icon: "isle-list",
                kind,
                depth: 0,
                columns: Vec::new(),
                hub: String::new(),
                space,
                default: false,
                position: None,
            },
        );
        Some(id)
    }

    /// Whether this person may add, rename and delete `list`'s columns: a board's, and they its owner or editor.
    pub fn columns_editable(&self, list: u32) -> bool {
        self.writable(list)
            && self.list(list).is_some_and(|l| {
                l.kind == Kind::Board
                    || (self.board_columns() && !l.hub.is_empty() && l.space != LOCAL_SPACE)
            })
    }

    /// Move by insertion, preserving the identity of every column and task.
    pub fn move_column(&mut self, list: u32, from: usize, to: usize) -> bool {
        if from == to || !self.columns_editable(list) || !self.online || !self.board_columns() {
            return false;
        }
        let Some(board) = self.lists.iter_mut().find(|l| l.id == list) else {
            return false;
        };
        if from >= board.columns.len() || to >= board.columns.len() {
            return false;
        }
        let column = board.columns.remove(from);
        board.columns.insert(to, column);
        for task in self.tasks.iter_mut().filter(|t| t.list == list) {
            // The normal wire comparison maps null to the first column. If that
            // slot changes, explicitly send its original ID for unassigned cards.
            if task.column == 0
                && (from == 0 || to == 0)
                && self.implicit_column.contains(&task.id)
                && let Some(told) = self.told_tasks.get_mut(&task.id)
            {
                told["column_id"] = Value::Null;
            }
            task.column = match task.column {
                i if i == from => to,
                i if from < i && i <= to => i - 1,
                i if to <= i && i < from => i + 1,
                i => i,
            };
        }
        true
    }

    /// A column after the board's last; whether it was added.
    pub fn add_column(&mut self, list: u32, name: &str) -> bool {
        let Some(name) = column_name(name) else {
            return false;
        };
        if !self.columns_editable(list) {
            return false;
        }
        match self.lists.iter_mut().find(|l| l.id == list) {
            Some(l) if l.columns.len() < MOST_COLUMNS => {
                l.columns.push(Column {
                    hub: String::new(),
                    name,
                });
                true
            }
            _ => false,
        }
    }

    /// A column given another name; whether it was.
    pub fn rename_column(&mut self, list: u32, column: usize, name: &str) -> bool {
        let Some(name) = column_name(name) else {
            return false;
        };
        if !self.columns_editable(list) {
            return false;
        }
        match self
            .lists
            .iter_mut()
            .find(|l| l.id == list)
            .and_then(|l| l.columns.get_mut(column))
        {
            Some(c) => {
                c.name = name;
                true
            }
            None => false,
        }
    }

    /// Whether `column` of `list` can be deleted here: one of at least two, by the board's owner or editor.
    pub fn column_deletable(&self, list: u32, column: usize) -> bool {
        self.columns_editable(list)
            && self
                .list(list)
                .is_some_and(|l| l.columns.len() >= 2 && column < l.columns.len())
    }

    /// Where the column the hub knows as `hub` is on its board now.
    pub fn column_by_hub(&self, list: u32, hub: &str) -> Option<usize> {
        self.list(list)?.columns.iter().position(|c| c.hub == hub)
    }

    /// How many tasks are in a board's column.
    pub fn tasks_in_column(&self, list: u32, column: usize) -> usize {
        self.tasks
            .iter()
            .filter(|t| t.list == list && t.column == column)
            .count()
    }

    /// The column a deleted column's tasks go to: the first other one.
    pub fn column_heir(&self, list: u32, column: usize) -> Option<&Column> {
        self.list(list)?
            .columns
            .iter()
            .enumerate()
            .find(|(i, _)| *i != column)
            .map(|(_, c)| c)
    }

    /// A column deleted, its tasks moved to the first other column; how many moved (none if it can't be deleted).
    pub fn delete_column(&mut self, list: u32, column: usize) -> Option<usize> {
        if !self.column_deletable(list, column) {
            return None;
        }
        if let Some(l) = self.lists.iter_mut().find(|l| l.id == list) {
            l.columns.remove(column);
        }
        let mut moved = 0;
        for task in self.tasks.iter_mut().filter(|t| t.list == list) {
            if task.column == column {
                // The first other column is the first once this one is gone.
                task.column = 0;
                moved += 1;
            } else if task.column > column {
                task.column -= 1;
            }
        }
        Some(moved)
    }

    /// A card one column left or right, within its board.
    pub fn shift(&mut self, id: u32, right: bool) -> bool {
        let Some(columns) = self
            .task(id)
            .and_then(|t| self.list(t.list))
            .map(|l| l.columns.len())
        else {
            return false;
        };
        let Some(task) = self.task_mut(id) else {
            return false;
        };
        let to = if right {
            task.column + 1
        } else {
            task.column.wrapping_sub(1)
        };
        if to >= columns {
            return false;
        }
        self.put_in_column(id, to);
        true
    }

    /// A card into a column of its board. Into the one for finished work it is done with it, out of it open again;
    /// between the others that stays as it was. What its being done changed to, if it did.
    pub fn put_in_column(&mut self, id: u32, to: usize) -> Option<bool> {
        let task = self.task(id)?;
        let (from, was) = (task.column, task.done);
        let columns = &self.list(task.list)?.columns;
        let finished = |at: usize| columns.get(at).is_some_and(Column::finished);
        let done = match (finished(from), finished(to)) {
            (_, true) if from != to => true,
            (true, false) => false,
            _ => was,
        };
        let task = self.task_mut(id)?;
        task.column = to;
        task.done = done;
        (done != was).then_some(done)
    }

    /// Moves a task to another list: a board's first column, its date and reminder kept.
    pub fn move_to(&mut self, id: u32, list: u32) -> bool {
        // Never between this computer's own lists and a hub's: those move all at once, when asked (`move_local`).
        let local = self.local_lists();
        let from = self.task(id).map(|t| local.contains(&t.list));
        if self.list(list).is_none() || from != Some(local.contains(&list)) {
            return false;
        }
        match self.task_mut(id) {
            Some(task) => {
                task.list = list;
                task.column = 0;
                // Its place was among the other list's.
                if task.rank.is_some() {
                    task.rank = Some(crate::order::born_at(task.created_ms, &task.hub));
                }
                true
            }
            None => false,
        }
    }

    pub fn delete(&mut self, id: u32) -> Option<Task> {
        let at = self.tasks.iter().position(|t| t.id == id)?;
        Some(self.tasks.remove(at))
    }

    /// Tasks deleted here, their deletes held back (not told to the hub) until `release`d, so they can be undone;
    /// the tasks, to put back. Only those this person may change.
    pub fn delete_held(&mut self, ids: &[u32]) -> Vec<Task> {
        let mut gone = Vec::new();
        for &id in ids {
            if !self.task_writable(id) {
                continue;
            }
            if let Some(task) = self.delete(id) {
                self.held.push(id);
                gone.push(task);
            }
        }
        gone
    }

    /// Deleted tasks put back (Undo): what the hub was told of them stands, so nothing goes to it. Not one the hub
    /// meanwhile deleted itself, nor one whose list is gone.
    pub fn restore(&mut self, tasks: Vec<Task>) -> usize {
        let mut back = 0;
        for task in tasks {
            let held = self.held.contains(&task.id);
            self.held.retain(|id| *id != task.id);
            let known = task.hub.is_empty() || self.hub_id(task.id).is_some();
            if held && known && self.writable(task.list) && self.task(task.id).is_none() {
                // Told again if the hub's answer to it is still to come: it may never have had it.
                self.sent_tasks.remove(&task.id);
                self.tasks.push(task);
                back += 1;
            }
        }
        back
    }

    /// Held deletes let go: told to the hub with the next changes.
    pub fn release(&mut self, ids: &[u32]) {
        self.held.retain(|id| !ids.contains(id));
    }

    /// Whether `list` can be deleted here: the hub deletes lists, it isn't the default one, and this person may
    /// change it.
    pub fn list_deletable(&self, list: u32) -> bool {
        (self.team.is_some_and(|team| team.list_delete) || self.local_lists().contains(&list))
            && self.list(list).is_some_and(|l| {
                !l.default && !l.space.starts_with("board:") && self.writable(l.id)
            })
    }

    /// Whether `list` can be renamed here.
    pub fn list_renamable(&self, list: u32) -> bool {
        self.writable(list)
    }

    /// How many tasks are in `list` (what goes with it if it is deleted).
    pub fn tasks_of(&self, list: u32) -> usize {
        self.tasks.iter().filter(|t| t.list == list).count()
    }

    /// `list` deleted here with its tasks; the hub is asked to delete it (now, or once it is back); how many tasks
    /// went. None if it may not be deleted.
    pub fn delete_list(&mut self, list: u32, now_ms: i64) -> Option<usize> {
        if !self.list_deletable(list) {
            return None;
        }
        let at = self.lists.iter().position(|l| l.id == list)?;
        let gone = self.lists.remove(at);
        let known =
            self.told_lists.remove(&list).is_some() | self.sent_lists.remove(&list).is_some();
        let n = self.forget_list(list, &gone.hub);
        if known && !gone.hub.is_empty() {
            self.list_deletes.push(ListDelete {
                hub: gone.hub,
                updated_ms: now_ms,
                request: None,
            });
        }
        Some(n)
    }

    /// A list's tasks taken away here, with what the hub was told of them (the hub deletes them with the list, so
    /// nothing goes to it for them); how many.
    fn forget_list(&mut self, list: u32, hub: &str) -> usize {
        let ids: Vec<u32> = self
            .tasks
            .iter()
            .filter(|t| t.list == list)
            .map(|t| t.id)
            .collect();
        self.tasks.retain(|t| t.list != list);
        for id in &ids {
            self.comments.remove(id);
        }
        let stays = |id: &u32, wire: &Value| {
            !ids.contains(id) && (hub.is_empty() || text(wire, "list_id") != hub)
        };
        self.told_tasks.retain(|id, told| stays(id, told));
        self.sent_tasks.retain(|id, sent| stays(id, &sent.wire));
        self.sent_lists.remove(&list);
        self.held.retain(|id| !ids.contains(id));
        ids.len()
    }

    /// Tasks with every word of `query` in the title, note, subtasks or tags (any case and order, "ё" as "е"),
    /// open ones first. A `#word` is looked for among the tags only. The web app finds the same.
    pub fn search(&self, query: &str) -> Vec<&Task> {
        let plain = |text: &str| text.to_lowercase().replace('ё', "е");
        let query = plain(query);
        let words: Vec<&str> = query.split_whitespace().filter(|w| *w != "#").collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<&Task> = self
            .tasks
            .iter()
            .filter(|t| {
                let tags: Vec<String> = t.tags.iter().map(|tag| plain(tag)).collect();
                let mut texts = vec![plain(&t.title), plain(&crate::note::words_of(&t.note))];
                texts.extend(t.subtasks.iter().map(|s| plain(&s.title)));
                words.iter().all(|word| match word.strip_prefix('#') {
                    Some(tag) => tags.iter().any(|x| x.contains(tag)),
                    None => texts.iter().chain(&tags).any(|x| x.contains(word)),
                })
            })
            .collect();
        found.sort_by_key(|t| (t.done, t.due.is_none(), t.due, t.id));
        found
    }

    /// Every tag in use, in order of first use.
    pub fn tags(&self) -> Vec<String> {
        let mut tags: Vec<String> = Vec::new();
        for tag in self.tasks.iter().flat_map(|t| &t.tags) {
            if !tags.contains(tag) {
                tags.push(tag.clone());
            }
        }
        tags
    }

    /// Whether the hub is there and has not taken what was last changed in this task (`now_ms` by its clock).
    pub fn unheard(&self, id: u32, now_ms: i64) -> bool {
        let sent = self.sent_tasks.get(&id).map(|sent| sent.at);
        let marked = (self.task(id))
            .and_then(|task| self.wanted.get(&task.hub))
            .map(|wanted| wanted.since)
            .filter(|since| *since > 0);
        let mut both = sent.into_iter().chain(marked);
        self.online && both.any(|at| at + ANSWER_MS <= now_ms)
    }

    /// When the next change sent should have been answered.
    pub fn next_unheard(&self, now_ms: i64) -> Option<i64> {
        let marked = self.wanted.values().map(|wanted| wanted.since);
        let sent = self.sent_tasks.values().map(|sent| sent.at);
        let due = sent
            .chain(marked.filter(|since| *since > 0))
            .map(|at| at + ANSWER_MS);
        due.filter(|at| self.online && *at > now_ms).min()
    }

    /// Whether the hub has this task at all: it can be as it is there.
    pub fn at_hub(&self, id: u32) -> bool {
        self.told_tasks.contains_key(&id)
    }

    /// As if the hub had answered everything sent to it.
    #[cfg(test)]
    pub fn take_all_as_told(&mut self) {
        for (id, sent) in self.sent_tasks.drain() {
            self.told_tasks.insert(id, sent.wire);
        }
    }

    /// A change the hub did not take, sent once more with the next ones.
    pub fn send_again(&mut self, id: u32) {
        self.sent_tasks.remove(&id);
        let hub = self.task(id).map(|task| task.hub.clone());
        if let Some(wanted) = hub.and_then(|hub| self.wanted.get_mut(&hub)) {
            (wanted.since, wanted.again) = (0, 0);
        }
    }

    /// When marks the hub could not take just now are sent once more.
    pub fn marks_again(&self) -> Option<i64> {
        let waiting = self.wanted.values().filter(|one| one.sent.is_none());
        let again = waiting.map(|one| one.again).filter(|at| *at > 0);
        again.min().filter(|_| self.online)
    }

    /// A task as the hub has it, without the change it did not take.
    pub fn as_at_hub(&mut self, id: u32, clock: &Clock) {
        if let Some(told) = self.told_tasks.get(&id).cloned() {
            self.sent_tasks.remove(&id);
            let hub = self.task(id).map(|task| task.hub.clone());
            self.wanted.remove(&hub.unwrap_or_default());
            self.hub_task(&told, clock);
        }
    }

    /// The next file on its way to a task asked of the app, if none goes now.
    pub fn send_files(&mut self) {
        let mut uploads = std::mem::take(&mut self.uploads);
        let next = uploads.next(|task| self.files_on(task));
        self.uploads = uploads;
        self.asks.extend(next);
    }

    /// The files of the task with this hub id.
    pub fn files_on(&self, task: &str) -> Vec<Attachment> {
        self.task_by_hub(task)
            .and_then(|id| self.task(id))
            .map(|task| task.attachments.clone())
            .unwrap_or_default()
    }

    pub fn note(&mut self, text: String, task: Option<u32>) {
        self.feed.insert(
            0,
            Note {
                text,
                task,
                seen: false,
            },
        );
        self.feed.truncate(30);
    }

    pub fn unseen(&self) -> usize {
        self.feed.iter().filter(|n| !n.seen).count()
            + self.invites.items.len()
            + self.approvals.waiting.len()
    }
}

/// The hub's moments (ms UTC) and the wall clock here, both ways; and today.
pub struct Clock<'a> {
    pub at_of: &'a dyn Fn(i64) -> Option<At>,
    pub ms_of: &'a dyn Fn(At) -> Option<i64>,
    pub today: Day,
}

/// Something only the app can do for the window: over HTTP, or with a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// The offers of spaces to and from this person; the question's number.
    Offers(u64),
    /// What the assistants ask to do; the question's number.
    Approvals(u64),
    /// An assistant's work on a task (by its hub id); the question's number.
    Work {
        number: u64,
        task: String,
    },
    /// This person's own time on their tasks: read, started, stopped.
    Time(crate::my_time::Request),
    /// What a task said before, or the bin: read, and put back.
    Past(crate::past::Request),
    /// What was written under tasks with the words of the search.
    Said(crate::said::Request),
    /// The person's automations: read, and changed.
    Rules(crate::automations::Request),
    /// What was pressed on a step of the routine, as the hub's message.
    Routine(serde_json::Value),
    /// A task taken from the assistant that has it.
    Free {
        task: String,
    },
    /// A page of the web, in the browser.
    Web(String),
    /// The person's yes or no to one of it.
    Decide {
        id: String,
        yes: bool,
    },
    /// A file put on a task (by its hub id).
    Upload {
        number: u64,
        task: String,
        path: std::path::PathBuf,
        stop: crate::uploads::Stop,
    },
    /// A picture of a task fetched to be shown in Tasks.
    Picture {
        id: String,
        name: String,
    },
    /// A file of a task saved to Downloads.
    Save {
        id: String,
        name: String,
    },
    /// A file of a task fetched and opened.
    Open {
        id: String,
        name: String,
    },
    /// A file taken off its task.
    Remove {
        id: String,
        name: String,
    },
    /// A task's marks (by its hub id): what of them changed, as the hub takes it.
    Marks {
        task: String,
        change: Value,
    },
    /// A file offered to a person; `number` is its row while it goes to the hub.
    Offer {
        number: u64,
        to: String,
        path: std::path::PathBuf,
    },
    /// Words offered to a person, as a file of their own.
    OfferText {
        number: u64,
        to: String,
        text: String,
    },
    /// An offer said yes to (if it still waits), fetched, checked and saved.
    Take {
        item: crate::people_files::Item,
    },
    Answer {
        id: String,
        answer: crate::people_files::Answer,
    },
    /// Who this person takes no files from, asked for.
    Blocks,
    Unblock {
        person: String,
    },
}

const WRITERS: [&str; 2] = ["owner", "editor"];

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub fn minute_of(text: &str) -> Option<u32> {
    let (hour, minute) = text.split_once(':')?;
    let (hour, minute): (u32, u32) = (hour.parse().ok()?, minute.parse().ok()?);
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

fn repeat_of(text: &str) -> Repeat {
    match text {
        "daily" => Repeat::Daily,
        "weekly" => Repeat::Weekly,
        "monthly" => Repeat::Monthly,
        "yearly" => Repeat::Yearly,
        _ => Repeat::Never,
    }
}

fn repeat_word(repeat: Repeat) -> Value {
    match repeat {
        Repeat::Never => Value::Null,
        Repeat::Daily => json!("daily"),
        Repeat::Weekly => json!("weekly"),
        Repeat::Monthly => json!("monthly"),
        Repeat::Yearly => json!("yearly"),
    }
}

fn comment_of(value: &Value) -> Option<Comment> {
    Some(Comment {
        id: value.get("id")?.as_str()?.to_owned(),
        text: text(value, "text"),
        by: text(value, "by"),
        by_name: text(value, "by_name"),
        agent: value["agent"]["name"].as_str().map(|name| CommentAgent {
            name: name.to_owned(),
            ai: value["agent"]["kind"] == "oauth",
        }),
        created_ms: value["created_ms"].as_i64().unwrap_or(0),
        updated_ms: value["updated_ms"].as_i64().unwrap_or(0),
    })
}

impl Board {
    /// Nothing yet: the hub fills it.
    pub fn empty() -> Self {
        Self {
            lists: Vec::new(),
            tasks: Vec::new(),
            feed: Vec::new(),
            invites: crate::invites::Invites::default(),
            approvals: crate::approvals::Approvals::default(),
            work: crate::task_work::Shown::default(),
            time: crate::my_time::MyTime::default(),
            past: crate::past::Past::default(),
            said: crate::said::Search::default(),
            automations: crate::automations::Automations::default(),
            routine: Default::default(),
            prefs: Prefs::default(),
            page_done: None,
            day_of_ms: |ms| Some(Day::from_number(ms.div_euclid(86_400_000))),
            next: 1,
            me: (String::new(), String::new()),
            spaces: Vec::new(),
            members: Vec::new(),
            comments: HashMap::new(),
            holders: HashMap::new(),
            holder_offset_ms: 0,
            marks: HashMap::new(),
            hot: HashSet::new(),
            wanted: BTreeMap::new(),
            marks_kept: false,
            comments_read: HashSet::new(),
            online: false,
            email_invites: false,
            team: None,
            told_tasks: HashMap::new(),
            told_at: HashMap::new(),
            implicit_column: HashSet::new(),
            told_lists: HashMap::new(),
            sent_tasks: HashMap::new(),
            passed_over: HashSet::new(),
            sent_lists: HashMap::new(),
            sent_deletes: HashMap::new(),
            sent_comments: Vec::new(),
            kept: None,
            last_team: None,
            quick_drafts: HashMap::new(),
            kept_words: Vec::new(),
            drafts_of: String::new(),
            met: Vec::new(),
            unkept: Vec::new(),
            unsent_count: 0,
            comment_drafts: HashMap::new(),
            today: None,
            layouts: HashMap::new(),
            pending_layouts: HashMap::new(),
            menu: None,
            menu_changes: Vec::new(),
            sent_layouts: HashMap::new(),
            sent_order: HashMap::new(),
            sent_menus: HashMap::new(),
            views_heard: None,
            views_out: Vec::new(),
            sent_views: HashMap::new(),
            seen: None,
            seen_turns: Vec::new(),
            sent_seen: HashMap::new(),
            sorts: HashMap::new(),
            wanted_task: None,
            day_ranks: HashMap::new(),
            private_plans: HashMap::new(),
            private_plan_query: None,
            private_plan_pending: HashMap::new(),
            private_plan_ready: false,
            outbox: Vec::new(),
            asks: Vec::new(),
            uploads: crate::uploads::Uploads::default(),
            files: crate::people_files::Book::default(),
            held: Vec::new(),
            list_deletes: Vec::new(),
        }
    }

    /// This person's role in a space ("" if not in it).
    /// Whether the person may go out of `space` (or off a board shared alone) themselves. A space keeps an owner: the
    /// only one hands it over first.
    pub fn may_leave(&self, space: &str) -> bool {
        let others_own =
            |m: &Member| m.space == space && m.role == "owner" && m.person != self.me.0;
        self.teams()
            && space != LOCAL_SPACE
            && self.own_space().as_deref() != Some(space)
            && match self.role(space) {
                "" => false,
                "owner" => self.members.iter().any(others_own),
                _ => true,
            }
    }

    pub fn role(&self, space: &str) -> &str {
        self.spaces
            .iter()
            .find(|s| s.id == space)
            .map_or("", |s| s.role.as_str())
    }

    /// What AI may do in `space`.
    pub fn ai_in(&self, space: &str) -> AiAccess {
        self.spaces
            .iter()
            .find(|s| s.id == space)
            .map_or(AiAccess::Write, |s| s.ai)
    }

    /// Whether this person may put tasks in `list` and change them.
    pub fn writable(&self, list: u32) -> bool {
        self.list(list)
            .is_some_and(|l| WRITERS.contains(&self.role(&l.space)))
    }

    /// The task to its board's column of one of these names (in small letters), if it has one and may be moved.
    pub fn move_to_stage(&mut self, id: u32, names: &[&str]) -> bool {
        let Some(task) = self.task(id).filter(|t| !t.done && self.writable(t.list)) else {
            return false;
        };
        let column = self.list(task.list).and_then(|list| {
            list.columns.iter().position(|column| {
                let name = column.name.to_lowercase().replace(['_', '-'], " ");
                names.contains(&name.trim())
            })
        });
        match (column, self.task_mut(id)) {
            (Some(column), Some(task)) => {
                task.column = column;
                true
            }
            _ => false,
        }
    }

    pub fn task_writable(&self, id: u32) -> bool {
        self.task(id).is_some_and(|t| self.writable(t.list))
    }

    /// This person's own space: where a new list goes.
    pub fn own_space(&self) -> Option<String> {
        // A hub's own space before this computer's.
        self.lists
            .iter()
            .filter(|l| l.kind == Kind::Personal && self.role(&l.space) == "owner")
            .min_by_key(|l| l.space == LOCAL_SPACE)
            .map(|l| l.space.clone())
            .or_else(|| {
                self.spaces
                    .iter()
                    .find(|s| s.role == "owner")
                    .map(|s| s.id.clone())
            })
    }

    /// Where a new task goes when no list is open: the first of My lists this person may write to.
    pub fn first_list(&self) -> Option<u32> {
        self.lists
            .iter()
            .filter(|l| self.writable(l.id))
            .min_by_key(|l| (l.space == LOCAL_SPACE, l.kind == Kind::Board))
            .map(|l| l.id)
    }

    pub fn space_name(&self, space: &str) -> String {
        self.spaces
            .iter()
            .find(|s| s.id == space)
            .map(|s| s.name.clone())
            .unwrap_or_default()
    }

    /// The shared spaces (not this person's own): the pinned ones first, then in the person's order, then in the hub's.
    pub fn shared_spaces(&self) -> Vec<&Space> {
        let own = self.own_space();
        let mut spaces: Vec<&Space> = self
            .spaces
            .iter()
            // This computer is shared with nobody: its lists are among the person's own.
            .filter(|s| Some(&s.id) != own.as_ref() && s.id != LOCAL_SPACE)
            .collect();
        if let Some(menu) = &self.menu {
            let place = |ids: &[String], id: &str| {
                ids.iter().position(|one| one == id).unwrap_or(usize::MAX)
            };
            spaces.sort_by_key(|s| {
                let pinned = place(&menu.pinned_spaces, &s.id);
                (pinned, place(&menu.spaces, &s.id))
            });
        }
        spaces
    }

    pub fn space_pinned(&self, id: &str) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|menu| menu.pinned_spaces.iter().any(|one| one == id))
    }

    /// The lists pinned at the top that the person still has.
    pub fn pinned_lists(&self) -> Vec<&List> {
        let ids = self.menu.iter().flat_map(|menu| &menu.pinned_lists);
        ids.filter_map(|id| self.lists.iter().find(|l| l.hub == *id))
            .filter(|l| !self.list_hidden(l))
            .collect()
    }

    /// `ids` put in order among those in sight, with the hidden ones of `all` kept after them: once brought back they
    /// are still pinned.
    fn with_hidden(&self, mut ids: Vec<String>, all: &[String]) -> Vec<String> {
        let hidden = |id: &String| {
            self.space_hidden(id)
                || self
                    .lists
                    .iter()
                    .any(|l| l.hub == *id && self.list_hidden(l))
        };
        let more = all.iter().filter(|id| !ids.contains(id) && hidden(id));
        let more: Vec<String> = more.cloned().collect();
        ids.extend(more);
        ids
    }

    // What the person hides from themselves (visibility.rs)

    /// Whether the person hid it from their menu, itself or with its whole space.
    pub fn list_hidden(&self, list: &List) -> bool {
        self.seen
            .as_ref()
            .is_some_and(|seen| seen.hidden(&list.hub, &list.space))
    }

    /// Hidden whole. A board someone is a guest of has no space of its own: it goes with its list.
    pub fn space_hidden(&self, id: &str) -> bool {
        let Some(seen) = &self.seen else {
            return false;
        };
        let mut boards = self.lists.iter().filter(|l| l.space == id).peekable();
        seen.space_hidden(id)
            || (id.starts_with("board:")
                && boards.peek().is_some()
                && boards.all(|l| self.list_hidden(l)))
    }

    /// Whether All tasks has the tasks of the list.
    pub fn in_all(&self, list: u32) -> bool {
        self.seen.as_ref().is_none_or(|seen| {
            self.list(list)
                .is_none_or(|l| seen.in_all(&l.hub, &l.space))
        })
    }

    /// Whether the space's own switch has it in All tasks.
    pub fn space_in_all(&self, id: &str) -> bool {
        self.seen
            .as_ref()
            .is_none_or(|seen| seen.choice(visibility::Kind::Space, id).in_all)
    }

    /// Whether the list's own switch has it there, whatever its space's says.
    pub fn list_in_all(&self, list: &List) -> bool {
        self.seen
            .as_ref()
            .is_none_or(|seen| seen.choice(visibility::Kind::List, &list.hub).in_all)
    }

    /// Whether the person may hide or leave out the list: one the hub knows, with a hub that keeps it.
    pub fn may_turn(&self, list: &List) -> bool {
        self.seen.is_some() && list.space != LOCAL_SPACE && !list.hub.is_empty()
    }

    /// What is hidden, to be brought back. A list of a hidden space comes back with it.
    pub fn hidden_ones(&self) -> (Vec<&Space>, Vec<&List>) {
        let Some(seen) = &self.seen else {
            return Default::default();
        };
        (
            self.spaces
                .iter()
                .filter(|s| seen.space_hidden(&s.id))
                .collect(),
            self.lists
                .iter()
                .filter(|l| !seen.space_hidden(&l.space) && self.list_hidden(l))
                .collect(),
        )
    }

    /// A switch turned: here at once, and to the hub with the next changes.
    pub fn turn_seen(&mut self, kind: visibility::Kind, id: &str, switch: Switch, on: bool) {
        let turn = Turn {
            kind,
            id: id.to_owned(),
            switch,
            on,
        };
        if let Some(seen) = &mut self.seen {
            seen.take(&turn);
            self.seen_turns.retain(|one| !one.same_switch(&turn));
            self.seen_turns.push(turn);
        }
    }

    /// The switches the hub has not said it has: a newer turn of one stands for the older.
    fn seen_untold(&self) -> Vec<Turn> {
        let newer = |turn: &Turn| self.seen_turns.iter().any(|one| one.same_switch(turn));
        let mut turns: Vec<Turn> = self
            .sent_seen
            .values()
            .filter(|turn| !newer(turn))
            .cloned()
            .collect();
        turns.sort_by(|a, b| a.id.cmp(&b.id));
        turns.extend(self.seen_turns.iter().cloned());
        turns
    }

    #[cfg(test)]
    pub fn seen_told(&self) -> bool {
        self.seen_untold().is_empty()
    }

    /// A choice changed, on this or another of their devices. What was turned here since stays.
    pub fn seen_changed(&mut self, message: &Value) {
        let turns = self.seen_untold();
        if let Some(seen) = &mut self.seen {
            seen.heard(message);
            turns.iter().for_each(|turn| seen.take(turn));
        }
    }

    /// The spaces `id` moves among: the pinned ones, or the others.
    pub fn space_group(&self, id: &str) -> Vec<String> {
        let pinned = self.space_pinned(id);
        self.shared_spaces()
            .iter()
            .filter(|s| s.id != LOCAL_SPACE && self.space_pinned(&s.id) == pinned)
            .filter(|s| !self.space_hidden(&s.id))
            .map(|s| s.id.clone())
            .collect()
    }

    /// Something of the person's own menu given anew: here at once, and to the hub with the next changes.
    pub fn change_menu(&mut self, part: Part) {
        let Some(menu) = &mut self.menu else {
            return;
        };
        menu.take(part.clone());
        self.menu_changes.retain(|one| !one.same_part(&part));
        self.menu_changes.push(part);
    }

    pub fn pin_space(&mut self, id: &str) {
        if let Some(menu) = &self.menu {
            self.change_menu(Part::PinnedSpaces(turned(&menu.pinned_spaces, id)));
        }
    }

    pub fn pin_list(&mut self, id: u32) {
        let hub = self.list(id).map(|l| l.hub.clone());
        if let (Some(menu), Some(hub)) = (&self.menu, hub.filter(|hub| !hub.is_empty())) {
            self.change_menu(Part::PinnedLists(turned(&menu.pinned_lists, &hub)));
        }
    }

    /// A shared space dragged to `to` among the others. Among the pinned ones it is pinned, among the others not
    /// any more; between the two it stays what it was.
    pub fn place_space(&mut self, id: &str, to: usize) {
        let ids: Vec<String> = self.shared_spaces().iter().map(|s| s.id.clone()).collect();
        let was = self.space_pinned(id);
        let (mut top, mut rest): (Vec<String>, Vec<String>) = ids
            .into_iter()
            .filter(|one| one != id)
            .partition(|one| self.space_pinned(one));
        if to < top.len() || (to == top.len() && was) {
            top.insert(to.min(top.len()), id.to_owned());
        } else {
            let at = (to - top.len()).min(rest.len());
            rest.insert(at, id.to_owned());
            self.change_menu(Part::Spaces(rest));
            if !was {
                return;
            }
        }
        self.change_menu(Part::PinnedSpaces(top));
    }

    /// A pinned list dragged to `to` among the other pinned ones.
    pub fn place_pinned_list(&mut self, id: u32, to: usize) {
        let Some(hub) = self.list(id).map(|l| l.hub.clone()) else {
            return;
        };
        let mut ids: Vec<String> = self.pinned_lists().iter().map(|l| l.hub.clone()).collect();
        ids.retain(|one| *one != hub);
        ids.insert(to.min(ids.len()), hub);
        let all = self.menu.as_ref().map(|menu| menu.pinned_lists.clone());
        let ids = self.with_hidden(ids, &all.unwrap_or_default());
        self.change_menu(Part::PinnedLists(ids));
    }

    pub fn move_space(&mut self, id: &str, up: bool) {
        let all: Vec<String> = self
            .shared_spaces()
            .iter()
            .filter(|s| self.space_pinned(&s.id) == self.space_pinned(id))
            .map(|s| s.id.clone())
            .collect();
        let ids = crate::own_menu::moved(&self.space_group(id), id, up);
        let ids = self.with_hidden(ids, &all);
        self.change_menu(if self.space_pinned(id) {
            Part::PinnedSpaces(ids)
        } else {
            Part::Spaces(ids)
        });
    }

    pub fn move_pinned_list(&mut self, id: u32, up: bool) {
        let ids: Vec<String> = self.pinned_lists().iter().map(|l| l.hub.clone()).collect();
        if let Some(hub) = self.list(id).map(|l| l.hub.clone()) {
            let all = self.menu.as_ref().map(|menu| menu.pinned_lists.clone());
            let ids = crate::own_menu::moved(&ids, &hub, up);
            let ids = self.with_hidden(ids, &all.unwrap_or_default());
            self.change_menu(Part::PinnedLists(ids));
        }
    }

    /// The person's own menu changed on another of their devices. What was changed here and not told yet stays.
    pub fn menu_changed(&mut self, value: &Value) {
        if self.menu.is_some() {
            let mut menu = OwnMenu::of(value);
            for part in &self.menu_changes {
                menu.take(part.clone());
            }
            self.menu = Some(menu);
        }
    }

    /// The lists whose name, or whose space's, has every word of `query`.
    pub fn search_lists(&self, query: &str) -> Vec<&List> {
        let own = self.own_space();
        self.lists
            .iter()
            .filter(|l| {
                let space = if Some(&l.space) == own.as_ref() || l.space == LOCAL_SPACE {
                    String::new()
                } else {
                    self.space_name(&l.space)
                };
                crate::own_menu::named(query, &[&l.name, &space])
            })
            .collect()
    }

    pub fn person_name(&self, person: &str) -> String {
        if person == self.me.0 {
            return self.me.1.clone();
        }
        self.members
            .iter()
            .find(|m| m.person == person)
            .map(|m| m.name.clone())
            .unwrap_or_default()
    }

    /// Who a task in `list` can be given to: the people of its space who may change it.
    pub fn assignable(&self, list: u32) -> Vec<&Member> {
        let Some(space) = self.list(list).map(|l| l.space.clone()) else {
            return Vec::new();
        };
        self.members
            .iter()
            .filter(|m| m.space == space && WRITERS.contains(&m.role.as_str()))
            .collect()
    }

    /// The people of a list's space.
    pub fn people_of(&self, list: u32) -> Vec<&Member> {
        let Some(item) = self.list(list) else {
            return Vec::new();
        };
        let space = &item.space;
        let scope = format!("board:{}", item.hub);
        self.members
            .iter()
            .filter(|m| &m.space == space || m.space == scope)
            .collect()
    }

    pub fn task_by_hub(&self, hub: &str) -> Option<u32> {
        self.tasks.iter().find(|t| t.hub == hub).map(|t| t.id)
    }

    pub fn list_by_hub(&self, hub: &str) -> Option<u32> {
        self.lists.iter().find(|l| l.hub == hub).map(|l| l.id)
    }

    fn fresh(&mut self) -> u32 {
        let id = self.next;
        self.next += 1;
        id
    }

    // What the hub says

    /// All of it, as one connects: the person, their spaces and people, lists and tasks.
    pub fn hub_welcome(&mut self, message: &Value, clock: &Clock) {
        self.turn_day(clock.today);
        self.drafts_for(text(&message["me"], "person_id"));
        // What the hub may not have goes back over what it says, below.
        let unsent = self
            .unsent(clock)
            .filter(|unsent| unsent.person == text(&message["me"], "person_id"))
            .unwrap_or_default();
        self.kept = None;
        // One whose delete can still be undone is known by what was sent of it.
        self.sent_tasks.retain(|id, _| self.held.contains(id));
        self.sent_lists.clear();
        self.sent_deletes.clear();
        self.list_deletes = unsent
            .deleted_lists
            .iter()
            .map(|list| ListDelete {
                hub: list.id.clone(),
                updated_ms: list.at_ms.unwrap_or_default(),
                request: None,
            })
            .collect();
        self.online = true;
        self.comments_read.clear();
        self.team = TeamCapabilities::of(message);
        self.last_team = self.team;
        self.files.welcome(message);
        self.routine.welcome(message);
        self.views_out.clear();
        self.sent_views.clear();
        self.hear_views(message);
        self.email_invites = self.team.is_some_and(|team| team.team && team.invite_email);
        if self.me.0 != text(&message["me"], "person_id") {
            self.layouts.retain(|id, _| {
                self.lists
                    .iter()
                    .any(|l| l.id == *id && l.space == LOCAL_SPACE)
            });
            self.pending_layouts.clear();
            self.menu_changes.clear();
            self.sent_layouts.clear();
            self.sent_menus.clear();
        }
        self.menu = self
            .team
            .is_some_and(|team| team.navigation)
            .then(|| OwnMenu::of(&message["navigation"]));
        if let Some(menu) = &mut self.menu {
            for part in &self.menu_changes {
                menu.take(part.clone());
            }
        }
        // An older hub keeps none of it: what was turned for it is let go.
        self.sent_seen.clear();
        self.seen = self
            .team
            .is_some_and(|team| team.visibility)
            .then(|| Visibility::of(&message["visibility"]));
        self.seen_turns = match &mut self.seen {
            Some(seen) => {
                unsent.seen.iter().for_each(|turn| seen.take(turn));
                unsent.seen.clone()
            }
            None => Vec::new(),
        };
        self.me = (
            text(&message["me"], "person_id"),
            text(&message["me"], "name"),
        );
        self.sent_order.clear();
        self.sorts.clear();
        for (view, sort) in message["order"]["sorts"].as_object().into_iter().flatten() {
            self.sorted(view.clone(), Sort::of(sort));
        }
        self.day_ranks = message["order"]["day_ranks"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(id, rank)| Some((id.clone(), rank.as_str()?.to_owned())))
            .collect();
        self.spaces = message["spaces"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| Space {
                id: text(s, "id"),
                name: text(s, "name"),
                role: text(s, "role"),
                ai: AiAccess::of(s),
            })
            .collect();
        if self.lists.iter().any(|l| l.space == LOCAL_SPACE) {
            self.spaces.push(local_space());
        }
        self.members.clear();
        for member in message["members"].as_array().into_iter().flatten() {
            self.hub_member(member);
        }
        let lists: Vec<&Value> = message["lists"].as_array().into_iter().flatten().collect();
        let keep: HashSet<String> = lists.iter().map(|l| text(l, "id")).collect();
        let writers: HashSet<_> = self
            .spaces
            .iter()
            .filter(|s| WRITERS.contains(&s.role.as_str()))
            .map(|s| s.id.as_str())
            .collect();
        let made: HashSet<String> = unsent
            .lists
            .iter()
            .filter(|list| list.new)
            .map(|list| text(&list.list, "id"))
            .collect();
        self.lists.retain(|l| {
            if l.hub.is_empty() || made.contains(&l.hub) {
                l.space == LOCAL_SPACE || writers.contains(l.space.as_str())
            } else {
                keep.contains(&l.hub)
            }
        });
        self.told_lists
            .retain(|_, list| keep.contains(&text(list, "id")));
        let deletable: HashSet<_> = lists
            .iter()
            .filter(|l| writers.contains(text(l, "space_id").as_str()))
            .map(|l| text(l, "id"))
            .collect();
        self.list_deletes.retain(|d| deletable.contains(&d.hub));
        for list in &lists {
            self.hub_list(list);
        }
        for list in &unsent.lists {
            let id = text(&list.list, "id");
            let said = lists.iter().find(|l| text(l, "id") == id).copied();
            self.keep_list(list, said);
        }
        let known: HashSet<_> = self.lists.iter().map(|l| l.id).collect();
        self.layouts.retain(|id, _| known.contains(id));
        self.pending_layouts.retain(|id, _| known.contains(id));
        if let Some(layouts) = message["layouts"].as_object() {
            for (hub, value) in layouts {
                self.layout_changed(hub, value);
            }
        }
        let writable: HashSet<_> = self
            .lists
            .iter()
            .filter(|l| self.writable(l.id))
            .map(|l| l.id)
            .collect();
        let tasks: Vec<&Value> = message["tasks"].as_array().into_iter().flatten().collect();
        let keep: HashSet<String> = tasks.iter().map(|t| text(t, "id")).collect();
        let made: HashSet<String> = unsent
            .tasks
            .iter()
            .filter(|task| task.new)
            .map(|task| text(&task.task, "id"))
            .collect();
        self.tasks.retain(|t| {
            if t.hub.is_empty() || made.contains(&t.hub) {
                writable.contains(&t.list)
            } else {
                keep.contains(&t.hub) && known.contains(&t.list)
            }
        });
        // An absent server id is not a local deletion. Never replay it after losing access.
        let editable: HashSet<_> = tasks
            .iter()
            .filter(|t| deletable.contains(&text(t, "list_id")))
            .map(|t| text(t, "id"))
            .collect();
        // A task held for Undo can be local-only and have no wire record at all.
        self.told_tasks
            .retain(|id, told| self.held.contains(id) && editable.contains(&text(told, "id")));
        for task in &tasks {
            self.hub_task(task, clock);
        }
        // Changes made here and not taken yet, over it: they are told with the next `changes`.
        let said = |id: &str| tasks.iter().find(|t| text(t, "id") == id).copied();
        for task in &unsent.tasks {
            self.keep_task(task, said(&text(&task.task, "id")), clock);
        }
        for gone in &unsent.deleted {
            let newer = said(&gone.id)
                .and_then(|task| task["updated_ms"].as_i64())
                .zip(gone.at_ms)
                .is_some_and(|(said, sent)| said > sent);
            // Someone changed it after the delete was sent: it stays. Else what the hub was told of it stands, so
            // `changes` finds it gone here.
            if !newer
                && let Some(id) = self.task_by_hub(&gone.id)
                && self.task_writable(id)
            {
                self.tasks.retain(|t| t.id != id);
            }
        }
        // The hub keeps a comment once however often it is told, and answers only to a newer one.
        let now = message["server_ms"].as_i64().unwrap_or_default();
        self.wanted = (unsent.marks.into_iter())
            .map(|(task, change)| {
                let wanted = Wanted {
                    change,
                    ..Wanted::default()
                };
                (task, wanted)
            })
            .collect();
        self.sent_comments = unsent.comments;
        self.sent_comments.retain(|comment| {
            let hub = text(comment, "task_id");
            self.tasks
                .iter()
                .any(|t| t.hub == hub && writable.contains(&t.list))
        });
        for comment in &mut self.sent_comments {
            let last = comment["updated_ms"].as_i64().unwrap_or_default();
            comment["updated_ms"] = json!(now.max(last + 1));
            self.outbox
                .push(json!({"t": "comment", "op": "put", "comment": comment}));
        }
        self.prune_workspace_state();
        self.meet_drafts();
        let mut uploads = std::mem::take(&mut self.uploads);
        uploads.resume(|task| self.files_on(task));
        self.uploads = uploads;
        self.send_files();
    }

    /// What was typed and not added, and the files still to go, for the app's next run.
    pub fn drafts(&self) -> Drafts {
        let mut words = self.kept_words.clone();
        let comments = self.comment_drafts.iter().map(|(task, text)| {
            let place = Place {
                what: COMMENT_PLACE.into(),
                list: None,
                task: Some(*task),
            };
            (place, text)
        });
        let typed = self
            .quick_drafts
            .iter()
            .map(|(at, text)| (at.clone(), text));
        for (place, text) in typed.chain(comments) {
            let list = place.list.and_then(|id| self.list(id));
            let task = place.task.and_then(|id| self.task(id));
            // Gone since, or this computer's own task, which has no name of its own to find it by.
            if (place.list.is_some() && list.is_none())
                || (place.task.is_some() && task.is_none_or(|task| task.hub.is_empty()))
            {
                continue;
            }
            let own = match (list, task) {
                (Some(list), _) => list.space == LOCAL_SPACE,
                (None, Some(_)) => false,
                (None, None) => self.drafts_of.is_empty(),
            };
            words.push(Words {
                what: place.what,
                list: list.map_or_else(String::new, |list| {
                    if own { &list.name } else { &list.hub }.clone()
                }),
                task: task.map_or_else(String::new, |task| task.hub.clone()),
                own,
                text: text.clone(),
            });
        }
        words.sort_by(|a, b| (&a.what, &a.list, &a.task).cmp(&(&b.what, &b.list, &b.task)));
        let mut files = self.uploads.kept();
        // Of a task that is no more.
        files.retain(|file| !self.online || self.task_by_hub(&file.task).is_some());
        Drafts {
            person: self.drafts_of.clone(),
            words,
            files,
        }
    }

    /// What the last run kept.
    pub fn take_drafts(&mut self, drafts: Drafts) {
        self.drafts_of = drafts.person;
        self.kept_words = drafts.words;
        self.uploads.restore(drafts.files);
        self.meet_drafts();
    }

    /// Drafts put back in their fields once those are here. What is typed there now stays.
    fn meet_drafts(&mut self) {
        for words in std::mem::take(&mut self.kept_words) {
            let list = match words.own {
                true => self
                    .lists
                    .iter()
                    .find(|list| list.space == LOCAL_SPACE && list.name == words.list)
                    .map(|list| list.id),
                false => self.list_by_hub(&words.list),
            };
            let task = self.task_by_hub(&words.task);
            if (!words.list.is_empty() && list.is_none())
                || (!words.task.is_empty() && task.is_none())
            {
                // Its list or task is gone from the hub, or the hub is not here yet.
                if !self.online {
                    self.kept_words.push(words);
                }
                continue;
            }
            match task.filter(|_| words.what == COMMENT_PLACE) {
                Some(task) => {
                    self.comment_drafts.entry(task).or_insert(words.text);
                }
                None => {
                    let place = Place {
                        what: words.what,
                        list: list.filter(|_| !words.list.is_empty()),
                        task: task.filter(|_| !words.task.is_empty()),
                    };
                    self.quick_drafts.entry(place).or_insert(words.text);
                }
            }
        }
    }

    /// Another person's hub: what was typed for the last one is not theirs to see or send.
    fn drafts_for(&mut self, person: String) {
        if !self.drafts_of.is_empty() && self.drafts_of != person {
            self.kept_words.retain(|words| words.own);
            let own: HashSet<_> = self
                .lists
                .iter()
                .filter(|list| list.space == LOCAL_SPACE)
                .map(|list| list.id)
                .collect();
            self.quick_drafts
                .retain(|place, _| place.list.is_some_and(|list| own.contains(&list)));
            self.comment_drafts.clear();
            self.uploads.clear();
        }
        self.drafts_of = person;
    }

    /// A list changed here put back over what the hub said of it (`said`; none if it isn't there).
    fn keep_list(&mut self, kept: &UnsentList, said: Option<&Value>) {
        let hub = text(&kept.list, "id");
        let space = text(&kept.list, "space_id");
        let Some(said) = said else {
            // Made here: here again, and told. One the hub had is deleted there.
            if kept.new && WRITERS.contains(&self.role(&space)) && self.list_by_hub(&hub).is_none()
            {
                self.hub_list(&kept.list);
                if let Some(id) = self.list_by_hub(&hub) {
                    self.told_lists.remove(&id);
                }
            }
            return;
        };
        if taken(said, kept.sent_ms) {
            return;
        }
        let Some(id) = self.list_by_hub(&hub).filter(|id| self.writable(*id)) else {
            return;
        };
        if (kept.name || kept.new)
            && let Some(list) = self.lists.iter_mut().find(|l| l.id == id)
        {
            list.name = text(&kept.list, "name");
        }
        if (kept.columns || kept.new)
            && self.board_columns()
            && let Some(columns) = columns_of(&kept.list)
        {
            self.set_columns(id, columns);
        }
    }

    /// The hub says (`said`, kept already) a task newer than the change sent of it (`sent`, made over `base`). If that
    /// is not in there, someone else's came first and the hub passed it over: it goes over theirs, to be told again.
    fn put_over(&mut self, id: u32, sent: Value, base: Value, said: &Value, clock: &Clock) {
        let Some(theirs) = self.told_tasks.get(&id) else {
            return;
        };
        if (changed_keys(&sent, &base, None).iter()).any(|key| theirs.get(key) == base.get(key)) {
            let kept = UnsentTask {
                task: sent,
                base: Some(base),
                new: false,
                sent_ms: None,
            };
            self.keep_task(&kept, Some(said), clock);
        } else {
            self.passed_over.remove(&id);
        }
    }

    /// A task changed here put back over what the hub said of it (`said`; none if it isn't there).
    fn keep_task(&mut self, kept: &UnsentTask, said: Option<&Value>, clock: &Clock) {
        let hub = text(&kept.task, "id");
        let mut task = kept.task.clone();
        // Only what was changed here: the rest is as the hub says now (someone else may have changed it).
        if let (Some(base), Some(said)) = (&kept.base, said) {
            task = said.clone();
            for key in changed_keys(&kept.task, base, None) {
                task[key] = kept.task[key].clone();
            }
            // A column of the board it was on, not of the one someone moved it to.
            if task["list_id"] != kept.task["list_id"]
                && let Some(column) = said.get("column_id")
            {
                task["column_id"] = column.clone();
            }
        }
        // One the hub had and has no more is deleted there; one it took is as it says.
        let lost = |there| Unkept::of(&kept.task, kept.base.as_ref(), there);
        let Some(said) = said.map(Some).or_else(|| kept.new.then_some(None)) else {
            self.unkept.extend(lost(false));
            return;
        };
        if said.is_some_and(|said| taken(said, kept.sent_ms)) {
            return;
        }
        // Changed there too meanwhile: of a note both stay, and another title is told of.
        let mut met = Vec::new();
        if let (Some(base), Some(said)) = (&kept.base, said) {
            let both = |key: &str| {
                let [was, mine, theirs] = [base, &kept.task, said].map(|task| text(task, key));
                (mine != was && theirs != was && mine != theirs).then_some([was, mine, theirs])
            };
            if let Some([was, mine, theirs]) = both("note") {
                let (words, doubled) = crate::note_edit::meet(&was, &mine, &theirs);
                task["note"] = json!(words);
                if doubled {
                    met.push(None);
                }
            }
            for key in ["tags", "assignee_ids", "subtasks"] {
                if task.get(key).is_some() {
                    task[key] = met_rows(&base[key], &kept.task[key], &said[key]);
                }
            }
            if let Some([_, _, theirs]) = both("title") {
                met.push(Some(theirs));
            }
        }
        if self
            .list_by_hub(&text(&task, "list_id"))
            .is_none_or(|list| !self.writable(list))
        {
            self.unkept.extend(lost(said.is_some()));
            return;
        }
        let before = self.task_by_hub(&hub);
        if before.is_some_and(|id| said.is_some() && !self.task_writable(id)) {
            self.unkept.extend(lost(true));
            return;
        }
        let told = before.and_then(|id| self.told_tasks.get(&id).cloned());
        let implicit = before.is_some_and(|id| self.implicit_column.contains(&id));
        let files = before
            .and_then(|id| self.task(id))
            .map(|task| task.attachments.clone())
            .unwrap_or_default();
        self.hub_task(&task, clock);
        let Some(id) = self.task_by_hub(&hub) else {
            return;
        };
        if let Some(task) = self.task_mut(id) {
            task.attachments = files;
        }
        self.met.extend(met.into_iter().map(|what| (id, what)));
        match told {
            Some(told) => self.told_tasks.insert(id, told),
            None => self.told_tasks.remove(&id),
        };
        if implicit {
            self.implicit_column.insert(id);
        } else {
            self.implicit_column.remove(&id);
        }
    }

    /// What the app kept from its last run, to be put in once the hub's lists are here.
    pub fn keep_unsent(&mut self, kept: Option<Unsent>) {
        self.kept = kept;
    }

    /// Everything changed here in the hub's lists that the hub hasn't said it has; none if it has it all.
    pub fn unsent(&self, clock: &Clock) -> Option<Unsent> {
        if self.kept.is_some() {
            return self.kept.clone();
        }
        let columns = self.last_team.is_some_and(|team| team.board_columns);
        let private = self.last_team.is_some_and(|team| team.personal_plan);
        let mut unsent = Unsent {
            person: self.me.0.clone(),
            comments: self.sent_comments.clone(),
            marks: (self.wanted.iter())
                .map(|(task, wanted)| (task.clone(), wanted.change.clone()))
                .collect(),
            ..Unsent::default()
        };
        for list in self
            .lists
            .iter()
            .filter(|l| l.space != LOCAL_SPACE && !l.hub.is_empty() && self.writable(l.id))
        {
            let wire = list_wire(list, columns);
            let told = self.told_lists.get(&list.id);
            let sent = self.sent_lists.get(&list.id);
            let changed = |key: &str| {
                told.is_some_and(|told| told.get(key).is_some_and(|told| *told != wire[key]))
                    || sent.is_some_and(|sent| sent.wire[key] != wire[key])
            };
            let (new, name, columns) = (told.is_none(), changed("name"), changed("columns"));
            if new || name || columns {
                unsent.lists.push(UnsentList {
                    sent_ms: sent.filter(|sent| sent.wire == wire).map(|sent| sent.at),
                    list: wire,
                    new,
                    name,
                    columns,
                });
            }
        }
        for task in self.tasks.iter().filter(|t| !t.hub.is_empty()) {
            let Some(list) = self
                .list(task.list)
                .filter(|l| l.space != LOCAL_SPACE && self.writable(l.id))
            else {
                continue;
            };
            let mut now = task.clone();
            // My day is written on the task as it is told (`changes`): a choice made since is only in `my_day`.
            if !(private && list.kind == Kind::Board) && self.today.is_some() {
                if now.my_day {
                    now.plan_day = self.today;
                } else if now.plan_day == self.today {
                    now.plan_day = None;
                }
            }
            let mut wire = task_wire(&now, &list.hub, self.column_of(task, columns), clock);
            let sent = self.sent_tasks.get(&task.id);
            let told = self.told_tasks.get(&task.id);
            if told == Some(&wire) && sent.is_none() {
                continue;
            }
            let sent_ms = sent.filter(|sent| sent.wire == wire).map(|sent| sent.at);
            // What was sent and then put back as the hub had it is a change too: the hub may have what was sent.
            let base = told.cloned().map(|mut base| {
                for key in sent.map_or(Vec::new(), |sent| changed_keys(&wire, &sent.wire, None)) {
                    if base.get(key) == wire.get(key) {
                        base[key] = sent.map_or(Value::Null, |sent| sent.wire[key].clone());
                    }
                }
                base
            });
            let new = base.is_none();
            wire["done_at_ms"] = json!(task.done_at_ms);
            unsent.tasks.push(UnsentTask {
                task: wire,
                base,
                new,
                sent_ms,
            });
        }
        let mut gone: Vec<Deleted> = self
            .gone_tasks()
            .into_iter()
            .filter_map(|id| {
                Some(Deleted {
                    id: self.hub_id(id)?,
                    at_ms: None,
                })
            })
            .chain(self.sent_deletes.iter().map(|(id, at)| Deleted {
                id: id.clone(),
                at_ms: Some(*at),
            }))
            .collect();
        gone.sort_by(|a, b| a.id.cmp(&b.id));
        unsent.deleted = gone;
        unsent.deleted_lists = self
            .list_deletes
            .iter()
            .map(|list| Deleted {
                id: list.hub.clone(),
                at_ms: Some(list.updated_ms),
            })
            .collect();
        unsent.seen = self.seen_untold();
        (!unsent.is_empty()).then_some(unsent)
    }

    /// Tasks the hub was told of that are deleted here, past their Undo.
    fn gone_tasks(&self) -> Vec<u32> {
        let mut gone: Vec<u32> = self
            .told_tasks
            .keys()
            .chain(self.sent_tasks.keys())
            .filter(|id| !self.held.contains(id) && self.task(**id).is_none())
            .copied()
            .collect();
        gone.sort_unstable();
        gone.dedup();
        gone
    }

    /// The hub's id of a task it was told of, also of one deleted here.
    fn hub_id(&self, id: u32) -> Option<String> {
        self.told_tasks
            .get(&id)
            .or_else(|| self.sent_tasks.get(&id).map(|sent| &sent.wire))
            .map(|wire| text(wire, "id"))
    }

    fn prune_workspace_state(&mut self) {
        let visible: HashSet<_> = self.tasks.iter().map(|t| t.id).collect();
        let remote: HashSet<_> = self.tasks.iter().map(|t| &t.hub).collect();
        self.implicit_column.retain(|id| visible.contains(id));
        self.comments.retain(|id, _| visible.contains(id));
        self.private_plans.retain(|id, _| remote.contains(id));
        self.private_plan_pending
            .retain(|_, id| remote.contains(id));
    }

    /// A list made or changed.
    pub fn hub_list(&mut self, value: &Value) {
        let hub = text(value, "id");
        if hub.is_empty() || value.get("gone").and_then(Value::as_bool) == Some(true) {
            return;
        }
        // Deleted here, the hub not yet answering: it stays gone.
        if self.list_deletes.iter().any(|d| d.hub == hub) {
            return;
        }
        // Changed here since: the hub's answer to that is still to come, and this is older.
        if let Some(id) = self.list_by_hub(&hub)
            && let Some(sent) = self.sent_lists.get(&id)
        {
            if self.writable(id) && !taken(value, Some(sent.at)) {
                return;
            }
            self.sent_lists.remove(&id);
        }
        let space = text(value, "space_id");
        let own = value["default"].as_bool() == Some(true) && self.role(&space) == "owner";
        let id = match self.list_by_hub(&hub) {
            Some(id) => id,
            None => {
                let id = self.fresh();
                let mine = own
                    || self
                        .lists
                        .iter()
                        .any(|l| l.space == space && l.kind == Kind::Personal);
                let list = List {
                    id,
                    name: String::new(),
                    icon: if mine { "isle-list" } else { "isle-people" },
                    kind: if mine { Kind::Personal } else { Kind::Board },
                    depth: 0,
                    columns: Vec::new(),
                    hub: hub.clone(),
                    space: space.clone(),
                    default: false,
                    position: None,
                };
                // In its space's place, by the hub's order.
                let at = self
                    .lists
                    .iter()
                    .rposition(|l| l.space == space)
                    .map_or(self.lists.len(), |i| i + 1);
                self.lists.insert(at, list);
                id
            }
        };
        if own {
            // Its whole space is this person's own: its lists are My lists.
            for list in self.lists.iter_mut().filter(|l| l.space == space) {
                list.kind = Kind::Personal;
                list.icon = "isle-list";
            }
        }
        if let Some(list) = self.lists.iter_mut().find(|l| l.id == id) {
            list.name = text(value, "name");
            list.space = space;
            list.default = value["default"].as_bool() == Some(true);
            list.position = value["position"].as_i64().or(list.position);
        }
        let space = text(value, "space_id");
        self.arrange_lists(&space);
        let columns = self.board_columns();
        if columns && let Some(said) = columns_of(value) {
            self.set_columns(id, said);
        }
        if let Some(list) = self.list(id) {
            let told = list_wire(list, columns);
            self.told_lists.insert(id, told);
        }
    }

    /// Whether the hub keeps boards' columns (`board_columns`): only then are they told, and tasks' columns.
    pub fn board_columns(&self) -> bool {
        self.team.is_some_and(|team| team.board_columns)
    }

    /// `list`'s columns as the hub has them now; its tasks keep their columns by id (a column gone: the first, as
    /// the hub moves them too: what it was told of them follows, so that nothing goes back to it).
    fn set_columns(&mut self, list: u32, columns: Vec<Column>) {
        let Some(l) = self.lists.iter_mut().find(|l| l.id == list) else {
            return;
        };
        let old: Vec<String> = l.columns.iter().map(|c| c.hub.clone()).collect();
        l.columns = columns;
        let new: Vec<String> = l.columns.iter().map(|c| c.hub.clone()).collect();
        for task in self.tasks.iter_mut().filter(|t| t.list == list) {
            let kept = old
                .get(task.column)
                .and_then(|hub| new.iter().position(|h| h == hub));
            task.column = kept.unwrap_or(0);
            if kept.is_none() {
                let sent = self.sent_tasks.get_mut(&task.id).map(|sent| &mut sent.wire);
                for wire in self.told_tasks.get_mut(&task.id).into_iter().chain(sent) {
                    if wire.get("column_id").is_some() {
                        wire["column_id"] = new.first().map_or(Value::Null, |c| json!(c));
                    }
                }
            }
        }
    }

    /// A task's `column_id` for the hub: its column's id (null on a board without columns); none unless the hub
    /// keeps columns.
    fn column_wire(&self, task: &Task) -> Option<Value> {
        self.column_of(task, self.board_columns())
    }

    fn column_of(&self, task: &Task, columns: bool) -> Option<Value> {
        if !columns {
            return None;
        }
        Some(
            self.list(task.list)
                .and_then(|l| l.columns.get(task.column).or(l.columns.first()))
                .map_or(Value::Null, |c| json!(c.hub)),
        )
    }

    /// The task had changed there when this change of it came: the two are joined, and told with the next `changes`.
    pub fn hub_stale(&mut self, value: &Value, clock: &Clock) {
        let id = self.task_by_hub(&text(value, "id"));
        let sent = id.and_then(|id| Some((id, self.sent_tasks.remove(&id)?)));
        let base = id.and_then(|id| self.told_tasks.get(&id).cloned());
        self.hub_task(value, clock);
        if let Some((id, sent)) = sent {
            self.passed_over.remove(&id);
            let kept = UnsentTask {
                task: sent.wire,
                new: base.is_none(),
                base,
                sent_ms: None,
            };
            self.keep_task(&kept, Some(value), clock);
        }
    }

    /// The hub did not take a change of this task, and says how it is.
    pub fn hub_refused(&mut self, value: &Value, clock: &Clock) {
        if let Some(id) = self.task_by_hub(&text(value, "id"))
            && let Some(sent) = self.sent_tasks.remove(&id)
        {
            let base = self.told_tasks.get(&id);
            self.unkept.extend(Unkept::of(&sent.wire, base, true));
            self.passed_over.remove(&id);
        }
        self.hub_task(value, clock);
    }

    /// A task made or changed.
    pub fn hub_task(&mut self, value: &Value, clock: &Clock) {
        self.turn_day(clock.today);
        let hub = text(value, "id");
        // Deleted here, its delete held for Undo: it stays gone (the delete is told when the time is up).
        if let Some(id) = self
            .held
            .iter()
            .copied()
            .find(|id| self.hub_id(*id).as_ref() == Some(&hub))
        {
            if let Some(sent) = self
                .sent_tasks
                .get(&id)
                .filter(|sent| taken(value, Some(sent.at)))
            {
                self.told_tasks.insert(id, sent.wire.clone());
                self.sent_tasks.remove(&id);
            }
            return;
        }
        // Deleted here and told: only a change made after that brings it back.
        if let Some(at) = self.sent_deletes.get(&hub) {
            if value["updated_ms"].as_i64().is_some_and(|said| said <= *at) {
                return;
            }
            self.sent_deletes.remove(&hub);
        }
        // Changed here since: the hub's answer to that is still to come, and this is older.
        if let Some(id) = self.task_by_hub(&hub)
            && let Some(sent) = self.sent_tasks.get(&id)
        {
            if self.task_writable(id) && !taken(value, Some(sent.at)) {
                return;
            }
            let sent = self.sent_tasks.remove(&id);
            // Of two at the very same moment too the hub keeps the first: `put_over` sees whose it is.
            let newer = |sent: &Sent| value["updated_ms"].as_i64().is_some_and(|at| at >= sent.at);
            if let Some(sent) = sent.filter(newer)
                && let Some(base) = self.told_tasks.get(&id).cloned()
                && self.passed_over.insert(id)
            {
                self.hub_task(value, clock);
                self.put_over(id, sent.wire, base, value, clock);
                return;
            }
            self.passed_over.remove(&id);
        }
        let Some(list) = self.list_by_hub(&text(value, "list_id")) else {
            // A list this person doesn't see (or not yet): not theirs to show.
            if let Some(id) = self.task_by_hub(&hub) {
                self.tasks.retain(|t| t.id != id);
                self.told_tasks.remove(&id);
            }
            return;
        };
        if hub.is_empty() {
            return;
        }
        let id = match self.task_by_hub(&hub) {
            Some(id) => id,
            None => {
                let id = self.fresh();
                self.tasks.push(Task::new(id, "", list));
                id
            }
        };
        let today = clock.today;
        let shared =
            self.private_planning() && self.list(list).is_some_and(|l| l.kind == Kind::Board);
        let private_day = self.private_plans.get(&hub).copied();
        // Its column by the hub's id: an unknown one (or none) is the first.
        let column = match value.get("column_id") {
            Some(column) if self.board_columns() => Some(
                column
                    .as_str()
                    .and_then(|c| {
                        self.list(list)
                            .and_then(|l| l.columns.iter().position(|x| x.hub == c))
                    })
                    .unwrap_or(0),
            ),
            _ => None,
        };
        let Some(task) = self.tasks.iter_mut().find(|t| t.id == id) else {
            return;
        };
        if task.list != list {
            task.column = 0;
        }
        if let Some(column) = column {
            task.column = column;
        }
        task.hub = hub;
        task.list = list;
        task.title = text(value, "title");
        task.note = text(value, "note");
        task.done = value["done"].as_bool() == Some(true);
        task.done_at_ms = value["done_at_ms"].as_i64();
        // Kept as they are by what does not say them (an older hub, a change kept from the last run).
        if let Some(rank) = value.get("rank") {
            task.rank = rank.as_str().map(str::to_owned);
        }
        if let Some(made) = value["created_ms"].as_i64() {
            task.created_ms = made;
        }
        task.due = Day::parse(&text(value, "due_date")).map(|day| Due {
            day,
            minute: minute_of(&text(value, "due_time")),
        });
        if let Some(rule) = value.get("repeat") {
            task.repeat = Rule::of(rule);
            task.repeat_told = true;
        }
        task.plan_day = Day::parse(&text(value, "plan_day"));
        task.my_day = if shared {
            private_day == Some(today)
        } else {
            task.plan_day == Some(today)
        };
        task.remind_ms = value["remind_at_ms"]
            .as_i64()
            .and_then(|ms| (clock.at_of)(ms).map(|at| (at, ms)));
        task.remind = value["remind_at_ms"]
            .as_i64()
            .and_then(|ms| (clock.at_of)(ms))
            .map(|at| Remind {
                at,
                repeat: repeat_of(&text(value, "remind_repeat")),
                before: value["remind_before"]
                    .as_u64()
                    .and_then(|minutes| u32::try_from(minutes).ok()),
            });
        if value.get("remind_before").is_some() {
            task.before_told = true;
        }
        task.pinned = value["pinned"].as_bool() == Some(true);
        task.tags = value["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let mut subtasks: Vec<(i64, Subtask)> = value["subtasks"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, s)| {
                (
                    s["position"].as_i64().unwrap_or(i as i64),
                    Subtask {
                        id: text(s, "id"),
                        title: text(s, "title"),
                        done: s["done"].as_bool() == Some(true),
                    },
                )
            })
            .collect();
        subtasks.sort_by_key(|(position, _)| *position);
        task.subtasks = subtasks.into_iter().map(|(_, s)| s).collect();
        task.assignees = value["assignee_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        task.attachments = value["attachments"]
            .as_array()
            .into_iter()
            .flatten()
            .map(Attachment::of)
            .collect();
        let Some(task) = self.task(id) else {
            return;
        };
        let told = task_wire(task, &text(value, "list_id"), self.column_wire(task), clock);
        if value["column_id"].is_null() {
            self.implicit_column.insert(id);
        } else {
            self.implicit_column.remove(&id);
        }
        self.told_tasks.insert(id, told);
        if let Some(at) = value["updated_ms"].as_i64() {
            self.told_at.insert(id, at);
        }
    }

    /// When a change of this task made now is said to be: the hub drops one older than what it has, and its clock
    /// is only guessed here, a little behind.
    fn stamp(&self, id: u32, now_ms: i64) -> i64 {
        now_ms.max(self.told_at.get(&id).map_or(0, |at| at + 1))
    }

    /// A task deleted (on any device).
    pub fn hub_task_gone(&mut self, hub: &str) {
        self.sent_deletes.remove(hub);
        if let Some(id) = self.task_by_hub(hub) {
            self.tasks.retain(|t| t.id != id);
            self.implicit_column.remove(&id);
            self.told_tasks.remove(&id);
            self.told_at.remove(&id);
            self.sent_tasks.remove(&id);
            self.comments.remove(&id);
        }
        // One deleted here too, its delete held: nothing left to tell.
        let held: Vec<u32> = self
            .held
            .iter()
            .copied()
            .filter(|id| self.hub_id(*id).is_some_and(|id| id == hub))
            .collect();
        for id in held {
            self.told_tasks.remove(&id);
            self.sent_tasks.remove(&id);
            self.comments.remove(&id);
        }
    }

    /// A list deleted (on any device): it goes, with its tasks.
    pub fn hub_list_gone(&mut self, hub: &str) {
        if hub.is_empty() {
            return;
        }
        self.list_deletes.retain(|d| d.hub != hub);
        let Some(id) = self.list_by_hub(hub) else {
            self.forget_list(0, hub);
            return;
        };
        self.lists.retain(|l| l.id != id);
        self.told_lists.remove(&id);
        self.forget_list(id, hub);
    }

    /// The hub's answer to a list delete asked here (`list_result`): none if it answers nothing asked; else
    /// whether it was done, or the hub's reason it wasn't (`forbidden`, `default_list`, `internal`). Refused, the
    /// hub sends the list and its tasks again, as they come.
    pub fn hub_list_result(&mut self, message: &Value) -> Option<Result<(), String>> {
        let request = text(message, "request_id");
        let at = self.list_deletes.iter().position(|d| match &d.request {
            Some(id) => request.is_empty() || *id == request,
            None => false,
        })?;
        self.list_deletes.remove(at);
        if message["ok"].as_bool() == Some(true) {
            Some(Ok(()))
        } else {
            let error = text(message, "error");
            Some(Err(if error.is_empty() {
                "internal".to_owned()
            } else {
                error
            }))
        }
    }

    /// This person was put in a space.
    pub fn hub_space(&mut self, value: &Value) {
        let space = Space {
            id: text(value, "id"),
            name: text(value, "name"),
            role: text(value, "role"),
            ai: AiAccess::of(value),
        };
        match self.spaces.iter_mut().find(|s| s.id == space.id) {
            Some(known) => *known = space,
            None => self.spaces.push(space),
        }
    }

    /// Someone put in a space, or given another role.
    pub fn hub_member(&mut self, value: &Value) {
        let member = Member {
            space: text(value, "space_id"),
            person: text(value, "person_id"),
            name: text(value, "name"),
            role: text(value, "role"),
        };
        if member.person == self.me.0
            && let Some(space) = self.spaces.iter_mut().find(|s| s.id == member.space)
        {
            space.role = member.role.clone();
        }
        match self
            .members
            .iter_mut()
            .find(|m| m.space == member.space && m.person == member.person)
        {
            Some(known) => *known = member,
            None => self.members.push(member),
        }
    }

    /// Someone left a space; if it is this person, the space and all in it are gone here.
    pub fn hub_member_gone(&mut self, space: &str, person: &str) {
        self.members
            .retain(|m| !(m.space == space && m.person == person));
        if person != self.me.0 {
            return;
        }
        self.spaces.retain(|s| s.id != space);
        self.members.retain(|m| m.space != space);
        let lists: Vec<_> = self
            .lists
            .iter()
            .filter(|l| l.space == space)
            .map(|l| (l.id, l.hub.clone()))
            .collect();
        self.lists.retain(|l| l.space != space);
        for (id, hub) in lists {
            self.told_lists.remove(&id);
            self.forget_list(id, &hub);
        }
        self.prune_workspace_state();
    }

    /// The agents on tasks, whole, from a welcome (an older hub says nothing of them).
    pub fn hub_holders(&mut self, welcome: &Value, now_ms: i64) {
        self.holders.clear();
        self.marks.clear();
        self.hot.clear();
        self.marks_kept = welcome["task_work"].is_array();
        self.holder_offset_ms = welcome["server_ms"].as_i64().map_or(0, |at| at - now_ms);
        for held in welcome["task_work"].as_array().into_iter().flatten() {
            self.hub_holder(held);
        }
    }

    /// An agent took a task, was given it, or (`agent` null) let it go.
    pub fn hub_holder(&mut self, value: &Value) {
        let (task, name) = (text(value, "task_id"), text(&value["agent"], "name"));
        self.holders.remove(&task);
        let priority = priority_of(&value["priority"]);
        self.mark(&task, priority, value["blocked"] == true);
        self.mark_hot(&task, value["hot"] == true);
        if !task.is_empty() && !name.is_empty() {
            let until_ms = value["until_ms"]
                .as_i64()
                .map(|at| at - self.holder_offset_ms);
            self.holders.insert(task, Holder { name, until_ms });
        }
    }

    /// How important an open task is (0: critical, to 3), and whether it is blocked.
    pub fn marks(&self, task: &Task) -> (Option<u8>, bool) {
        if task.done {
            return (None, false);
        }
        let (priority, blocked, _) = self.mark_of(&task.hub);
        (priority, blocked)
    }

    /// Whether an open task is to be done before the rest.
    pub fn is_hot(&self, task: &Task) -> bool {
        !task.done && self.mark_of(&task.hub).2
    }

    /// A hot one that is this person's to do, or nobody's.
    fn hot_for_me(&self, task: &Task) -> bool {
        self.is_hot(task) && (task.assignees.is_empty() || task.assignees.contains(&self.me.0))
    }

    /// Whether a task is hot now: only then is there a page of them.
    pub fn any_hot(&self) -> bool {
        (self.tasks.iter()).any(|t| !t.done && self.in_view(t, View::Hot, Day::from_number(0)))
    }

    /// A task's priority, whether it is blocked and whether it is hot, done or not; what was said here goes first.
    fn mark_of(&self, hub: &str) -> (Option<u8>, bool, bool) {
        let (mut priority, blocked) = self.marks.get(hub).copied().unwrap_or_default();
        let mut hot = self.hot.contains(hub);
        if let Some(wanted) = self.wanted.get(hub) {
            if let Some(value) = wanted.change.get("priority") {
                priority = priority_of(value);
            }
            if let Some(value) = wanted.change.get("hot") {
                hot = *value == true;
            }
        }
        (priority, blocked, hot)
    }

    /// Whether this person may say how important a task is: an open one, where they may change tasks.
    pub fn may_prioritize(&self, task: &Task) -> bool {
        self.marks_kept
            && !task.done
            && !task.hub.is_empty()
            && self.writable(task.list)
            && !self.local_lists().contains(&task.list)
    }

    /// Whether this person may mark it as hot, or take that off it.
    pub fn may_heat(&self, task: &Task) -> bool {
        self.last_team.is_some_and(|team| team.hot_tasks) && self.may_prioritize(task)
    }

    /// Whether its reminder may go with its due time.
    pub fn may_remind_before(&self, task: &Task) -> bool {
        self.last_team.is_some_and(|team| team.remind_before)
            && !self.local_lists().contains(&task.list)
    }

    /// Whether what is added to this list may be hot.
    pub fn may_heat_in(&self, list: u32) -> bool {
        self.marks_kept
            && self.last_team.is_some_and(|team| team.hot_tasks)
            && self.writable(list)
            && !self.local_lists().contains(&list)
    }

    /// Said here, and told to the hub with the next changes; it tells everyone.
    pub fn prioritize(&mut self, id: u32, priority: Option<u8>) {
        let Some(task) = self.task(id).filter(|t| self.may_prioritize(t)) else {
            return;
        };
        if self.marks(task).0 != priority {
            let task = task.hub.clone();
            self.want(task, "priority", json!(priority.map(|p| format!("P{p}"))));
        }
    }

    /// The same for its being hot.
    pub fn heat(&mut self, id: u32, hot: bool) {
        let Some(task) = self.task(id).filter(|t| self.may_heat(t)) else {
            return;
        };
        if self.is_hot(task) != hot {
            let task = task.hub.clone();
            self.want(task, "hot", json!(hot));
        }
    }

    /// A task made here is known by this id from now on, so that it can be marked before the hub has it.
    pub fn name_task(&mut self, id: u32, hub: String) {
        if let Some(task) = self.task_mut(id).filter(|t| t.hub.is_empty()) {
            task.hub = hub;
        }
    }

    /// Connected to a hub that keeps marks, hot ones too or not.
    #[cfg(test)]
    pub fn keeps_hot(&mut self, hot: bool) {
        self.marks_kept = true;
        self.last_team = Some(TeamCapabilities {
            hot_tasks: hot,
            remind_before: hot,
            sort_priority: hot,
            ..(self.last_team.or(self.team)).unwrap_or_default()
        });
    }

    #[cfg(test)]
    pub fn marks_wait(&self) -> bool {
        !self.wanted.is_empty()
    }

    fn want(&mut self, task: String, key: &str, value: Value) {
        let wanted = self.wanted.entry(task).or_default();
        wanted.change.insert(key.to_owned(), value);
    }

    /// What of them the hub has to hear of: of tasks it has, and one change of a task at a time.
    fn tell_marks(&mut self, now_ms: i64) {
        let here: HashSet<&String> = self.tasks.iter().map(|t| &t.hub).collect();
        self.wanted.retain(|task, _| here.contains(task));
        let told: HashSet<&String> = (self.tasks.iter())
            .filter(|t| self.told_tasks.contains_key(&t.id))
            .map(|t| &t.hub)
            .collect();
        for (task, wanted) in &mut self.wanted {
            if wanted.sent.is_none() && wanted.again <= now_ms && told.contains(task) {
                let change = Value::Object(wanted.change.clone());
                wanted.sent = Some(change.clone());
                wanted.again = 0;
                if wanted.since == 0 {
                    wanted.since = now_ms;
                }
                self.asks.push(Ask::Marks {
                    task: task.clone(),
                    change,
                });
            }
        }
    }

    /// The hub's answer to marks sent (0: it was not reached). Whether it refused them: then they are as they were.
    pub fn marks_told(&mut self, task: &str, change: &Value, status: u16, now_ms: i64) -> bool {
        let refused = (400..500).contains(&status) && !matches!(status, 401 | 408 | 429);
        let taken = (200..300).contains(&status);
        if !refused && !taken {
            // Kept, and sent again in a while, or once the hub is back.
            if let Some(wanted) = self.wanted.get_mut(task) {
                wanted.sent = None;
                wanted.again = now_ms + (MARKS_AGAIN_MS << wanted.failed.min(MARKS_AGAIN_TIMES));
                wanted.failed += 1;
            }
            return false;
        }
        if let Some(wanted) = self.wanted.get_mut(task) {
            wanted.sent = None;
            (wanted.since, wanted.failed, wanted.again) = (0, 0, 0);
            // Changed again meanwhile: that is still to go.
            wanted
                .change
                .retain(|key, value| change.get(key) != Some(&*value));
            if wanted.change.is_empty() {
                self.wanted.remove(task);
            }
        }
        if taken {
            if let Some(value) = change.get("priority") {
                self.mark_priority(task, priority_of(value));
            }
            if let Some(value) = change.get("hot") {
                self.mark_hot(task, *value == true);
            }
        }
        refused
    }

    pub fn mark_priority(&mut self, task: &str, priority: Option<u8>) {
        let blocked = self.marks.get(task).is_some_and(|mark| mark.1);
        self.mark(task, priority, blocked);
    }

    fn mark(&mut self, task: &str, priority: Option<u8>, blocked: bool) {
        if priority.is_some() || blocked {
            self.marks.insert(task.to_owned(), (priority, blocked));
        } else {
            self.marks.remove(task);
        }
    }

    pub fn mark_hot(&mut self, task: &str, hot: bool) {
        if hot {
            self.hot.insert(task.to_owned());
        } else {
            self.hot.remove(task);
        }
    }

    /// Where a task opens in a browser: only an account's hub has the app on the web.
    pub fn link_of(&self, task: &Task) -> Option<String> {
        let list = self.list(task.list)?;
        let account = self.team.as_ref().is_some_and(|team| team.account);
        (account && !task.hub.is_empty() && !list.hub.is_empty()).then(|| {
            format!(
                "https://ondaero.com/app/lists/{}?task={}",
                list.hub, task.hub
            )
        })
    }

    /// The agent on an open task.
    pub fn holder(&self, task: &Task, now_ms: i64) -> Option<&Holder> {
        if task.done {
            return None;
        }
        self.holders
            .get(&task.hub)
            .filter(|held| held.until_ms.is_none_or(|until| until > now_ms))
    }

    /// The hot tasks still to do, in the order of their page.
    pub fn hot_work(&self, today: Day) -> Vec<HotWork> {
        let open = self.tasks_in(View::Hot, today).into_iter();
        open.filter(|task| !task.done)
            .map(|task| HotWork {
                task: task.hub.clone(),
                title: task.title.clone(),
                place: self
                    .list(task.list)
                    .map_or_else(String::new, |list| list.name.clone()),
                due: task.due,
            })
            .collect()
    }

    /// The tasks agents have now: those that wait for a person first, then those worked on, then those only given.
    pub fn agents_at_work(&self, now_ms: i64) -> Vec<AgentWork> {
        let mut work: Vec<AgentWork> = self
            .tasks
            .iter()
            .filter_map(|task| {
                Some(AgentWork {
                    task: task.hub.clone(),
                    title: task.title.clone(),
                    holder: self.holder(task, now_ms)?.clone(),
                    waits: self.marks(task).1,
                })
            })
            .collect();
        work.sort_by_key(|one| (!one.waits, one.holder.until_ms.is_none()));
        work
    }

    /// When the next of them ends by itself: the hub says nothing then.
    pub fn next_release(&self, now_ms: i64) -> Option<i64> {
        self.holders
            .values()
            .filter_map(|held| held.until_ms)
            .filter(|until| *until > now_ms)
            .min()
    }

    /// A comment made or changed.
    /// The title and the local id of the task a comment that just came is to be told of: someone else's, new here, on
    /// a task of this person's or one they wrote on.
    pub fn comment_news(&self, value: &Value) -> Option<(String, u32)> {
        let task = self.task(self.task_by_hub(&text(value, "task_id"))?)?;
        let comment = comment_of(value)?;
        let me = &self.me.0;
        let here = self.comments.get(&task.id).map_or(&[][..], Vec::as_slice);
        let mine = task.assignees.contains(me) || here.iter().any(|c| c.by == *me);
        let new = comment.by != *me && here.iter().all(|c| c.id != comment.id);
        // Changed later, it is no news, whether it is known here or not.
        let first = comment.updated_ms <= comment.created_ms;
        (mine && new && first && !task.done).then(|| (task.title.clone(), task.id))
    }

    pub fn hub_comment(&mut self, value: &Value) {
        self.comment_answered(&text(value, "id"));
        let (Some(task), Some(comment)) =
            (self.task_by_hub(&text(value, "task_id")), comment_of(value))
        else {
            return;
        };
        let comments = self.comments.entry(task).or_default();
        match comments.iter_mut().find(|c| c.id == comment.id) {
            Some(known) => *known = comment,
            None => comments.push(comment),
        }
        comments.sort_by_key(|c| (c.created_ms, c.id.clone()));
    }

    /// A comment the hub has (or that is taken away): not to be sent again.
    fn comment_answered(&mut self, id: &str) {
        self.sent_comments
            .retain(|comment| text(comment, "id") != id);
    }

    pub fn hub_comment_gone(&mut self, task: &str, id: &str) {
        self.comment_answered(id);
        if let Some(task) = self.task_by_hub(task)
            && let Some(comments) = self.comments.get_mut(&task)
        {
            comments.retain(|c| c.id != id);
        }
    }

    /// Asks the hub for all of a task's comments, unless they are here; whether an answer is awaited.
    pub fn ask_comments(&mut self, id: u32) -> bool {
        if !self.online || self.comments_read.contains(&id) {
            return false;
        }
        let Some(task) = self.task(id).filter(|t| !t.hub.is_empty()) else {
            return false;
        };
        let ask = json!({"t": "comments", "task_id": task.hub});
        self.outbox.push(ask);
        true
    }

    /// The answer to `comments`: all of a task's.
    pub fn hub_comments(&mut self, task: &str, items: &Value) {
        if let Some(task) = self.task_by_hub(task) {
            let mut comments: Vec<Comment> = items
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(comment_of)
                .collect();
            for comment in &comments {
                self.comment_answered(&comment.id);
            }
            // One still on its way there stays.
            comments.extend(
                self.comments
                    .remove(&task)
                    .into_iter()
                    .flatten()
                    .filter(|c| {
                        self.sent_comments
                            .iter()
                            .any(|sent| text(sent, "id") == c.id)
                    }),
            );
            comments.sort_by_key(|c| (c.created_ms, c.id.clone()));
            self.comments.insert(task, comments);
            self.comments_read.insert(task);
        }
    }

    /// Whether the hub keeps each person's own My Day for shared lists (`personal_plan`); an older hub has the
    /// shared `plan_day` only, as v0.5.1 used.
    pub fn private_planning(&self) -> bool {
        self.team.is_some_and(|team| team.personal_plan)
    }

    /// Whether the hub offers workspaces and their invitations (`team`).
    pub fn teams(&self) -> bool {
        self.online && self.team.is_some_and(|team| team.team)
    }

    /// Whether the hub is there to ask.
    pub fn on_hub(&self) -> bool {
        self.online
    }

    /// Whether the hub offers its own chat (`assistant_chat`).
    pub fn hub_chat(&self) -> bool {
        self.online && self.team.is_some_and(|team| team.assistant_chat)
    }

    /// Whether My Day may change for `task`: always with an older hub (its shared `plan_day`); for a shared list
    /// with a newer one, only once its private plans have been read.
    pub fn may_plan_my_day(&self, task: u32) -> bool {
        // Also while the line is down: a shared list's plan is changed only at the hub.
        if !self.last_team.is_some_and(|team| team.personal_plan) {
            return true;
        }
        self.task(task)
            .and_then(|task| self.list(task.list))
            .is_some_and(|list| {
                list.kind == Kind::Personal || (self.online && self.private_plan_ready)
            })
    }

    /// Negotiate support by asking for the caller's private task plans.
    /// Asks the hub who invites this person, where it knows of such.
    pub fn query_invites(&mut self, id: String) {
        if self.teams() {
            self.invites.may_decline = self.team.is_some_and(|team| team.invite_decline);
            let ask = self.invites.ask(id);
            self.outbox.push(ask);
            if self.team.is_some_and(|team| team.owner_offers) {
                self.asks.push(Ask::Offers(self.invites.ask_offers()));
            }
        }
    }

    /// Asks the hub what the assistants want to do and wait for this person with.
    pub fn query_approvals(&mut self) {
        if self.on_hub() {
            let number = self.approvals.ask();
            self.asks.push(Ask::Approvals(number));
        }
    }

    /// Asks the hub how this person's own time stands.
    /// The task `hub` changed or went: the window of what was is read again, if that is about it.
    /// The rules were changed on some device, or one was stopped.
    pub fn stir_rules(&mut self) {
        if let Some(request) = self.automations.stir() {
            self.asks.push(Ask::Rules(request));
        }
    }

    /// The hub is there again: what is open and was asked in vain is asked again.
    pub fn ask_again(&mut self) {
        self.stir_rules();
        if let Some(request) = self.past.again() {
            self.asks.push(Ask::Past(request));
        }
    }

    pub fn stir_past(&mut self, hub: &str) {
        if let Some(request) = self.past.stir(hub) {
            self.asks.push(Ask::Past(request));
        }
    }

    pub fn query_time(&mut self) {
        if self.on_hub()
            && let Some(request) = self.time.read()
        {
            self.asks.push(Ask::Time(request));
        }
    }

    /// Asks the hub for an assistant's work on a task, if it keeps such.
    pub fn query_work(&mut self, id: u32) {
        let hub = self.task(id).map(|task| task.hub.clone());
        if let Some(task) = hub.filter(|hub| !hub.is_empty() && self.on_hub() && self.marks_kept) {
            let number = self.work.ask(&task);
            self.asks.push(Ask::Work { number, task });
        }
    }

    pub fn query_private_plans(&mut self, id: String) {
        self.private_plan_ready = false;
        self.private_plan_pending.clear();
        self.private_plans.clear();
        let shared: Vec<u32> = self
            .lists
            .iter()
            .filter(|list| list.kind == Kind::Board)
            .map(|l| l.id)
            .collect();
        for task in self
            .tasks
            .iter_mut()
            .filter(|task| shared.contains(&task.list))
        {
            task.my_day = false;
        }
        self.private_plan_query = Some(id.clone());
        self.outbox
            .push(json!({"t":"team","op":"plan_list","request_id":id}));
    }

    pub fn private_plan_changed(&mut self, message: &Value, today: Day) {
        let id = text(message, "task_id");
        if id.is_empty() {
            return;
        }
        if let Some(day) = Day::parse(&text(message, "day")) {
            self.private_plans.insert(id.clone(), day);
        } else if message.get("day") == Some(&Value::Null) {
            self.private_plans.remove(&id);
        } else {
            return;
        }
        let is_shared = self
            .task_by_hub(&id)
            .and_then(|task| self.task(task))
            .and_then(|task| self.list(task.list))
            .is_some_and(|list| list.kind == Kind::Board);
        if is_shared && let Some(task) = self.tasks.iter_mut().find(|task| task.hub == id) {
            task.my_day = self.private_plans.get(&id) == Some(&today);
        }
    }

    pub fn private_plan_reply(&mut self, message: &Value, today: Day) {
        let id = text(message, "request_id");
        let ok = message["ok"] == true;
        self.sent_layouts.remove(&id);
        self.sent_menus.remove(&id);
        self.order_reply(&id, ok);
        // One the hub did not take is as it was, unless it was turned again since.
        if let Some(mut turn) = self.sent_seen.remove(&id)
            && !ok
            && !self.seen_untold().iter().any(|one| one.same_switch(&turn))
            && let Some(seen) = &mut self.seen
        {
            turn.on = !turn.on;
            seen.take(&turn);
        }
        if message["op"] == "plan_list" && self.private_plan_query.as_deref() == Some(&id) {
            self.private_plan_query = None;
            if ok && let Some(plans) = message["result"].as_array() {
                self.private_plan_ready = true;
                self.private_plans.clear();
                let shared: Vec<u32> = self
                    .lists
                    .iter()
                    .filter(|list| list.kind == Kind::Board)
                    .map(|l| l.id)
                    .collect();
                for task in self
                    .tasks
                    .iter_mut()
                    .filter(|task| shared.contains(&task.list))
                {
                    task.my_day = false;
                }
                for plan in plans {
                    self.private_plan_changed(plan, today);
                }
            }
        } else if message["op"] == "plan_set"
            && let Some(task_id) = self.private_plan_pending.remove(&id)
        {
            if ok && message["result"]["task_id"].as_str() == Some(&task_id) {
                self.private_plan_changed(&message["result"], today);
            } else {
                let day = self.private_plans.get(&task_id).copied();
                if let Some(task) = self.tasks.iter_mut().find(|task| task.hub == task_id) {
                    task.my_day = day == Some(today);
                }
            }
        }
    }

    /// The hub's line went down: what is here stays, but nothing is changed until it is back.
    pub fn choose_layout(&mut self, id: u32, look: BoardLook) {
        self.layouts.insert(id, look);
        if look != BoardLook::Calendar && self.list(id).is_some_and(|l| l.space != LOCAL_SPACE) {
            self.pending_layouts.insert(id, look);
        }
    }

    pub fn layout_changed(&mut self, hub: &str, value: &Value) {
        let Some(id) = self
            .lists
            .iter()
            .find(|l| !hub.is_empty() && l.hub == hub)
            .map(|l| l.id)
        else {
            return;
        };
        let look = match value.as_str() {
            Some("board") => BoardLook::Columns,
            Some("list") => BoardLook::Rows,
            _ => return,
        };
        if let Some(next) = self.pending_layouts.get(&id) {
            if next != &look {
                return;
            }
            self.pending_layouts.remove(&id);
        }
        if self.layouts.get(&id) != Some(&BoardLook::Calendar) {
            self.layouts.insert(id, look);
        }
    }

    /// What waits for this person's answer, by the key of the island's alert that asks for it.
    pub fn awaited(&self) -> Vec<(&'static str, String)> {
        let asked = self.approvals.waiting.iter().map(|one| &one.id);
        let invited = self.invites.items.iter().map(|one| &one.id);
        let files = self.files.items.iter().filter(|item| item.waits());
        asked
            .map(|id| ("approval", id.clone()))
            .chain(invited.map(|id| ("invite", id.clone())))
            .chain(files.map(|item| ("people-file", item.id.clone())))
            .collect()
    }

    pub fn hub_gone(&mut self) {
        self.views_out.clear();
        self.sent_views.clear();
        // A list delete asked and never answered is asked again once the hub is back.
        for delete in &mut self.list_deletes {
            delete.request = None;
        }
        // So are the look of a list and the person's own menu; what was chosen since stays over them.
        for (id, look) in std::mem::take(&mut self.sent_layouts).into_values() {
            if self.layouts.get(&id) == Some(&look) {
                self.pending_layouts.entry(id).or_insert(look);
            }
        }
        for part in std::mem::take(&mut self.sent_menus).into_values().flatten() {
            let as_it_is = self.menu.as_ref().is_some_and(|menu| {
                let mut same = menu.clone();
                same.take(part.clone());
                same == *menu
            });
            if as_it_is && !self.menu_changes.iter().any(|one| one.same_part(&part)) {
                self.menu_changes.push(part);
            }
        }
        self.team = None;
        self.invites.gone();
        self.approvals.gone();
        self.time.busy = false;
        self.private_plan_ready = false;
        self.private_plan_query = None;
        self.private_plan_pending.clear();
        self.online = false;
        self.email_invites = false;
    }

    // What changed here

    pub fn keeps_views(&self) -> bool {
        self.online && self.team.is_some_and(|team| team.saved_views)
    }

    pub fn hear_views(&mut self, message: &Value) {
        if self.keeps_views() {
            self.views_heard = message["views"].as_array().cloned();
        }
    }

    /// The view that was sent with this request, and what of it.
    pub fn view_answered(&mut self, request: &str) -> Option<(String, Value)> {
        self.sent_views.remove(request)
    }

    /// What the hub has yet to hear, as its messages; `told` brought up to date. Changes the person may not make
    /// (a list or task in a space they only view) are undone.
    pub fn changes(
        &mut self,
        now_ms: i64,
        clock: &Clock,
        new_id: &mut dyn FnMut() -> String,
    ) -> Vec<Value> {
        let mut out = Vec::new();
        // Also while the line is down: what is kept until it is back is known by its id.
        self.name_new(new_id);
        // My day too: it is the day's, with a hub or without one.
        self.turn_day(clock.today);
        self.plan_today(clock.today);
        self.turn_zone(clock);
        if !self.online {
            return out;
        }
        self.tell_marks(now_ms);
        if self.team.is_some_and(|team| team.list_layouts) {
            for (id, look) in std::mem::take(&mut self.pending_layouts) {
                if let Some(list) = self.list(id).filter(|l| !l.hub.is_empty()) {
                    let layout = if look == BoardLook::Columns {
                        "board"
                    } else {
                        "list"
                    };
                    let request = new_id();
                    out.push(json!({"t":"team","op":"layout_set","request_id":request,"list_id":list.hub,"layout":layout}));
                    self.sent_layouts.insert(request, (id, look));
                }
            }
        }
        for (id, view) in std::mem::take(&mut self.views_out) {
            let request = new_id();
            out.push(match view {
                Some(view) => {
                    let message = json!({"t":"team","op":"view_set","request_id":request,"id":id,"view":view});
                    self.sent_views.insert(request, (id, view));
                    message
                }
                None => json!({"t":"team","op":"view_delete","request_id":request,"id":id}),
            });
        }
        if self.team.is_some_and(|team| team.navigation) && !self.menu_changes.is_empty() {
            let mut menu = json!({});
            let parts = std::mem::take(&mut self.menu_changes);
            for part in &parts {
                part.put_in(&mut menu);
            }
            let request = new_id();
            out.push(
                json!({"t":"team","op":"navigation_set","request_id":request,"navigation":menu}),
            );
            self.sent_menus.insert(request, parts);
        }
        if self.team.is_some_and(|team| team.visibility) {
            for turn in std::mem::take(&mut self.seen_turns) {
                let request = new_id();
                out.push(turn.message(&request));
                self.sent_seen.insert(request, turn);
            }
        }
        // This computer's own lists and tasks never go to the hub (they move there only when asked: `move_local`).
        let local = self.local_lists();
        let lists: Vec<u32> = self
            .lists
            .iter()
            .filter(|l| !local.contains(&l.id))
            .map(|l| l.id)
            .collect();
        let columns = self.board_columns();
        for id in lists {
            let writable = self
                .list(id)
                .is_some_and(|l| self.role(&l.space) == "owner" || self.role(&l.space) == "editor");
            let Some(list) = self.lists.iter_mut().find(|l| l.id == id) else {
                continue;
            };
            let wire = list_wire(list, columns);
            if !writable {
                self.sent_lists.remove(&id);
            }
            let told = self
                .sent_lists
                .get(&id)
                .map(|sent| &sent.wire)
                .or_else(|| self.told_lists.get(&id));
            if told == Some(&wire) {
                continue;
            }
            let mut back = None;
            match told {
                Some(told) if !writable => {
                    list.name = text(told, "name");
                    back = columns_of(told);
                }
                _ => {
                    let mut put = wire.clone();
                    put["updated_ms"] = json!(now_ms);
                    out.push(json!({"t": "list", "op": "put", "list": put}));
                    self.sent_lists.insert(id, Sent { wire, at: now_ms });
                }
            }
            // Columns changed in a space this person only views: as the hub has them.
            if let Some(back) = back {
                self.set_columns(id, back);
            }
        }
        let tasks: Vec<u32> = self
            .tasks
            .iter()
            .filter(|t| !local.contains(&t.list))
            .map(|t| t.id)
            .collect();
        let mut undo = Vec::new();
        let mut private_writes = Vec::new();
        for id in tasks {
            let writable = self.task_writable(id);
            let shared = self.private_planning()
                && self
                    .task(id)
                    .and_then(|t| self.list(t.list))
                    .is_some_and(|l| l.kind == Kind::Board);
            let list_hub = self
                .task(id)
                .and_then(|t| self.list(t.list))
                .map(|l| l.hub.clone())
                .unwrap_or_default();
            let column = self.task(id).and_then(|t| self.column_wire(t));
            let Some(task) = self.tasks.iter_mut().find(|t| t.id == id) else {
                continue;
            };
            if !writable {
                self.sent_tasks.remove(&id);
            }
            let told = self
                .sent_tasks
                .get(&id)
                .map(|sent| &sent.wire)
                .or_else(|| self.told_tasks.get(&id));
            if shared {
                if let Some(previous) = told
                    && text(previous, "list_id") != list_hub
                    && self.lists.iter().any(|list| {
                        list.hub == text(previous, "list_id") && list.kind == Kind::Personal
                    })
                {
                    // Moving a personal task into a team must not publish its personal plan.
                    task.plan_day = None;
                    task.my_day = self.private_plans.get(&task.hub) == Some(&clock.today);
                }
                let current = self.private_plans.get(&task.hub) == Some(&clock.today);
                if task.my_day != current {
                    let already = self.private_plan_pending.values().any(|id| id == &task.hub);
                    if self.private_plan_ready && !already {
                        let request = new_id();
                        self.private_plan_pending
                            .insert(request.clone(), task.hub.clone());
                        private_writes
                            .push(json!({"t":"team","op":"plan_set","request_id":request,
                            "task_id":task.hub,"day":task.my_day.then(|| clock.today.key())}));
                    }
                    task.my_day = current;
                }
            }
            let wire = task_wire(task, &list_hub, column, clock);
            if told == Some(&wire) {
                continue;
            }
            if !writable {
                if let Some(told) = told {
                    undo.push(told.clone());
                } else {
                    // Made here in a list this person may not write to: not theirs to keep.
                    task.hub.clear();
                }
                continue;
            }
            if told.is_none_or(|t| t["done"] != wire["done"]) {
                task.done_at_ms = task.done.then_some(now_ms);
            }
            // Of a task the hub has, only what differs from what it last said (or from what is on its way there): the
            // rest stays as it is there.
            let mut put = match self.told_tasks.get(&id) {
                Some(base) => {
                    let sent = self.sent_tasks.get(&id).map(|sent| &sent.wire);
                    let mut put = json!({"id": wire["id"], "title": wire["title"]});
                    let changed = changed_keys(&wire, base, sent);
                    // The hub wants a title with every change: this one is not new, and may be older than its own.
                    if !changed.contains(&"title") {
                        put["title_kept"] = json!(true);
                    }
                    for key in changed {
                        put[key] = wire[key].clone();
                    }
                    put
                }
                None => wire.clone(),
            };
            if put.get("done").is_some() {
                put["done_at_ms"] = json!(task.done_at_ms);
            }
            let at = self.stamp(id, now_ms);
            put["updated_ms"] = json!(at);
            // What it changes, and what was last sent of it: at another version the hub asks for the two to be joined.
            let seen = [
                self.told_at.get(&id),
                self.sent_tasks.get(&id).map(|sent| &sent.at),
            ];
            let seen: Vec<_> = seen.into_iter().flatten().collect();
            if !seen.is_empty() {
                put["seen_ms"] = json!(seen);
            }
            let column = put["column_id"].is_string();
            out.push(json!({"t": "task", "op": "put", "task": put}));
            if column {
                self.implicit_column.remove(&id);
            }
            self.sent_tasks.insert(id, Sent { wire, at });
        }
        self.tasks
            .retain(|t| !t.hub.is_empty() || local.contains(&t.list));
        for told in undo {
            self.hub_task(&told, clock);
        }
        // A task deleted here is told once its delete can no longer be undone.
        for id in self.gone_tasks() {
            if let Some(hub) = self.hub_id(id) {
                let at = self.stamp(id, now_ms);
                out.push(json!({"t": "task", "op": "delete", "id": hub, "updated_ms": at}));
                self.sent_deletes.insert(hub, at);
            }
            self.told_tasks.remove(&id);
            self.told_at.remove(&id);
            self.sent_tasks.remove(&id);
            self.comments.remove(&id);
        }
        out.extend(private_writes);
        for delete in self.list_deletes.iter_mut().filter(|d| d.request.is_none()) {
            let request = new_id();
            out.push(json!({"t": "list", "op": "delete", "id": delete.hub,
                "updated_ms": delete.updated_ms, "request_id": request}));
            delete.request = Some(request);
        }
        out
    }

    /// Whether each person's plan for a team's task is their own (also while the hub is away), so not the task's.
    fn planned_apart(&self) -> HashSet<u32> {
        if !self.last_team.is_some_and(|team| team.personal_plan) {
            return HashSet::new();
        }
        let boards = self.lists.iter().filter(|l| l.kind == Kind::Board);
        boards.map(|l| l.id).collect()
    }

    /// As the day turns, a task planned for the day before is no longer in My day, and one planned for this one is.
    fn turn_day(&mut self, today: Day) {
        if self.today == Some(today) {
            return;
        }
        let Some(over) = self.today.replace(today) else {
            return;
        };
        let apart = self.planned_apart();
        for task in &mut self.tasks {
            task.my_day = if apart.contains(&task.list) {
                self.private_plans.get(&task.hub) == Some(&today)
            } else {
                // One put in My day since the last look was put in the new day's.
                task.plan_day == Some(today) || task.my_day && task.plan_day != Some(over)
            };
        }
        self.plan_today(today);
    }

    /// Windows' time zone changed: the hub's reminders, at their moments still, shown by the clock here now.
    fn turn_zone(&mut self, clock: &Clock) {
        for task in &mut self.tasks {
            if let Some(remind) = &mut task.remind
                && let Some((was, ms)) = task.remind_ms
                && was == remind.at
                && let Some(at) = (clock.at_of)(ms)
            {
                remind.at = at;
                task.remind_ms = Some((at, ms));
            }
        }
    }

    /// What was put in My day or taken off it, written as the task's day.
    fn plan_today(&mut self, today: Day) {
        let apart = self.planned_apart();
        for task in self.tasks.iter_mut().filter(|t| !apart.contains(&t.list)) {
            if task.my_day {
                task.plan_day = Some(today);
            } else if task.plan_day == Some(today) {
                task.plan_day = None;
            }
        }
    }

    /// Ids for what was made here in the hub's lists: a list, its columns, a task, its steps.
    fn name_new(&mut self, new_id: &mut dyn FnMut() -> String) {
        let local = self.local_lists();
        for list in self.lists.iter_mut().filter(|l| !local.contains(&l.id)) {
            if list.hub.is_empty() {
                list.hub = new_id();
            }
            for column in list.columns.iter_mut().filter(|c| c.hub.is_empty()) {
                column.hub = new_id();
            }
        }
        for task in self.tasks.iter_mut().filter(|t| !local.contains(&t.list)) {
            if task.hub.is_empty() {
                task.hub = new_id();
            }
            for step in task.subtasks.iter_mut().filter(|s| s.id.is_empty()) {
                step.id = new_id();
            }
        }
    }

    /// A comment from this person on a task; its message for the hub (none if it may not be made).
    pub fn comment(&mut self, task: u32, words: &str, now_ms: i64, id: String) -> Option<Value> {
        let words = words.trim();
        if words.is_empty() || !self.online || !self.task_writable(task) {
            return None;
        }
        let hub = self.task(task)?.hub.clone();
        let comment = Comment {
            id: id.clone(),
            text: words.chars().take(COMMENT).collect(),
            by: self.me.0.clone(),
            by_name: self.me.1.clone(),
            agent: None,
            created_ms: now_ms,
            updated_ms: now_ms,
        };
        let message = json!({"t": "comment", "op": "put", "comment": {
            "id": id, "task_id": hub, "text": comment.text, "created_ms": now_ms, "updated_ms": now_ms}});
        self.comments.entry(task).or_default().push(comment);
        self.sent_comments.push(message["comment"].clone());
        Some(message)
    }

    /// This person's own comment taken away; its message for the hub.
    pub fn uncomment(&mut self, task: u32, id: &str) -> Option<Value> {
        let me = self.me.0.clone();
        let comments = self.comments.get_mut(&task)?;
        let at = comments.iter().position(|c| c.id == id && c.by == me)?;
        comments.remove(at);
        self.comment_answered(id);
        Some(json!({"t": "comment", "op": "delete", "id": id}))
    }
}

/// The space of this computer's own lists (onboarding-spec.md, C9): tasks without a hub, never told to one.
pub const LOCAL_SPACE: &str = "this-computer";

fn local_space() -> Space {
    Space {
        id: LOCAL_SPACE.into(),
        name: "This computer".into(),
        role: "owner".into(),
        ai: AiAccess::Write,
    }
}

/// The name this computer's default list takes once a hub is joined and its tasks were kept here.
pub const KEPT_LIST: &str = "On this device";

impl Board {
    /// This computer's own lists.
    pub fn local_lists(&self) -> Vec<u32> {
        self.lists
            .iter()
            .filter(|l| l.space == LOCAL_SPACE)
            .map(|l| l.id)
            .collect()
    }

    /// How many tasks are this computer's own.
    pub fn local_count(&self) -> usize {
        let local = self.local_lists();
        self.tasks
            .iter()
            .filter(|t| local.contains(&t.list))
            .count()
    }

    /// Whether every list here is this computer's own (no hub's yet).
    pub fn only_local(&self) -> bool {
        !self.lists.is_empty() && self.lists.iter().all(|l| l.space == LOCAL_SPACE)
    }

    /// This computer's own lists and tasks taken in from its file, once. With `fresh` (no hub) and nothing kept, an
    /// empty "Tasks" list, so there is somewhere to write.
    pub fn take_local(
        &mut self,
        file: Option<&crate::local_tasks::LocalFile>,
        fresh: bool,
        today: Day,
    ) {
        use crate::local_tasks::LocalList;
        self.turn_day(today);
        if !self.local_lists().is_empty() {
            return;
        }
        let mut lists: Vec<LocalList> = file.map(|f| f.lists.clone()).unwrap_or_default();
        // Beside a hub, only lists that still hold tasks: empty ones would sit next to the hub's own.
        if !fresh && lists.iter().all(|list| list.tasks.is_empty()) {
            return;
        }
        if lists.is_empty() {
            if !fresh {
                return;
            }
            lists.push(LocalList {
                board_view: None,
                name: "Tasks".into(),
                tasks: Vec::new(),
            });
        }
        for (place, saved) in lists.into_iter().enumerate() {
            let list = self.fresh();
            // Before the hub's lists: the first of My lists.
            self.lists.insert(
                place,
                List {
                    id: list,
                    name: saved.name,
                    icon: "isle-list",
                    kind: Kind::Personal,
                    depth: 0,
                    columns: Vec::new(),
                    hub: String::new(),
                    space: LOCAL_SPACE.into(),
                    default: place == 0,
                    position: None,
                },
            );
            if let Some(board) = saved.board_view {
                self.layouts.insert(
                    list,
                    if board {
                        BoardLook::Columns
                    } else {
                        BoardLook::Rows
                    },
                );
            }
            for kept in saved.tasks {
                let id = self.fresh();
                let plan_day = kept.plan_day.as_deref().and_then(Day::parse);
                self.tasks.push(Task {
                    note: kept.note,
                    done: kept.done,
                    done_at_ms: kept.done_at_ms,
                    due: kept
                        .due_date
                        .as_deref()
                        .and_then(Day::parse)
                        .map(|day| Due {
                            day,
                            minute: kept.due_time.as_deref().and_then(minute_of),
                        }),
                    plan_day,
                    my_day: plan_day == Some(today),
                    remind: kept.remind_at.as_deref().and_then(|at| {
                        let (day, time) = at.split_once('T')?;
                        let (day, minute) = (Day::parse(day)?, minute_of(time)?);
                        Some(Remind {
                            at: At { day, minute },
                            repeat: repeat_of(kept.remind_repeat.as_deref().unwrap_or_default()),
                            before: None,
                        })
                    }),
                    pinned: kept.pinned,
                    tags: kept.tags,
                    subtasks: kept
                        .subtasks
                        .into_iter()
                        .map(|s| Subtask {
                            id: String::new(),
                            title: s.title,
                            done: s.done,
                        })
                        .collect(),
                    ..Task::new(id, &kept.title, list)
                });
            }
        }
        if !self.spaces.iter().any(|s| s.id == LOCAL_SPACE) {
            self.spaces.push(local_space());
        }
    }

    /// This computer's own lists and tasks as its file keeps them (My day as the day planned, `today` for one
    /// planned now); none once there are none.
    pub fn local_file(&self, today: Day) -> Option<crate::local_tasks::LocalFile> {
        use crate::local_tasks::{LocalFile, LocalList, LocalSubtask, LocalTask};
        let lists: Vec<LocalList> = self
            .lists
            .iter()
            .filter(|l| l.space == LOCAL_SPACE)
            .map(|list| LocalList {
                board_view: self.layouts.get(&list.id).and_then(|look| match look {
                    BoardLook::Columns => Some(true),
                    BoardLook::Rows => Some(false),
                    BoardLook::Calendar => None,
                }),
                name: list.name.clone(),
                tasks: self
                    .tasks
                    .iter()
                    .filter(|t| t.list == list.id)
                    .map(|t| LocalTask {
                        title: t.title.clone(),
                        note: t.note.clone(),
                        done: t.done,
                        done_at_ms: t.done_at_ms,
                        due_date: t.due.map(|d| d.day.key()),
                        due_time: t
                            .due
                            .and_then(|d| d.minute)
                            .map(|m| format!("{:02}:{:02}", m / 60, m % 60)),
                        plan_day: if t.my_day {
                            Some(today.key())
                        } else {
                            t.plan_day.filter(|day| *day != today).map(Day::key)
                        },
                        remind_at: t.remind.map(|Remind { at, .. }| {
                            format!(
                                "{}T{:02}:{:02}",
                                at.day.key(),
                                at.minute / 60,
                                at.minute % 60
                            )
                        }),
                        remind_repeat: t
                            .remind
                            .and_then(|r| repeat_word(r.repeat).as_str().map(str::to_owned)),
                        pinned: t.pinned,
                        tags: t.tags.clone(),
                        subtasks: t
                            .subtasks
                            .iter()
                            .map(|s| LocalSubtask {
                                title: s.title.clone(),
                                done: s.done,
                            })
                            .collect(),
                    })
                    .collect(),
            })
            .collect();
        (!lists.is_empty()).then_some(LocalFile { version: 1, lists })
    }

    /// When each open task of this computer alone is to be reminded of: its reminder, else its due time, as the hub
    /// does for its own.
    pub fn local_moments(&self, clock: &Clock) -> Vec<(u32, i64)> {
        let local = self.local_lists();
        self.tasks
            .iter()
            .filter(|task| !task.done && local.contains(&task.list))
            .filter_map(|task| {
                let due = || {
                    let Due { day, minute } = task.due?;
                    minute.map(|minute| At { day, minute })
                };
                let at = task.remind.map(|remind| remind.at).or_else(due)?;
                Some((task.id, (clock.ms_of)(at)?))
            })
            .collect()
    }

    /// The task's reminder rang: a repeating one is set to its next time after `now`.
    pub fn local_rang(&mut self, id: u32, clock: &Clock, now: i64) {
        if let Some(remind) = self.task_mut(id).and_then(|task| task.remind.as_mut())
            && let Some(at) = remind.next(clock, now)
        {
            remind.at = at;
        }
    }

    /// The hub's list this computer's tasks move to: the person's default list, else the first of their own.
    fn move_target(&self) -> Option<u32> {
        let hub = |l: &&List| l.space != LOCAL_SPACE && !l.hub.is_empty() && self.writable(l.id);
        self.lists
            .iter()
            .filter(hub)
            .find(|l| l.default)
            .or_else(|| {
                self.lists
                    .iter()
                    .filter(hub)
                    .find(|l| l.kind == Kind::Personal)
            })
            .map(|l| l.id)
    }

    /// This computer's tasks moved to the hub's default list as new tasks there (titles, notes, due dates, done,
    /// subtasks, tags; the next `changes` tells the hub), and its own lists gone. How many moved; none while the
    /// hub's lists aren't here yet.
    pub fn move_local(&mut self) -> Option<usize> {
        if !self.online {
            return None;
        }
        let target = self.move_target()?;
        let local = self.local_lists();
        let mut moved = 0;
        for task in self.tasks.iter_mut().filter(|t| local.contains(&t.list)) {
            task.list = target;
            task.column = 0;
            task.hub.clear();
            for sub in &mut task.subtasks {
                sub.id.clear();
            }
            moved += 1;
        }
        self.lists.retain(|l| l.space != LOCAL_SPACE);
        self.spaces.retain(|s| s.id != LOCAL_SPACE);
        Some(moved)
    }

    /// Joined with nothing of this computer's own to keep: its empty lists go, so only the hub's show.
    pub fn drop_empty_local(&mut self) {
        if self.local_count() == 0 {
            self.lists.retain(|l| l.space != LOCAL_SPACE);
            self.spaces.retain(|s| s.id != LOCAL_SPACE);
        }
    }

    /// Kept on this computer beside a hub: its default list named so, apart from the hub's own "Tasks".
    pub fn keep_local(&mut self) {
        if let Some(list) = self
            .lists
            .iter_mut()
            .find(|l| l.space == LOCAL_SPACE && l.default)
        {
            list.name = KEPT_LIST.into();
        }
    }

    /// The hub left: what was its goes, this computer's own stays (with an empty list if there was none).
    pub fn hub_left(&mut self, today: Day) {
        self.turn_day(today);
        let local = self.local_file(today);
        *self = Self {
            prefs: self.prefs.clone(),
            page_done: self.page_done,
            day_of_ms: self.day_of_ms,
            next: self.next,
            ..Self::empty()
        };
        self.take_local(local.as_ref(), true, today);
    }
}

/// `ids` without `id`, or with it at the end.
fn turned(ids: &[String], id: &str) -> Vec<String> {
    let mut left: Vec<String> = ids.iter().filter(|one| *one != id).cloned().collect();
    if left.len() == ids.len() {
        left.push(id.to_owned());
    }
    left
}

/// A change that has nowhere to go: its task is deleted, or no more this person's to change.
#[derive(Debug, Clone, PartialEq)]
pub struct Unkept {
    pub title: String,
    /// The task is still there to read.
    pub there: bool,
    /// What was written of it here, to copy; empty if only something short was changed.
    pub words: String,
}

impl Unkept {
    /// Of `mine`, as it was before the change (`base`; none if it was made here). None if nothing was changed.
    fn of(mine: &Value, base: Option<&Value>, there: bool) -> Option<Self> {
        let title = text(mine, "title");
        let note = text(mine, "note");
        let words = match base {
            Some(base) => {
                if changed_keys(mine, base, None).is_empty() {
                    return None;
                }
                let new = |key: &str, now: &str| (text(base, key) != now).then(|| now.to_owned());
                let all = [new("title", &title), new("note", &note)];
                all.into_iter().flatten().collect::<Vec<_>>().join("\n")
            }
            None => [title.as_str(), &note].join("\n"),
        };
        Some(Self {
            title,
            there,
            words: words.trim().to_owned(),
        })
    }
}

/// Whether what the hub says of a thing (`said`) has in it the change sent at `sent`: it is that one or a newer.
/// A hub that doesn't say when is taken at its word.
fn taken(said: &Value, sent: Option<i64>) -> bool {
    sent.is_some_and(|sent| said["updated_ms"].as_i64().is_none_or(|said| said >= sent))
}

/// A list as the hub's put has it; its columns only to a hub that keeps them.
fn list_wire(list: &List, columns: bool) -> Value {
    let mut wire = json!({"id": list.hub, "space_id": list.space, "name": list.name});
    if columns {
        wire["columns"] = list
            .columns
            .iter()
            .map(|c| json!({"id": c.hub, "name": c.name}))
            .collect();
    }
    if let Some(position) = list.position {
        wire["position"] = json!(position);
    }
    wire
}

/// A task as the hub's put has it (all but who and when); its `column_id` only to a hub that keeps columns.
fn task_wire(task: &Task, list: &str, column: Option<Value>, clock: &Clock) -> Value {
    let mut wire = json!({
        "id": task.hub,
        "list_id": list,
        "title": task.title,
        "done": task.done,
        "note": task.note,
        "due_date": task.due.map(|d| d.day.key()),
        "due_time": task.due.and_then(|d| d.minute).map(|m| format!("{:02}:{:02}", m / 60, m % 60)),
        "plan_day": task.plan_day.map(Day::key),
        "remind_at_ms": task.remind.and_then(|r| match task.remind_ms {
            Some((at, ms)) if at == r.at => Some(ms),
            _ => (clock.ms_of)(r.at),
        }),
        "remind_repeat": task.remind.map_or(Value::Null, |r| repeat_word(r.repeat)),
        "pinned": task.pinned,
        "tags": task.tags,
        "subtasks": task.subtasks.iter().enumerate()
            .map(|(i, s)| json!({"id": s.id, "title": s.title, "done": s.done, "position": i}))
            .collect::<Vec<_>>(),
        "assignee_ids": task.assignees,
    });
    if let Some(column) = column {
        wire["column_id"] = column;
    }
    if task.repeat_told {
        wire["repeat"] = task.repeat.as_ref().map_or(Value::Null, Rule::value);
    }
    let before = task.remind.and_then(|remind| remind.before);
    if task.before_told || before.is_some() {
        wire["remind_before"] = json!(before);
    }
    // Only a hub that keeps the order gave it one, or lets one be given.
    if let Some(rank) = &task.rank {
        wire["rank"] = json!(rank);
    }
    wire
}

/// A task's tags, people or steps (known by their ids) changed here and elsewhere meanwhile: what either added is
/// there, what either took away is not, and of one both changed mine stays. Mine are in my order.
fn met_rows(base: &Value, mine: &Value, theirs: &Value) -> Value {
    let rows = |of: &Value| of.as_array().cloned().unwrap_or_default();
    let (base, mine, theirs) = (rows(base), rows(mine), rows(theirs));
    if mine == base {
        return Value::Array(theirs);
    }
    let same = |a: &Value, b: &Value| match (a.get("id"), b.get("id")) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    };
    let find = |rows: &[Value], row: &Value| rows.iter().find(|one| same(one, row)).cloned();
    let mut met: Vec<Value> = Vec::new();
    for row in &mine {
        match (find(&base, row), find(&theirs, row)) {
            // Taken away there.
            (Some(_), None) => {}
            (Some(was), Some(there)) => {
                let mut row = row.clone();
                for (key, value) in row.as_object_mut().into_iter().flatten() {
                    if was.get(key) == Some(value)
                        && let Some(there) = there.get(key)
                    {
                        *value = there.clone();
                    }
                }
                met.push(row);
            }
            (None, _) => met.push(row.clone()),
        }
    }
    for row in theirs {
        // One there and not here: added there, or taken away here.
        if find(&mine, &row).is_none() && find(&base, &row).is_none() {
            met.push(row);
        }
    }
    for (place, row) in met.iter_mut().enumerate() {
        if let Some(position) = row.get_mut("position") {
            *position = json!(place);
        }
    }
    Value::Array(met)
}

/// What of a task (`wire`, as `task_wire` has it) differs from `base`, or from `sent` if that is on its way: the
/// hub's names of it. The hub takes a due date with its time, and a list with its column, so they go together.
fn changed_keys<'a>(wire: &'a Value, base: &Value, sent: Option<&Value>) -> Vec<&'a str> {
    let now = |key: &str| wire.get(key).unwrap_or(&Value::Null);
    let differs = |key: &str| {
        let other = |was: &Value| was.get(key).unwrap_or(&Value::Null) != now(key);
        other(base) || sent.is_some_and(other)
    };
    wire.as_object()
        .into_iter()
        .flat_map(|task| task.keys())
        .map(String::as_str)
        .filter(|key| match *key {
            "id" => false,
            "done_at_ms" => differs("done"),
            "due_date" | "due_time" => differs("due_date") || differs("due_time"),
            "column_id" => differs("column_id") || differs("list_id"),
            key => differs(key),
        })
        .collect()
}

/// The titles in a list pasted from elsewhere: a line each, without its bullet, number or tick.
pub fn step_lines(words: &str) -> impl Iterator<Item = String> + '_ {
    words.lines().filter_map(|line| {
        let mut line = line.trim();
        for mark in ["- ", "* ", "\u{2022}", "\u{2013} ", "\u{2014} "] {
            line = line.strip_prefix(mark).unwrap_or(line).trim_start();
        }
        for tick in ["[ ]", "[x]", "[X]"] {
            line = line.strip_prefix(tick).unwrap_or(line).trim_start();
        }
        if let Some((number, rest)) = line.split_once(['.', ')'])
            && (1..=2).contains(&number.len())
            && number.bytes().all(|b| b.is_ascii_digit())
            && rest.starts_with(' ')
        {
            line = rest.trim_start();
        }
        (!line.is_empty()).then(|| line.chars().take(TITLE).collect())
    })
}

/// Whether `filter` lets `task` through, today being `today`.
pub fn passes(filter: &Filter, task: &Task, today: Day) -> bool {
    match filter {
        Filter::Everything => true,
        Filter::Overdue => !task.done && task.due.is_some_and(|d| d.day < today),
        Filter::NoDate => !task.done && task.due.is_none(),
        Filter::Open => !task.done,
        Filter::Completed => task.done,
        Filter::Today => !task.done && (task.my_day || task.pinned),
    }
}

/// "This evening": 7:00 PM today; later in the evening, the next half hour (none past 11:30 PM).
pub fn this_evening(now: At) -> Option<At> {
    let evening = 19 * 60;
    if now.minute < evening - 30 {
        return Some(At {
            day: now.day,
            minute: evening,
        });
    }
    let next = (now.minute / 30 + 1) * 30 + 30;
    (next <= 23 * 60 + 30).then_some(At {
        day: now.day,
        minute: next,
    })
}

/// When "Tomorrow morning", "Pick date and time" and a date-only reminder are: 9:00 AM, in minutes.
pub const MORNING: u32 = 9 * 60;

/// "Tomorrow morning": 9:00 AM tomorrow (`MORNING`).
pub fn tomorrow_morning(now: At, minute: u32) -> At {
    At {
        day: now.day.add(1),
        minute,
    }
}

/// The next weekday `weekday` (0 Sunday) after `day`.
pub fn next_weekday(day: Day, weekday: u32) -> Day {
    let ahead = (i64::from(weekday) - i64::from(day.weekday())).rem_euclid(7);
    day.add(if ahead == 0 { 7 } else { ahead })
}

/// `text` without its last word when that is one of `words`.
fn without_last<'a>(text: &'a str, words: &[&str]) -> &'a str {
    match text.rsplit_once(char::is_whitespace) {
        Some((rest, word)) if words.contains(&word.to_lowercase().as_str()) => rest.trim_end(),
        _ => text,
    }
}

/// The day said at the end of a title, and the title without it: "tomorrow", "on Friday", "January 5" / "на завтра",
/// "в пятницу", "к 5 января". A weekday needs its "on" ("Black Friday" is a name), and what is said to be since, after
/// or about a day is no due date. None if nothing of a title is left.
fn day_said(text: &str, today: Day) -> Option<(&str, Day)> {
    const NEAR: [(&str, i64); 5] = [
        ("today", 0),
        ("сегодня", 0),
        ("tomorrow", 1),
        ("завтра", 1),
        ("послезавтра", 2),
    ];
    /// Sunday first: as "on Friday" / "в пятницу", "до пятницы", "к пятнице" say them.
    const WEEKDAYS: [[&str; 4]; 7] = [
        ["sunday", "воскресенье", "воскресенья", "воскресенью"],
        ["monday", "понедельник", "понедельника", "понедельнику"],
        ["tuesday", "вторник", "вторника", "вторнику"],
        ["wednesday", "среду", "среды", "среде"],
        ["thursday", "четверг", "четверга", "четвергу"],
        ["friday", "пятницу", "пятницы", "пятнице"],
        ["saturday", "субботу", "субботы", "субботе"],
    ];
    const FOR: [&str; 7] = ["on", "by", "for", "на", "до", "к", "ко"];
    const NOT_DUE: [&str; 16] = [
        "since",
        "after",
        "from",
        "about",
        "through",
        "с",
        "со",
        "от",
        "после",
        "за",
        "про",
        "по",
        "о",
        "об",
        "между",
        "and",
    ];
    let (rest, last) = text.rsplit_once(char::is_whitespace)?;
    let rest = rest.trim_end();
    let word = last.to_lowercase();
    let before = |text: &str| {
        text.rsplit(char::is_whitespace)
            .next()
            .unwrap_or_default()
            .to_lowercase()
    };
    if let Some((_, ahead)) = NEAR.iter().find(|(name, _)| *name == word) {
        return some_title(without_last(rest, &FOR), today.add(*ahead));
    }
    if let Some(weekday) = WEEKDAYS
        .iter()
        .position(|names| names.contains(&word.as_str()))
    {
        let names = WEEKDAYS[weekday];
        let little = before(rest);
        let fits = match little.as_str() {
            "on" | "by" | "for" => word == names[0],
            "в" | "во" | "на" => word == names[1],
            "до" => word == names[2],
            "к" | "ко" => word == names[3],
            _ => false,
        };
        return fits
            .then(|| rest.rsplit_once(char::is_whitespace))
            .flatten()
            .and_then(|(rest, _)| {
                some_title(rest.trim_end(), next_weekday(today, weekday as u32))
            });
    }
    // "5 January 2027" / "5 января 2027".
    let (rest, word, year) = match word.parse::<i32>() {
        Ok(year) if (2020..2100).contains(&year) => {
            let (rest, word) = rest.rsplit_once(char::is_whitespace)?;
            (
                rest.trim_end(),
                word.trim_end_matches(',').to_lowercase(),
                Some(year),
            )
        }
        _ => (rest, word, None),
    };
    let (rest, other) = rest.rsplit_once(char::is_whitespace)?;
    let (rest, other) = (rest.trim_end(), other.to_lowercase());
    let month = |word: &str| {
        (0..12).find(|m| {
            word == MONTHS_RU[*m]
                || word == MONTHS_EN[*m].to_lowercase()
                || word == MONTHS_LONG_EN[*m].to_lowercase()
        })
    };
    // "5 января", "5 January", and the English "January 5".
    let (number, month) = match (month(&word), month(&other)) {
        (Some(month), _) => (other, month),
        (None, Some(month)) if !other.chars().any(|c| ('а'..='я').contains(&c)) => (word, month),
        _ => return None,
    };
    let number = number
        .chars()
        .all(|c| c.is_ascii_digit())
        .then(|| number.parse::<u32>().ok())
        .flatten()?;
    if NOT_DUE.contains(&before(rest).as_str()) {
        return None;
    }
    let of = |year| Day::new(year, month as u32 + 1, number);
    let day = match year {
        Some(year) => of(year)?,
        // The next such day: one gone by this year is next year's.
        None => of(today.year)
            .filter(|day| *day >= today)
            .or_else(|| of(today.year + 1))?,
    };
    some_title(without_last(rest, &FOR), day)
}

fn some_title(title: &str, day: Day) -> Option<(&str, Day)> {
    (!title.trim().is_empty()).then_some((title, day))
}

/// A time as people type it, in minutes: "9", "9:30", "9.30", "930", "9:30 pm".
pub fn time_said(text: &str) -> Option<u32> {
    let text = text.trim().to_lowercase();
    let (text, half) = match (text.strip_suffix("am"), text.strip_suffix("pm")) {
        (Some(rest), _) => (rest.trim_end().to_owned(), Some(0)),
        (_, Some(rest)) => (rest.trim_end().to_owned(), Some(12)),
        _ => (text, None),
    };
    let (hour, minute) = match text.split_once([':', '.', ' ']) {
        Some((h, m)) => (h, m),
        None if text.len() > 2 && text.is_ascii() => text.split_at(text.len() - 2),
        None => (text.as_str(), "00"),
    };
    let digits = |part: &str| {
        (matches!(part.len(), 1 | 2) && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<u32>().ok())
            .flatten()
    };
    let (hour, minute) = (digits(hour)?, digits(minute).filter(|_| minute.len() == 2)?);
    let hour = match half {
        Some(half) if (1..=12).contains(&hour) => hour % 12 + half,
        Some(_) => return None,
        None => hour,
    };
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

/// The six weeks a month's grid shows, from the week its first day is in.
pub fn month_grid(month: Day, week_start: u32) -> [Day; 42] {
    let first = Day { day: 1, ..month };
    let start = week_of(first, week_start);
    std::array::from_fn(|i| start.add(i as i64))
}

/// The first day of the week `day` is in, the week starting on `week_start` (0 Sunday).
pub fn week_of(day: Day, week_start: u32) -> Day {
    let back = (i64::from(day.weekday()) - i64::from(week_start)).rem_euclid(7);
    day.add(-back)
}

/// Words in the window's language: English, or Russian where Windows or Settings say so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Ru,
}

const WEEKDAYS_EN: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const WEEKDAYS_RU: [&str; 7] = ["вс", "пн", "вт", "ср", "чт", "пт", "сб"];
const WEEKDAYS_LONG_EN: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const WEEKDAYS_LONG_RU: [&str; 7] = [
    "воскресенье",
    "понедельник",
    "вторник",
    "среда",
    "четверг",
    "пятница",
    "суббота",
];
const MONTHS_EN: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MONTHS_LONG_EN: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
/// Russian months as a date has them ("17 декабря") and as a title has them ("Декабрь").
const MONTHS_RU: [&str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];
const MONTHS_TITLE_RU: [&str; 12] = [
    "Январь",
    "Февраль",
    "Март",
    "Апрель",
    "Май",
    "Июнь",
    "Июль",
    "Август",
    "Сентябрь",
    "Октябрь",
    "Ноябрь",
    "Декабрь",
];

pub fn weekday_short(day: Day, lang: Lang) -> &'static str {
    let i = day.weekday() as usize;
    match lang {
        Lang::En => WEEKDAYS_EN[i],
        Lang::Ru => WEEKDAYS_RU[i],
    }
}

/// "Thursday, December 17" / "четверг, 17 декабря".
pub fn long_date(day: Day, lang: Lang) -> String {
    let (w, m) = (day.weekday() as usize, day.month as usize - 1);
    match lang {
        Lang::En => format!("{}, {} {}", WEEKDAYS_LONG_EN[w], MONTHS_LONG_EN[m], day.day),
        Lang::Ru => format!("{}, {} {}", WEEKDAYS_LONG_RU[w], day.day, MONTHS_RU[m]),
    }
}

/// "December 17" / "17 декабря": inside a sentence, where a weekday would need its own ending.
pub fn plain_date(day: Day, lang: Lang) -> String {
    let m = day.month as usize - 1;
    match lang {
        Lang::En => format!("{} {}", MONTHS_LONG_EN[m], day.day),
        Lang::Ru => format!("{} {}", day.day, MONTHS_RU[m]),
    }
}

/// "Dec 30" / "30 дек": where there is little room.
pub fn short_date(day: Day, lang: Lang) -> String {
    let m = day.month as usize - 1;
    match lang {
        Lang::En => format!("{} {}", MONTHS_EN[m], day.day),
        // "мая" is as short as it gets; the others' first three letters are how they are cut in Russian.
        Lang::Ru => format!(
            "{} {}",
            day.day,
            MONTHS_RU[m].chars().take(3).collect::<String>()
        ),
    }
}

/// "December 2026" / "Декабрь 2026".
pub fn month_title(day: Day, lang: Lang) -> String {
    let m = day.month as usize - 1;
    match lang {
        Lang::En => format!("{} {}", MONTHS_LONG_EN[m], day.year),
        Lang::Ru => format!("{} {}", MONTHS_TITLE_RU[m], day.year),
    }
}

/// The months from `first` to `last`: "December 2026", "May \u{2013} June 2026", "December 2026 \u{2013} January 2027".
pub fn months_title(first: Day, last: Day, lang: Lang) -> String {
    if (first.year, first.month) == (last.year, last.month) {
        return month_title(first, lang);
    }
    let end = month_title(last, lang);
    let (from, end) = match lang {
        Lang::En => (MONTHS_LONG_EN[first.month as usize - 1], end),
        Lang::Ru => (
            MONTHS_TITLE_RU[first.month as usize - 1],
            end.to_lowercase(),
        ),
    };
    if first.year == last.year {
        format!("{from} \u{2013} {end}")
    } else {
        format!("{from} {} \u{2013} {end}", first.year)
    }
}

/// A day near today in words: "Today", "Tomorrow", "Yesterday", else "Fri, Dec 18" (and the year if another).
pub fn day_words(day: Day, today: Day, lang: Lang) -> String {
    let near = match (day.number() - today.number(), lang) {
        (0, Lang::En) => Some("Today"),
        (1, Lang::En) => Some("Tomorrow"),
        (-1, Lang::En) => Some("Yesterday"),
        (0, Lang::Ru) => Some("Сегодня"),
        (1, Lang::Ru) => Some("Завтра"),
        (-1, Lang::Ru) => Some("Вчера"),
        _ => None,
    };
    if let Some(near) = near {
        return near.to_owned();
    }
    let m = day.month as usize - 1;
    let mut words = match lang {
        Lang::En => format!("{}, {} {}", weekday_short(day, lang), MONTHS_EN[m], day.day),
        Lang::Ru => format!("{}, {} {}", weekday_short(day, lang), day.day, MONTHS_RU[m]),
    };
    if day.year != today.year {
        words.push_str(&format!(" {}", day.year));
    }
    words
}

/// "9:00 AM" or "09:00".
pub fn time_words(minute: u32, twelve: bool) -> String {
    let (h, m) = (minute / 60, minute % 60);
    if twelve {
        let half = if h < 12 { "AM" } else { "PM" };
        format!("{}:{m:02} {half}", (h + 11) % 12 + 1)
    } else {
        format!("{h:02}:{m:02}")
    }
}

/// A moment in full, for the reminder: "Fri, Dec 18, 2026 at 9:00 AM" / "пт, 18 декабря 2026 в 09:00".
pub fn exact(at: At, lang: Lang, twelve: bool) -> String {
    let m = at.day.month as usize - 1;
    let time = time_words(at.minute, twelve);
    match lang {
        Lang::En => format!(
            "{}, {} {}, {} at {time}",
            weekday_short(at.day, lang),
            MONTHS_EN[m],
            at.day.day,
            at.day.year
        ),
        Lang::Ru => format!(
            "{}, {} {} {} в {time}",
            weekday_short(at.day, lang),
            at.day.day,
            MONTHS_RU[m],
            at.day.year
        ),
    }
}

/// A moment near today, short: "Today, 7:00 PM" / "Завтра, 09:00".
pub fn at_words(at: At, today: Day, lang: Lang, twelve: bool) -> String {
    format!(
        "{}, {}",
        day_words(at.day, today, lang),
        time_words(at.minute, twelve)
    )
}

pub fn due_words(due: Due, today: Day, lang: Lang, twelve: bool) -> String {
    match due.minute {
        Some(minute) => at_words(
            At {
                day: due.day,
                minute,
            },
            today,
            lang,
            twelve,
        ),
        None => day_words(due.day, today, lang),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn today() -> Day {
        // A Thursday.
        Day::new(2026, 12, 17).unwrap()
    }

    #[test]
    fn quick_device_task() {
        let mut board = Board::demo(today());
        let id = board
            .quick_add("Отчёт завтра 9:30 #work @ПК", WORK, 0, None, false, today())
            .unwrap();
        let task = board.task_mut(id).unwrap();
        assert_eq!(task.title, "Отчёт");
        assert_eq!(task.due.unwrap().day, today().add(1));
        assert_eq!(task.due.unwrap().minute, Some(570));
        assert!(task.pc_reminder("me"));
        task.done = true;
        assert!(!task.pc_reminder("me"));
        task.done = false;
        task.assignees.push("other".into());
        assert!(!task.pc_reminder("me"));
        task.toggle_device("ondaero-phone");
        assert_eq!(task.tags, ["work", "ondaero-phone"]);
        task.toggle_device("ondaero-phone");
        assert_eq!(task.tags, ["work"]);
    }

    #[test]
    fn what_is_due_but_not_in_my_day_is_counted() {
        let mut board = Board::demo(today());
        for task in &mut board.tasks {
            task.due = None;
        }
        assert_eq!(board.due_unpicked(today()), (0, 0));
        let mut add = |ahead: i64, my_day| {
            let due = Due {
                day: today().add(ahead),
                minute: None,
            };
            board.add("Task", WORK, 0, Some(due), my_day).unwrap()
        };
        let late = add(-3, false);
        add(0, false);
        add(0, false);
        add(0, true);
        add(1, false);
        assert_eq!(board.due_unpicked(today()), (1, 2));
        board.task_mut(late).unwrap().done = true;
        assert_eq!(board.due_unpicked(today()), (0, 2));
    }

    #[test]
    fn a_list_is_narrowed_as_on_the_site() {
        let mut board = Board::demo(today());
        board.tasks.clear();
        let mut add = |day: bool| board.add("Task", WORK, 0, None, day).unwrap();
        let [day, plain, done, pinned] = [true, false, true, false].map(&mut add);
        board.task_mut(done).unwrap().done = true;
        board.task_mut(pinned).unwrap().pinned = true;
        let seen = |filter: Filter| -> Vec<u32> {
            let all = board.tasks.iter();
            all.filter(|t| passes(&filter, t, today()))
                .map(|t| t.id)
                .collect()
        };
        assert_eq!(seen(Filter::Today), [day, pinned]);
        assert_eq!(seen(Filter::NoDate), [day, plain, pinned]);
    }

    #[test]
    fn the_overdue_stand_apart_from_today_s() {
        let mut board = Board::demo(today());
        board.tasks.clear();
        let mut add = |ahead: Option<i64>| {
            let due = ahead.map(|n| Due {
                day: today().add(n),
                minute: Some(0),
            });
            board.add("Task", WORK, 0, due, false).unwrap()
        };
        let [late, done, now, next, later, never] =
            [Some(-1), Some(-2), Some(0), Some(1), Some(2), None].map(&mut add);
        board.task_mut(done).unwrap().done = true;
        let tasks: Vec<&Task> = board.tasks.iter().collect();
        assert_eq!(
            board.groups(&tasks, today()),
            // One due today is not late, even past its hour; one done late is nobody's trouble any more.
            [
                vec![late],
                vec![done, now],
                vec![next],
                vec![later],
                vec![never]
            ]
        );
    }

    #[test]
    fn a_due_date_in_words() {
        let mut board = Board::demo(today());
        // Thursday, December 17, 2026.
        let day = |y, m, d| Day::new(y, m, d).unwrap();
        for (typed, title, due) in [
            ("Отчёт на завтра", "Отчёт", Some((day(2026, 12, 18), None))),
            (
                "Созвон завтра в 10:00",
                "Созвон",
                Some((day(2026, 12, 18), Some(600))),
            ),
            (
                "Call tomorrow at 9:30",
                "Call",
                Some((day(2026, 12, 18), Some(570))),
            ),
            (
                "Стрижка послезавтра",
                "Стрижка",
                Some((day(2026, 12, 19), None)),
            ),
            (
                "Сдать отчёт в пятницу",
                "Сдать отчёт",
                Some((day(2026, 12, 18), None)),
            ),
            (
                "Сдать отчёт к четвергу в 18:00",
                "Сдать отчёт",
                Some((day(2026, 12, 24), Some(1080))),
            ),
            (
                "Встреча во вторник",
                "Встреча",
                Some((day(2026, 12, 22), None)),
            ),
            (
                "Send it by Monday",
                "Send it",
                Some((day(2026, 12, 21), None)),
            ),
            (
                "Стоматолог 5 января",
                "Стоматолог",
                Some((day(2027, 1, 5), None)),
            ),
            (
                "Оплатить до 20 декабря",
                "Оплатить",
                Some((day(2026, 12, 20), None)),
            ),
            (
                "Dentist January 5 at 11:15",
                "Dentist",
                Some((day(2027, 1, 5), Some(675))),
            ),
            (
                "Отпуск 1 июля 2028",
                "Отпуск",
                Some((day(2028, 7, 1), None)),
            ),
            // Names and other times are left alone.
            ("Скидки на Чёрная пятница", "Скидки на Чёрная пятница", None),
            ("Plan Black Friday", "Plan Black Friday", None),
            ("Отчёт за пятницу", "Отчёт за пятницу", None),
            ("Выписка с 5 января", "Выписка с 5 января", None),
            ("Tomorrow is Friday", "Tomorrow is Friday", None),
            ("Заметка 31 февраля", "Заметка 31 февраля", None),
            ("Release version 5", "Release version 5", None),
            ("в пятницу", "в пятницу", None),
            ("завтра в 10:00", "завтра в 10:00", None),
        ] {
            let id = board
                .quick_add(typed, WORK, 0, None, false, today())
                .unwrap();
            let task = board.task(id).unwrap();
            assert_eq!(task.title, title, "{typed}");
            assert_eq!(task.due.map(|d| (d.day, d.minute)), due, "{typed}");
        }
    }

    #[test]
    fn a_time_as_typed() {
        for (typed, minute) in [
            ("9", Some(540)),
            ("9:30", Some(570)),
            ("9.30", Some(570)),
            ("930", Some(570)),
            ("1430", Some(870)),
            (" 21:05 ", Some(1265)),
            ("9:30 pm", Some(1290)),
            ("12 am", Some(0)),
            ("12pm", Some(720)),
            ("24:00", None),
            ("9:3", None),
            ("9:75", None),
            ("13 pm", None),
            ("скоро", None),
            ("", None),
        ] {
            assert_eq!(time_said(typed), minute, "{typed}");
        }
        let grid = month_grid(Day::new(2027, 1, 20).unwrap(), 1);
        assert_eq!(grid[0], Day::new(2026, 12, 28).unwrap());
        assert_eq!(grid[4], Day::new(2027, 1, 1).unwrap());
    }

    #[test]
    fn a_task_needs_a_title_and_nothing_else() {
        let mut board = Board::demo(today());
        assert_eq!(board.add("   ", WORK, 0, None, false), None);
        let id = board
            .add("  Send the minutes ", WORK, 0, None, false)
            .unwrap();
        let task = board.task(id).unwrap();
        assert_eq!(task.title, "Send the minutes");
        assert_eq!((task.due, task.remind, task.my_day), (None, None, false));
    }

    #[test]
    fn due_and_reminder_are_kept_apart() {
        let mut board = Board::demo(today());
        let id = board.add("Book a table", WORK, 0, None, false).unwrap();
        let task = board.task_mut(id).unwrap();
        task.due = Some(Due {
            day: today().add(2),
            minute: None,
        });
        task.remind = Some(Remind {
            at: At::new(today(), 19, 0),
            repeat: Repeat::Never,
            before: None,
        });
        let task = board.task(id).unwrap();
        assert_eq!(task.due.unwrap().day, today().add(2));
        assert_eq!(task.remind.unwrap().at.day, today());
        // Turning the reminder off keeps the due date.
        board.task_mut(id).unwrap().remind = None;
        assert!(board.task(id).unwrap().due.is_some());
    }

    #[test]
    fn suggestions_are_offered_never_added() {
        let board = Board::demo(today());
        let in_my_day = board.tasks_in(View::MyDay, today()).len();
        let suggested = board.suggestions(today());
        assert!(!suggested.is_empty());
        assert!(suggested.iter().all(|t| !t.my_day && !t.done));
        assert_eq!(board.tasks_in(View::MyDay, today()).len(), in_my_day);
    }

    #[test]
    fn evening_and_morning_presets() {
        let morning = At::new(today(), 10, 0);
        assert_eq!(this_evening(morning), Some(At::new(today(), 19, 0)));
        assert_eq!(
            this_evening(At::new(today(), 20, 10)),
            Some(At::new(today(), 21, 0))
        );
        assert_eq!(this_evening(At::new(today(), 23, 20)), None);
        assert_eq!(
            tomorrow_morning(morning, 9 * 60),
            At::new(today().add(1), 9, 0)
        );
    }

    #[test]
    fn next_seven_days_take_the_overdue_into_today() {
        let board = Board::demo(today());
        let today_block = board.due_on(today(), today());
        assert!(today_block.iter().any(|t| t.due.unwrap().day < today()));
        assert!(
            board
                .due_on(today().add(1), today())
                .iter()
                .all(|t| t.due.unwrap().day == today().add(1))
        );
    }

    #[test]
    fn a_card_in_the_done_column_is_done_and_open_again_out_of_it() {
        let mut board = Board::demo(today());
        let list = board.add_list("Plan").unwrap();
        board
            .lists
            .iter_mut()
            .find(|l| l.id == list)
            .unwrap()
            .columns = ["To do", "Doing", " Готово "].map(Column::new).to_vec();
        let id = board.add("Buy a map", list, 0, None, false).unwrap();
        let now = |board: &Board| {
            let task = board.task(id).unwrap();
            (task.column, task.done)
        };
        assert_eq!(board.put_in_column(id, 1), None);
        assert_eq!(board.put_in_column(id, 2), Some(true));
        assert_eq!(now(&board), (2, true));
        // Opened again by hand where it is: left so.
        board.task_mut(id).unwrap().done = false;
        assert_eq!(board.put_in_column(id, 2), None);
        assert_eq!(now(&board), (2, false));
        assert_eq!(board.put_in_column(id, 1), None);
        assert!(board.shift(id, true));
        assert_eq!(now(&board), (2, true));
        assert_eq!(board.put_in_column(id, 0), Some(false));
        // Done among the unfinished: a move between those leaves it done.
        board.task_mut(id).unwrap().done = true;
        assert_eq!(board.put_in_column(id, 1), None);
        assert_eq!(now(&board), (1, true));
    }

    #[test]
    fn cards_move_between_columns_within_the_board() {
        let mut board = Board::demo(today());
        let id = board.add("Buy a map", 11, 0, None, false).unwrap();
        assert!(!board.shift(id, false));
        assert!(board.shift(id, true));
        assert!(board.shift(id, true));
        assert!(!board.shift(id, true));
        assert_eq!(board.task(id).unwrap().column, 2);
        assert!(board.move_to(id, WORK));
        assert_eq!(
            (board.task(id).unwrap().list, board.task(id).unwrap().column),
            (WORK, 0)
        );
    }

    #[test]
    fn search_takes_words_in_any_order() {
        let mut board = local_board();
        let list = board.first_list().unwrap();
        let id = board
            .add("Купить зелёный чай", list, 0, None, false)
            .unwrap();
        board.task_mut(id).unwrap().tags = vec!["дом".into()];
        let found = |query: &str| board.search(query).iter().any(|t| t.id == id);
        assert!(found("ЧАЙ зеленый"));
        assert!(found("#дом чай"));
        assert!(!found("#чай"));
        assert!(!found("чай кофе"));
        assert!(!found("#"));
    }

    #[test]
    fn search_reads_titles_notes_subtasks_and_tags() {
        let board = Board::demo(today());
        assert!(!board.search("DECK").is_empty());
        assert!(!board.search("summary slide").is_empty());
        assert!(!board.search("travel").is_empty());
        assert!(board.search("  ").is_empty());
        assert!(board.search("nothing like this").is_empty());
    }

    #[test]
    fn dates_in_words() {
        let t = today();
        assert_eq!(day_words(t, t, Lang::En), "Today");
        assert_eq!(day_words(t.add(1), t, Lang::Ru), "Завтра");
        assert_eq!(day_words(t.add(2), t, Lang::En), "Sat, Dec 19");
        assert_eq!(day_words(t.add(2), t, Lang::Ru), "сб, 19 декабря");
        assert_eq!(day_words(t.add(20), t, Lang::En), "Wed, Jan 6 2027");
        assert_eq!(time_words(19 * 60, true), "7:00 PM");
        assert_eq!(time_words(0, true), "12:00 AM");
        assert_eq!(time_words(9 * 60 + 5, false), "09:05");
        assert_eq!(
            exact(At::new(t.add(1), 9, 0), Lang::En, true),
            "Fri, Dec 18, 2026 at 9:00 AM"
        );
        assert_eq!(
            exact(At::new(t.add(1), 9, 0), Lang::Ru, false),
            "пт, 18 декабря 2026 в 09:00"
        );
        assert_eq!(long_date(t, Lang::En), "Thursday, December 17");
        assert_eq!(long_date(t, Lang::Ru), "четверг, 17 декабря");
    }

    #[test]
    fn weeks_start_where_asked() {
        let t = today();
        assert_eq!(week_of(t, 1), Day::new(2026, 12, 14).unwrap());
        assert_eq!(week_of(t, 0), Day::new(2026, 12, 13).unwrap());
        assert_eq!(next_weekday(t, 1), Day::new(2026, 12, 21).unwrap());
    }

    #[test]
    fn a_new_list_goes_after_my_lists_and_starts_empty() {
        let mut board = Board::demo(today());
        assert_eq!(board.add_list(" "), None);
        let id = board.add_list("Gifts").unwrap();
        let at = board.lists.iter().position(|l| l.id == id).unwrap();
        assert_eq!(board.lists[at - 1].id, SHOPPING);
        assert!(board.tasks_in(View::List(id), today()).is_empty());
    }

    // The hub

    fn clock() -> Clock<'static> {
        // The wall clock here is UTC in the tests: a moment's minutes, as they are.
        Clock {
            at_of: &|ms| {
                let (day, hour, minute, ..) = crate::calendar::civil(ms);
                Some(At::new(day, hour, minute))
            },
            ms_of: &|at| {
                Some(crate::calendar::wall(
                    at.day,
                    at.minute / 60,
                    at.minute % 60,
                    0,
                    0,
                ))
            },
            today: today(),
        }
    }

    fn welcome() -> Value {
        json!({
            "t": "welcome",
            "me": {"person_id": "p1", "name": "Den"},
            "spaces": [{"id": "s1", "name": "Personal", "role": "owner"},
                       {"id": "s2", "name": "Office", "role": "editor"},
                       {"id": "s3", "name": "Family", "role": "viewer"}],
            "members": [{"space_id": "s1", "person_id": "p1", "name": "Den", "role": "owner"},
                        {"space_id": "s2", "person_id": "p1", "name": "Den", "role": "editor"},
                        {"space_id": "s2", "person_id": "p2", "name": "Anna", "role": "owner"},
                        {"space_id": "s3", "person_id": "p2", "name": "Anna", "role": "owner"},
                        {"space_id": "s3", "person_id": "p1", "name": "Den", "role": "viewer"}],
            "lists": [{"id": "l1", "space_id": "s1", "name": "Tasks", "default": true},
                      {"id": "l2", "space_id": "s2", "name": "Office", "default": false},
                      {"id": "l3", "space_id": "s3", "name": "Groceries", "default": false}],
            "tasks": [
                {"id": "t1", "title": "Report", "done": false, "list_id": "l2", "note": "Q4",
                 "due_date": today().key(), "due_time": "10:30", "plan_day": today().key(),
                 "remind_at_ms": crate::calendar::wall(today().add(1), 9, 0, 0, 0), "remind_repeat": "weekly",
                 "pinned": true, "tags": ["work"], "assignee_ids": ["p2"],
                 "subtasks": [{"id": "b", "title": "Second", "done": false, "position": 1},
                              {"id": "a", "title": "First", "done": true, "position": 0}],
                 "attachments": [{"id": "f1", "name": "plan.pdf", "size": 2048, "mime": "application/pdf", "by": "p2"}],
                 "updated_ms": 5, "version": 3},
                {"id": "t2", "title": "Milk", "done": false, "list_id": "l3", "updated_ms": 5}
            ]
        })
    }

    #[test]
    fn list_layouts_survive_reconnect_and_viewers_only_change_their_own_view() {
        let mut board = Board::empty();
        let mut welcome = team_welcome();
        welcome["team_capabilities"]["list_layouts"] = json!(true);
        welcome["layouts"] = json!({"l1":"board","l3":"list"});
        board.hub_welcome(&welcome, &clock());
        let personal = board.lists.iter().find(|l| l.hub == "l1").unwrap().id;
        let viewer = board.lists.iter().find(|l| l.hub == "l3").unwrap().id;
        assert_eq!(board.layouts[&personal], BoardLook::Columns);
        assert_eq!(board.layouts[&viewer], BoardLook::Rows);
        board.hub_gone();
        board.choose_layout(viewer, BoardLook::Columns);
        board.hub_welcome(&welcome, &clock());
        let sent = board.changes(12, &clock(), &mut || "request".into());
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["op"], "layout_set");
        assert_eq!(sent[0]["list_id"], "l3");
        assert_eq!(sent[0]["layout"], "board");
        // Not answered before the line dropped: told again.
        board.hub_gone();
        board.hub_welcome(&welcome, &clock());
        assert_eq!(board.layouts[&viewer], BoardLook::Columns);
        let sent = board.changes(13, &clock(), &mut || "again".into());
        assert_eq!(sent[0]["layout"], "board");
        board.layout_changed("l1", &json!("list"));
        assert_eq!(board.layouts[&personal], BoardLook::Rows);
        assert_eq!(board.layouts[&viewer], BoardLook::Columns);
    }

    #[test]
    fn what_was_typed_and_files_on_their_way_outlive_the_app() {
        use crate::drafts::{Drafts, Place};
        let mut board = Board::empty();
        board.hub_welcome(&team_welcome(), &clock());
        let list = board.list_by_hub("l1").unwrap();
        let hub = text(&team_welcome()["tasks"][0], "id");
        let task = board.task_by_hub(&hub).unwrap();
        let place = |what: &str, list, task| Place {
            what: what.into(),
            list,
            task,
        };
        let at = [
            place("new", Some(list), None),
            place("step", None, Some(task)),
            place("new MyDay", None, None),
        ];
        for at in &at {
            board.quick_drafts.insert(at.clone(), at.what.clone());
        }
        board.comment_drafts.insert(task, "Not sent".into());
        for name in ["going.txt", "waits.txt"] {
            board.uploads.add(hub.clone(), name.into(), false, 7);
        }
        board.send_files();
        let kept = serde_json::to_string(&board.drafts()).unwrap();
        let kept: Drafts = serde_json::from_str(&kept).unwrap();

        // The next run, before the hub is there: kept as it was. Then each in its place, and the files go.
        let mut next = Board::empty();
        next.fresh();
        next.take_drafts(kept.clone());
        assert_eq!(next.quick_drafts.len(), 1);
        assert_eq!(next.drafts().words.len(), 4);
        next.hub_welcome(&team_welcome(), &clock());
        let (list, task) = (next.list_by_hub("l1"), next.task_by_hub(&hub));
        assert_eq!(next.quick_drafts[&place("new", list, None)], "new");
        assert_eq!(next.quick_drafts[&place("step", None, task)], "step");
        assert_eq!(next.comment_drafts[&task.unwrap()], "Not sent");
        assert!(
            matches!(&next.asks[..], [Ask::Upload { path, .. }] if path.ends_with("going.txt"))
        );
        assert_eq!(next.drafts().words, kept.words);

        // The one that was going had got there: not sent twice.
        let mut next = Board::empty();
        next.take_drafts(kept.clone());
        let mut there = team_welcome();
        there["tasks"][0]["attachments"] = json!([{"id": "f9", "name": "going.txt", "size": 7}]);
        next.hub_welcome(&there, &clock());
        assert!(
            matches!(&next.asks[..], [Ask::Upload { path, .. }] if path.ends_with("waits.txt"))
        );
        assert_eq!(next.drafts().files.len(), 1);

        // Another person: none of it.
        let mut next = Board::empty();
        next.take_drafts(kept);
        let mut other = team_welcome();
        other["me"]["person_id"] = json!("p9");
        next.hub_welcome(&other, &clock());
        assert!(next.drafts().is_empty() && next.asks.is_empty());
        assert!(next.comment_drafts.is_empty() && next.quick_drafts.is_empty());
    }

    #[test]
    fn a_note_changed_here_and_elsewhere_while_apart_keeps_both() {
        let mut first = team_welcome();
        first["tasks"] = json!([{"id": "t", "list_id": "l1", "title": "T", "note": "one\ntwo", "updated_ms": 1}]);
        let mut board = Board::empty();
        board.hub_welcome(&first, &clock());
        board.hub_gone();
        let id = board.task_by_hub("t").unwrap();
        let task = board.task_mut(id).unwrap();
        task.note = "ONE\ntwo".into();
        task.title = "Mine".into();
        let kept = board.unsent(&clock());
        let mut then = first.clone();
        then["tasks"][0]["note"] = json!("one\ntwo\nthree");
        then["tasks"][0]["title"] = json!("Theirs");
        then["tasks"][0]["updated_ms"] = json!(5);
        // With the app closed between, or not.
        let mut again = Board::empty();
        again.keep_unsent(kept);
        for mut board in [board, again] {
            board.hub_welcome(&then, &clock());
            let id = board.task_by_hub("t").unwrap();
            let task = board.task(id).unwrap();
            assert_eq!(task.note, "ONE\ntwo\nthree");
            assert_eq!(task.title, "Mine");
            assert_eq!(
                std::mem::take(&mut board.met),
                [(id, Some("Theirs".into()))]
            );
            let sent = board.changes(9, &clock(), &mut String::new);
            assert_eq!(sent[0]["task"]["note"], "ONE\ntwo\nthree");
            // The same line changed by both: both stand.
            then["tasks"][0]["note"] = json!("1\ntwo");
            let mut other = Board::empty();
            other.hub_welcome(&first, &clock());
            other.hub_gone();
            let id = other.task_by_hub("t").unwrap();
            other.task_mut(id).unwrap().note = "ONE\ntwo".into();
            other.hub_welcome(&then, &clock());
            let note = &other.task(id).unwrap().note;
            assert!(note.contains("ONE") && note.contains("1"), "{note}");
            assert_eq!(other.met, [(id, None)]);
            then["tasks"][0]["note"] = json!("one\ntwo\nthree");
        }
    }

    #[test]
    fn a_change_the_hub_passed_over_for_another_is_told_again() {
        let mut first = team_welcome();
        first["tasks"] =
            json!([{"id": "t", "list_id": "l1", "title": "T", "note": "one", "updated_ms": 1}]);
        let begun = || {
            let mut board = Board::empty();
            board.hub_welcome(&first, &clock());
            let id = board.task_by_hub("t").unwrap();
            board.task_mut(id).unwrap().note = "mine".into();
            let sent = board.changes(100, &clock(), &mut String::new);
            assert_eq!(sent[0]["task"]["note"], "mine");
            // The name is not changed here: one given elsewhere at this moment stays.
            assert_eq!(sent[0]["task"]["title_kept"], true);
            (board, id)
        };
        let said = |note: &str, title: &str, at: i64| json!({"id": "t", "list_id": "l1", "title": title, "note": note, "updated_ms": at});
        // Renamed elsewhere a moment later, and that came first: the note was not taken.
        let (mut board, id) = begun();
        board.hub_task(&said("one", "Theirs", 105), &clock());
        let task = board.task(id).unwrap();
        assert_eq!(
            (task.note.as_str(), task.title.as_str()),
            ("mine", "Theirs")
        );
        let sent = board.changes(200, &clock(), &mut String::new);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["task"]["note"], "mine");
        assert_eq!(sent[0]["task"]["title"], "Theirs");
        // At the very same moment too; and again after one that was taken.
        let (mut board, id) = begun();
        board.hub_task(&said("mine", "T", 100), &clock());
        for (note, at) in [("second", 110), ("third", 120)] {
            board.task_mut(id).unwrap().note = note.into();
            assert_eq!(board.changes(at, &clock(), &mut String::new).len(), 1);
            let was = if at == 110 { "mine" } else { "second" };
            board.hub_task(&said(was, "Theirs", at), &clock());
            assert_eq!(board.task(id).unwrap().note, note);
            let again = board.changes(at + 5, &clock(), &mut String::new);
            assert_eq!(again[0]["task"]["note"], note);
            board.hub_task(&said(note, "Theirs", at + 5), &clock());
        }
        // The clock here behind the hub's: a change, and a delete, are still newer than what was heard.
        let (mut board, id) = begun();
        board.hub_task(&said("one", "Theirs", 500), &clock());
        let sent = board.changes(200, &clock(), &mut String::new);
        assert_eq!(sent[0]["task"]["updated_ms"], 501);
        board.hub_task(&said("mine", "Theirs", 501), &clock());
        board.tasks.retain(|t| t.id != id);
        let sent = board.changes(210, &clock(), &mut String::new);
        assert_eq!(
            (&sent[0]["op"], &sent[0]["updated_ms"]),
            (&json!("delete"), &json!(502))
        );
        // Taken, alone or with what was changed after it: nothing to tell.
        for (title, at) in [("T", 100), ("Theirs", 105)] {
            let (mut board, _) = begun();
            board.hub_task(&said("mine", title, at), &clock());
            assert!(board.changes(200, &clock(), &mut String::new).is_empty());
        }
        // Written over elsewhere after it: the last one stays.
        let (mut board, id) = begun();
        board.hub_task(&said("theirs", "T", 105), &clock());
        assert_eq!(board.task(id).unwrap().note, "theirs");
    }

    #[test]
    fn steps_and_tags_changed_here_and_elsewhere_while_apart_are_all_there() {
        let step =
            |id: &str, title: &str, done: bool| json!({"id": id, "title": title, "done": done});
        let mut first = team_welcome();
        first["tasks"] = json!([{"id": "t", "list_id": "l1", "title": "T", "updated_ms": 1, "tags": ["a", "b"],
            "subtasks": [step("1", "One", false), step("2", "Two", false), step("3", "Three", false)]}]);
        let mut board = Board::empty();
        board.hub_welcome(&first, &clock());
        board.hub_gone();
        let id = board.task_by_hub("t").unwrap();
        let task = board.task_mut(id).unwrap();
        task.tags = vec!["b".into(), "mine".into()];
        task.subtasks[0].done = true;
        task.subtasks.remove(2);
        let mut added = task.subtasks[0].clone();
        added.id = "4".into();
        added.title = "Mine".into();
        added.done = false;
        task.subtasks.push(added);
        let mut then = first.clone();
        then["tasks"][0]["updated_ms"] = json!(5);
        then["tasks"][0]["tags"] = json!(["a", "b", "theirs"]);
        then["tasks"][0]["subtasks"] = json!([
            step("1", "One more", false),
            step("3", "Three", true),
            step("5", "Theirs", false)
        ]);
        board.hub_welcome(&then, &clock());
        let task = board.task(id).unwrap();
        assert_eq!(task.tags, ["b", "mine", "theirs"]);
        let steps: Vec<_> = task
            .subtasks
            .iter()
            .map(|step| (step.id.as_str(), step.title.as_str(), step.done))
            .collect();
        assert_eq!(
            steps,
            [
                ("1", "One more", true),
                ("4", "Mine", false),
                ("5", "Theirs", false)
            ]
        );
        // Told, and taken: nothing more to say.
        let sent = board.changes(9, &clock(), &mut String::new);
        assert_eq!(sent[0]["task"]["tags"], json!(["b", "mine", "theirs"]));
        assert!(board.changes(10, &clock(), &mut String::new).is_empty());
    }

    #[test]
    fn a_change_the_hub_did_not_take_is_known() {
        let mut board = Board::empty();
        board.hub_welcome(&team_welcome(), &clock());
        let list = board.list_by_hub("l1").unwrap();
        board.hub_task(
            &json!({"id": "t", "list_id": "l1", "title": "Was", "updated_ms": 1}),
            &clock(),
        );
        let id = board.task_by_hub("t").unwrap();
        board.task_mut(id).unwrap().title = "Now".into();
        assert_eq!(board.changes(100, &clock(), &mut String::new).len(), 1);
        assert_eq!(board.next_unheard(100), Some(100 + ANSWER_MS));
        assert!(!board.unheard(id, 99 + ANSWER_MS) && board.unheard(id, 100 + ANSWER_MS));
        // Sent again, and not taken again.
        board.send_again(id);
        let now = 200 + ANSWER_MS;
        assert_eq!(board.changes(now, &clock(), &mut String::new).len(), 1);
        assert!(!board.unheard(id, now));
        assert!(board.unheard(id, now + ANSWER_MS));
        // As it is there: nothing more to send, and nothing said.
        board.as_at_hub(id, &clock());
        assert_eq!(board.task(id).unwrap().title, "Was");
        assert!(
            board
                .changes(now + 1, &clock(), &mut String::new)
                .is_empty()
        );
        assert!(!board.unheard(id, i64::MAX / 2));
        // One the hub took is heard of.
        board.task_mut(id).unwrap().title = "Then".into();
        board.changes(now + 2, &clock(), &mut String::new);
        board.hub_task(
            &json!({"id": "t", "list_id": "l1", "title": "Then", "updated_ms": now + 2}),
            &clock(),
        );
        assert_eq!(board.next_unheard(now + 2), None);
        // A new one it did not take has nothing to go back to.
        let new = board.add("New", list, 0, None, false).unwrap();
        board.changes(now + 3, &clock(), &mut || "n".into());
        assert!(board.unheard(new, now + 3 + ANSWER_MS) && !board.at_hub(new));
        board.hub_gone();
        assert!(!board.unheard(new, i64::MAX / 2));
    }

    #[test]
    fn the_own_menu_orders_spaces_and_waits_for_the_hub() {
        let mut board = Board::empty();
        let mut welcome = team_welcome();
        board.hub_welcome(&welcome, &clock());
        assert_eq!(board.menu, None);
        welcome["team_capabilities"]["navigation"] = json!(true);
        for id in ["x", "y"] {
            let space = json!({"id": id, "name": id, "role": "viewer"});
            welcome["spaces"].as_array_mut().unwrap().push(space);
        }
        welcome["navigation"] = json!({"spaces": ["y"], "pinned_spaces": [], "pinned_lists": ["l3", "gone"],
                                       "remember_open": false});
        board.hub_welcome(&welcome, &clock());
        let ids =
            |b: &Board| -> Vec<String> { b.shared_spaces().iter().map(|s| s.id.clone()).collect() };
        assert_eq!(ids(&board)[0], "y");
        // A list the person no longer has is not shown among the pinned.
        assert_eq!(board.pinned_lists().len(), 1);
        // Changed with the hub out of reach: here at once, and told as it is back, over what it says.
        board.hub_gone();
        board.pin_space("x");
        assert_eq!(ids(&board)[..2], ["x", "y"]);
        board.hub_welcome(&welcome, &clock());
        assert_eq!(ids(&board)[..2], ["x", "y"]);
        let sent = board.changes(12, &clock(), &mut || "request".into());
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["op"], "navigation_set");
        assert_eq!(sent[0]["navigation"], json!({"pinned_spaces": ["x"]}));
        assert!(board.changes(13, &clock(), &mut || "r".into()).is_empty());
        // The line dropped before the hub answered: told again. Answered, no more.
        for again in [true, false] {
            board.hub_gone();
            board.hub_welcome(&welcome, &clock());
            let sent = board.changes(14, &clock(), &mut || "again".into());
            assert_eq!(sent.len(), usize::from(again));
            board.private_plan_reply(
                &json!({"t": "team_result", "op": "navigation_set", "request_id": "again", "ok": true}),
                today(),
            );
            welcome["navigation"]["pinned_spaces"] = json!(["x"]);
        }
        // Another device's change.
        board.menu_changed(&json!({"spaces": [], "pinned_spaces": ["y", "x"], "pinned_lists": []}));
        assert_eq!(ids(&board)[..2], ["y", "x"]);
        board.move_space("x", true);
        assert_eq!(ids(&board)[..2], ["x", "y"]);
        board.pin_space("x");
        assert_eq!(ids(&board)[0], "y");
    }

    #[test]
    fn what_is_hidden_is_kept_over_a_lost_line_and_a_restart() {
        use crate::visibility::Kind as What;
        let mut board = Board::empty();
        let mut welcome = team_welcome();
        // An older hub: nothing is offered, nothing is sent.
        board.hub_welcome(&welcome, &clock());
        assert!(board.seen.is_none());
        board.turn_seen(What::List, "l2", Switch::Hidden, true);
        assert!(board.changes(1, &clock(), &mut fresh_ids()).is_empty());
        welcome["team_capabilities"]["visibility"] = json!(true);
        welcome["visibility"] = json!({"spaces": {}, "lists": {}});
        board.hub_welcome(&welcome, &clock());
        let list = list_of(&board, "l2");
        let hidden = |b: &Board| b.list_hidden(b.list(list_of(b, "l2")).unwrap());
        assert!(board.in_all(list) && !hidden(&board));
        // Turned with the line down, closed, started again: still so, and told once the hub is back.
        board.hub_gone();
        board.turn_seen(What::List, "l2", Switch::Hidden, true);
        assert!(hidden(&board) && !board.in_all(list));
        let kept = serde_json::to_string(&board.unsent(&clock()).unwrap()).unwrap();
        let mut board = Board::empty();
        board.keep_unsent(Some(serde_json::from_str(&kept).unwrap()));
        board.hub_welcome(&welcome, &clock());
        assert!(hidden(&board));
        let sent = board.changes(2, &clock(), &mut || "one".into());
        assert_eq!(
            sent,
            [
                json!({"t": "team", "op": "visibility_set", "request_id": "one",
                    "kind": "list", "id": "l2", "hidden": true})
            ]
        );
        assert!(board.changes(3, &clock(), &mut fresh_ids()).is_empty());
        // Not answered before the line dropped: told again.
        board.hub_gone();
        board.hub_welcome(&welcome, &clock());
        assert!(hidden(&board));
        let sent = board.changes(4, &clock(), &mut || "two".into());
        assert_eq!(sent.len(), 1);
        let reply = |id: &str, ok: bool| json!({"t": "team_result", "op": "visibility_set", "request_id": id, "ok": ok});
        board.private_plan_reply(&reply("two", true), today());
        assert_eq!(board.unsent(&clock()), None);
        // The tasks themselves are all still here, and found.
        assert!(board.task_by_hub("t1").is_some());
        // Another device brings it back; then one the hub refuses is as it was.
        board.seen_changed(&json!({"kind": "list", "id": "l2", "hidden": false, "in_all": true}));
        assert!(!hidden(&board));
        board.turn_seen(What::List, "l2", Switch::InAll, false);
        assert!(!board.in_all(list_of(&board, "l2")));
        board.changes(5, &clock(), &mut || "three".into());
        board.private_plan_reply(&reply("three", false), today());
        assert!(board.in_all(list_of(&board, "l2")));
        // A whole space hidden is one thing to bring back, not each of its lists.
        let space = board.list(list_of(&board, "l2")).unwrap().space.clone();
        board.turn_seen(What::Space, &space, Switch::Hidden, true);
        let (spaces, lists) = board.hidden_ones();
        assert_eq!((spaces.len(), lists.len()), (1, 0));
    }

    /// A hub announcing every team feature.
    fn team_welcome() -> Value {
        let mut message = welcome();
        message["team_capabilities"] = json!({"team": true, "personal_plan": true, "invite_email": true, "assistant_chat": true});
        message
    }

    #[test]
    fn an_older_hub_keeps_the_shared_plan_day_and_no_team_features() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        assert_eq!(board.team, None);
        assert!(!board.teams() && !board.hub_chat() && !board.email_invites);
        let office = board.lists.iter().find(|l| l.hub == "l2").unwrap().id;
        assert!(board.add_team_list(office, "Sprint").is_none());
        let task = board.task_by_hub("t1").unwrap();
        assert!(board.task(task).unwrap().my_day);
        assert!(board.may_plan_my_day(task));
        assert!(board.changes(9, &clock(), &mut fresh_ids()).is_empty());
        board.task_mut(task).unwrap().my_day = false;
        let writes = board.changes(10, &clock(), &mut fresh_ids());
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0]["t"], "task");
        assert_eq!(writes[0]["task"]["plan_day"], Value::Null);
        let mut chat_off = team_welcome();
        chat_off["team_capabilities"]["assistant_chat"] = json!(false);
        board.hub_welcome(&chat_off, &clock());
        assert!(board.teams() && !board.hub_chat());
        board.hub_gone();
        assert_eq!(board.team, None);
    }

    #[test]
    fn another_time_zone_moves_no_reminder_of_the_hub() {
        let mut board = Board::empty();
        let mut came = welcome();
        // Seconds, which the planner does not show, are kept too.
        let ms = crate::calendar::wall(today(), 9, 30, 15, 0);
        came["tasks"][0]["remind_at_ms"] = json!(ms);
        let hub = text(&came["tasks"][0], "id");
        board.hub_welcome(&came, &clock());
        let id = board.task_by_hub(&hub).unwrap();
        let _ = board.changes(1, &clock(), &mut fresh_ids());
        let hour = 3_600_000;
        let plain = clock();
        let east = Clock {
            at_of: &|ms| (plain.at_of)(ms + 2 * hour),
            ms_of: &|at| (plain.ms_of)(at).map(|ms| ms - 2 * hour),
            today: today(),
        };
        assert!(board.changes(2, &east, &mut fresh_ids()).is_empty());
        assert_eq!(board.unsent(&east), None);
        // Shown by the clock here now.
        let at = board.task(id).unwrap().remind.unwrap().at;
        assert_eq!(at, At::new(today(), 11, 30));
        // Set anew here, it is told.
        board.task_mut(id).unwrap().remind.as_mut().unwrap().at = At::new(today(), 12, 0);
        let out = board.changes(3, &east, &mut fresh_ids());
        assert_eq!(
            out[0]["task"]["remind_at_ms"],
            crate::calendar::wall(today(), 10, 0, 0, 0)
        );
    }

    /// The task as the hub says it once it took `put`: what the put does not say is as it was (`had`).
    fn told_back(had: &Value, put: &Value) -> Value {
        let mut said = had.clone();
        for (key, value) in put.as_object().unwrap() {
            said[key] = value.clone();
        }
        said
    }

    fn fresh_ids() -> impl FnMut() -> String {
        let mut n = 0;
        move || {
            n += 1;
            format!("new{n}")
        }
    }

    #[test]
    fn a_new_team_list_uses_only_the_requested_writable_space() {
        let mut board = Board::empty();
        board.hub_welcome(&team_welcome(), &clock());
        let office = board.lists.iter().find(|l| l.hub == "l2").unwrap().id;
        let family = board.lists.iter().find(|l| l.hub == "l3").unwrap().id;
        assert!(board.add_team_list(family, "Denied").is_none());
        assert!(board.add_team_list(u32::MAX, "Unknown").is_none());
        assert!(board.add_team_list(office, " ").is_none());
        let id = board.add_team_list(office, "Sprint").unwrap();
        assert_eq!(board.list(id).unwrap().kind, Kind::Board);
        let writes = board.changes(10, &clock(), &mut fresh_ids());
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0]["list"]["space_id"], "s2");
        assert_eq!(writes[0]["list"]["name"], "Sprint");
        board.hub_gone();
        assert!(board.add_team_list(office, "Offline").is_none());
    }

    #[test]
    fn shared_my_day_uses_private_messages_never_a_shared_task_write() {
        let mut board = Board::empty();
        board.hub_welcome(&team_welcome(), &clock());
        let task = board.task_by_hub("t1").unwrap();
        assert!(!board.task(task).unwrap().my_day); // Legacy shared plan is not the user's plan.
        board.task_mut(task).unwrap().my_day = true;
        assert!(board.changes(10, &clock(), &mut fresh_ids()).is_empty());
        assert!(!board.may_plan_my_day(task));
        board.query_private_plans("read".to_string());
        assert_eq!(board.outbox[0]["op"], "plan_list");
        board.private_plan_reply(
            &json!({"t":"team_result","op":"plan_list","request_id":"wrong","ok":true,"result":[]}),
            today(),
        );
        assert!(!board.may_plan_my_day(task));
        board.private_plan_reply(
            &json!({"t":"team_result","op":"plan_list","request_id":"read","ok":true,"result":[]}),
            today(),
        );
        assert!(board.may_plan_my_day(task));
        board.task_mut(task).unwrap().my_day = true;
        let writes = board.changes(11, &clock(), &mut fresh_ids());
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0]["op"], "plan_set");
        assert_eq!(writes[0]["task_id"], "t1");
        assert_eq!(writes[0]["day"], today().key());
        assert!(!board.task(task).unwrap().my_day);
        board.private_plan_reply(
            &json!({"op":"plan_set","request_id":writes[0]["request_id"],"ok":true,
            "result":{"task_id":"t1","day":today().key()}}),
            today(),
        );
        assert!(board.task(task).unwrap().my_day);
        assert!(board.changes(12, &clock(), &mut fresh_ids()).is_empty());
        board.query_private_plans("reconnect".to_string());
        assert!(!board.task(task).unwrap().my_day);
    }

    #[test]
    fn moving_a_personal_task_into_a_team_does_not_publish_its_plan() {
        let mut board = Board::empty();
        board.hub_welcome(&team_welcome(), &clock());
        let personal = board.first_list().unwrap();
        let team = board.lists.iter().find(|l| l.hub == "l2").unwrap().id;
        assert!(board.changes(9, &clock(), &mut fresh_ids()).is_empty());
        let task = board.add("Private plan", personal, 0, None, true).unwrap();
        assert_eq!(
            board.changes(10, &clock(), &mut fresh_ids())[0]["task"]["plan_day"],
            today().key()
        );
        board.task_mut(task).unwrap().list = team;
        let moved = board.changes(11, &clock(), &mut fresh_ids());
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0]["task"]["list_id"], "l2");
        assert_eq!(moved[0]["task"]["plan_day"], Value::Null);
    }

    #[test]
    fn mail_invitations_require_an_explicit_connected_hub_capability() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        assert!(!board.email_invites);
        let mut ready = welcome();
        ready["team_capabilities"] = json!({"invite_email":true});
        board.hub_welcome(&ready, &clock());
        assert!(
            !board.email_invites,
            "mail invitations come with workspaces"
        );
        ready["team_capabilities"] = json!({"team":true,"invite_email":true});
        board.hub_welcome(&ready, &clock());
        assert!(board.email_invites);
        board.hub_gone();
        assert!(!board.email_invites);
        board.hub_welcome(&welcome(), &clock());
        assert!(!board.email_invites);
    }

    #[test]
    fn the_hub_s_tasks_come_in_whole() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        assert_eq!(board.me, ("p1".to_owned(), "Den".to_owned()));
        let tasks = board.lists.iter().find(|l| l.hub == "l1").unwrap();
        assert_eq!(tasks.kind, Kind::Personal);
        let office = board.lists.iter().find(|l| l.hub == "l2").unwrap();
        assert_eq!(office.kind, Kind::Board);
        assert_eq!(board.shared_spaces().len(), 2);
        let t = board.task(board.task_by_hub("t1").unwrap()).unwrap();
        assert_eq!(
            t.due,
            Some(Due {
                day: today(),
                minute: Some(10 * 60 + 30)
            })
        );
        assert!(t.my_day && t.pinned);
        assert_eq!(
            t.remind,
            Some(Remind {
                at: At::new(today().add(1), 9, 0),
                repeat: Repeat::Weekly,
                before: None,
            })
        );
        assert_eq!(
            t.subtasks
                .iter()
                .map(|s| s.title.as_str())
                .collect::<Vec<_>>(),
            ["First", "Second"]
        );
        assert_eq!(t.attachments[0].name, "plan.pdf");
        assert_eq!(board.person_name("p2"), "Anna");
        assert_eq!(board.assignable(office.id).len(), 2);
        // Nothing to tell: all of it is the hub's.
        assert!(board.changes(10, &clock(), &mut fresh_ids()).is_empty());
    }

    #[test]
    fn what_changes_here_goes_to_the_hub_once() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        let id = board.task_by_hub("t1").unwrap();
        let task = board.task_mut(id).unwrap();
        task.title = "Report, final".to_owned();
        task.done = true;
        task.subtasks.push(Subtask {
            id: String::new(),
            title: "Third".to_owned(),
            done: false,
        });
        let out = board.changes(99, &clock(), &mut fresh_ids());
        assert_eq!(out.len(), 1);
        let put = &out[0]["task"];
        assert_eq!(
            (out[0]["t"].as_str(), out[0]["op"].as_str()),
            (Some("task"), Some("put"))
        );
        assert_eq!(put["title"], "Report, final");
        assert_eq!(
            (put["done_at_ms"].as_i64(), put["updated_ms"].as_i64()),
            (Some(99), Some(99))
        );
        assert_eq!(
            put["subtasks"][2],
            json!({"id": "new1", "title": "Third", "done": false, "position": 2})
        );
        // What was not changed is not told: someone else may have changed it.
        let mut keys: Vec<_> = put.as_object().unwrap().keys().collect();
        keys.sort();
        let told = [
            "done",
            "done_at_ms",
            "id",
            "seen_ms",
            "subtasks",
            "title",
            "updated_ms",
        ];
        assert_eq!(keys, told);
        // Told once; the hub's echo changes nothing.
        assert!(board.changes(100, &clock(), &mut fresh_ids()).is_empty());
        let mut echo = told_back(&welcome()["tasks"][0], put);
        echo["version"] = json!(4);
        board.hub_task(&echo, &clock());
        assert!(board.changes(101, &clock(), &mut fresh_ids()).is_empty());
        // A new task gets an id of its own; a deleted one is told.
        let list = board.first_list().unwrap();
        assert_eq!(board.list(list).unwrap().hub, "l1");
        let new = board.add("Call Anna", list, 0, None, true).unwrap();
        board.delete(id);
        let out = board.changes(102, &clock(), &mut fresh_ids());
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["task"]["id"], "new1");
        assert_eq!(out[0]["task"]["plan_day"], today().key());
        assert_eq!(
            out[1],
            json!({"t": "task", "op": "delete", "id": "t1", "updated_ms": 102})
        );
        assert_eq!(board.task(new).unwrap().hub, "new1");
    }

    #[test]
    fn a_viewer_s_changes_are_undone() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        let milk = board.task_by_hub("t2").unwrap();
        assert!(!board.task_writable(milk));
        board.task_mut(milk).unwrap().title = "Oat milk".to_owned();
        let groceries = board.lists.iter().find(|l| l.hub == "l3").unwrap().id;
        assert_eq!(board.add("Bread", groceries, 0, None, false), None);
        assert!(board.changes(5, &clock(), &mut fresh_ids()).is_empty());
        assert_eq!(board.task(milk).unwrap().title, "Milk");
    }

    #[test]
    fn reconnect_after_revocation_never_replays_a_delete_or_a_private_note() {
        let mut board = Board::empty();
        let mut msg = team_welcome();
        board.hub_welcome(&msg, &clock());
        assert!(board.add_to_space("s2", "Draft").is_some());
        board.hub_gone();
        let id = board.task_by_hub("t1").unwrap();
        board.comments.insert(id, vec![]);
        board.private_plans.insert("t1".into(), today());
        board.task_mut(id).unwrap().note = "offline".into();
        for (key, field, gone) in [
            ("spaces", "id", "s2"),
            ("members", "space_id", "s2"),
            ("lists", "id", "l2"),
            ("tasks", "id", "t1"),
        ] {
            msg[key]
                .as_array_mut()
                .unwrap()
                .retain(|v| v[field] != gone);
        }
        board.hub_welcome(&msg, &clock());
        assert!(board.lists.iter().all(|l| l.space != "s2"));
        assert!(!board.comments.contains_key(&id));
        assert!(!board.private_plans.contains_key("t1"));
        assert!(board.task_by_hub("t1").is_none());
        assert!(board.task_by_hub("t2").is_some());
        assert!(board.changes(5, &clock(), &mut fresh_ids()).is_empty());
    }

    #[test]
    fn viewer_on_reconnect_cannot_replay_a_queued_deletion() {
        for release in [false, true] {
            let mut board = Board::empty();
            let mut msg = team_welcome();
            board.hub_welcome(&msg, &clock());
            board.hub_gone();
            let id = board.task_by_hub("t1").unwrap();
            let undo = board.delete_held(&[id]);
            if release {
                board.release(&[id]);
            }
            msg["spaces"][1]["role"] = json!("viewer");
            msg["members"][1]["role"] = json!("viewer");
            board.hub_welcome(&msg, &clock());
            assert!(board.task_by_hub("t1").is_some());
            assert_eq!(board.restore(undo), 0);
            assert!(board.changes(10, &clock(), &mut fresh_ids()).is_empty());
        }
    }

    #[test]
    fn a_member_may_leave_a_space_but_not_its_only_owner() {
        let mut board = Board::empty();
        board.hub_welcome(&team_welcome(), &clock());
        let own = board.own_space().unwrap();
        assert!(
            !board.may_leave(&own) && !board.may_leave(LOCAL_SPACE) && !board.may_leave("none")
        );
        board.hub_space(&json!({"id": "s9", "name": "Bakery", "role": "viewer"}));
        board.hub_space(&json!({"id": "board:l9", "name": "Menu", "role": "editor"}));
        assert!(board.may_leave("s9") && board.may_leave("board:l9"));
        let me = board.me.0.clone();
        board.hub_space(&json!({"id": "s9", "name": "Bakery", "role": "owner"}));
        board
            .hub_member(&json!({"space_id": "s9", "person_id": me, "name": "Me", "role": "owner"}));
        assert!(!board.may_leave("s9"));
        board.hub_member(
            &json!({"space_id": "s9", "person_id": "x", "name": "Eve", "role": "owner"}),
        );
        assert!(board.may_leave("s9"));
        board.hub_gone();
        assert!(!board.may_leave("board:l9"), "nobody to ask offline");
    }

    #[test]
    fn leaving_a_space_takes_its_lists_and_tasks() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        board.hub_member_gone("s3", "p2");
        assert!(board.task_by_hub("t2").is_some());
        board.hub_member_gone("s3", "p1");
        assert!(board.task_by_hub("t2").is_none());
        assert!(board.lists.iter().all(|l| l.hub != "l3"));
        assert_eq!(board.shared_spaces().len(), 1);
        assert!(board.changes(5, &clock(), &mut fresh_ids()).is_empty());
    }

    #[test]
    fn my_day_puts_what_matters_first_and_knows_what_is_blocked() {
        let mut b = Board::empty();
        for (id, name) in [(1, "low"), (2, "plain"), (3, "urgent"), (4, "pinned")] {
            let mut task = Task::new(id, name, 1);
            task.hub = name.into();
            task.my_day = true;
            task.pinned = name == "pinned";
            b.tasks.push(task);
        }
        let mark = |id: &str, priority: Value, blocked: bool| json!({"task_id": id, "agent": null, "until_ms": null, "priority": priority, "blocked": blocked});
        b.hub_holders(
            &json!({"task_work": [mark("low", json!("P3"), false), mark("urgent", json!("P0"), true)]}),
            0,
        );
        let names = |b: &Board, view| -> Vec<String> {
            let found = b.tasks_in(view, today());
            found.iter().map(|t| t.title.clone()).collect()
        };
        assert_eq!(names(&b, View::MyDay), ["pinned", "urgent", "plain", "low"]);
        assert_eq!(names(&b, View::All), ["pinned", "low", "plain", "urgent"]);
        assert_eq!(b.marks(b.task(3).unwrap()), (Some(0), true));
        b.hub_holder(&mark("urgent", Value::Null, false));
        assert_eq!(b.marks(b.task(3).unwrap()), (None, false));
        // Hot ones come before the rest, a pinned one still first; done ones are hot no more.
        b.hub_holder(&json!({"task_id": "low", "agent": null, "priority": "P3", "hot": true}));
        assert_eq!(names(&b, View::MyDay), ["pinned", "low", "plain", "urgent"]);
        assert_eq!(names(&b, View::All)[0], "pinned");
        b.tasks[0].done = true;
        assert!(!b.is_hot(b.task(1).unwrap()));
    }

    #[test]
    fn marks_said_here_wait_for_the_hub_and_outlive_a_lost_connection() {
        let mut welcome = welcome();
        welcome["team_capabilities"] = json!({"team": true, "hot_tasks": true});
        welcome["lists"] = json!([{"id": "b", "space_id": "s2", "name": "Site"}]);
        welcome["tasks"] =
            json!([{"id": "a", "list_id": "b", "title": "A", "created_ms": 1, "updated_ms": 1}]);
        welcome["task_work"] = json!([{"task_id": "a", "priority": "P3"}]);
        let connect = |board: &mut Board| {
            board.hub_welcome(&welcome, &clock());
            board.hub_holders(&welcome, 0);
        };
        let marks = |board: &Board| {
            let task = board.task(board.task_by_hub("a").unwrap()).unwrap();
            (board.marks(task).0, board.is_hot(task))
        };
        let sent = |board: &mut Board| -> Vec<Value> {
            board.changes(5, &clock(), &mut fresh_ids());
            let asks = std::mem::take(&mut board.asks).into_iter();
            asks.filter_map(|ask| match ask {
                Ask::Marks { change, .. } => Some(change),
                _ => None,
            })
            .collect()
        };
        let mut board = Board::empty();
        connect(&mut board);
        let a = board.task_by_hub("a").unwrap();
        assert!(!board.any_hot());
        let was = board.placed(a).unwrap();
        board.heat(a, true);
        board.prioritize(a, Some(0));
        let is = board.placed(a).unwrap();
        assert_eq!(marks(&board), (Some(0), true));
        assert!(board.any_hot() && board.tasks_in(View::Hot, today()).len() == 1);
        let hot = board.hot_work(today());
        assert_eq!((hot.len(), hot[0].task.as_str()), (1, "a"));
        let both = json!({"hot": true, "priority": "P0"});
        assert_eq!(sent(&mut board), std::slice::from_ref(&both));
        // One change of a task at a time; the hub not reached, it is kept for the next connection.
        board.prioritize(a, Some(1));
        assert!(sent(&mut board).is_empty());
        assert!(!board.marks_told("a", &both, 0, 5));
        assert!(sent(&mut board).is_empty());
        // The program started anew meanwhile.
        let kept = serde_json::to_string(&board.unsent(&clock()).unwrap()).unwrap();
        let mut again = Board::empty();
        again.keep_unsent(Some(serde_json::from_str(&kept).unwrap()));
        connect(&mut again);
        assert_eq!(marks(&again), (Some(1), true));
        let now = json!({"hot": true, "priority": "P1"});
        assert_eq!(sent(&mut again), std::slice::from_ref(&now));
        assert!(!again.marks_told("a", &now, 200, 5));
        assert_eq!(
            (marks(&again), again.unsent(&clock())),
            ((Some(1), true), None)
        );
        // Refused: as the hub has it.
        let a = again.task_by_hub("a").unwrap();
        again.prioritize(a, None);
        assert_eq!(sent(&mut again), [json!({"priority": null})]);
        assert!(again.marks_told("a", &json!({"priority": null}), 403, 5));
        assert_eq!(marks(&again), (Some(1), true));
        // Undo takes both back.
        connect(&mut board);
        assert!(board.move_back(&was, &is, "r".into()));
        assert!(!marks(&board).1);
        // A task made here is told of first.
        let list = board.list_by_hub("b").unwrap();
        let new = board.add("New", list, 0, None, false).unwrap();
        board.name_task(new, "n".into());
        board.heat(new, true);
        assert!(board.is_hot(board.task(new).unwrap()));
        let told = sent(&mut board);
        assert!(!told.contains(&json!({"hot": true})), "{told:?}");
        // An older hub knows no hot ones.
        board.keeps_hot(false);
        assert!(!board.may_heat(board.task(board.task_by_hub("a").unwrap()).unwrap()));
    }

    /// The hub is there and cannot take a mark just now: it goes again by itself, the task says so meanwhile, and
    /// can be put back as the hub has it.
    #[test]
    fn a_mark_the_hub_could_not_take_goes_again() {
        let mut welcome = welcome();
        welcome["task_work"] = json!([{"task_id": "t1", "priority": "P3"}]);
        let mut board = Board::empty();
        board.hub_welcome(&welcome, &clock());
        board.hub_holders(&welcome, 0);
        let id = board.task_by_hub("t1").unwrap();
        let sent = |board: &mut Board, now: i64| {
            board.changes(now, &clock(), &mut fresh_ids());
            let asks = std::mem::take(&mut board.asks).into_iter();
            asks.filter(|ask| matches!(ask, Ask::Marks { .. })).count()
        };
        let change = json!({"priority": "P0"});
        let is = |board: &Board| board.marks(board.task(id).unwrap()).0;
        assert_eq!(sent(&mut board, 100), 0);
        board.prioritize(id, Some(0));
        assert_eq!(sent(&mut board, 100), 1);
        let mut now = 100;
        for wait in [1, 2, 4, 8] {
            assert!(!board.marks_told("t1", &change, 503, now));
            let again = now + wait * MARKS_AGAIN_MS;
            assert_eq!(board.marks_again(), Some(again));
            assert_eq!(sent(&mut board, again - 1), 0);
            assert_eq!(sent(&mut board, again), 1);
            assert_eq!((board.marks_again(), is(&board)), (None, Some(0)));
            assert_eq!(board.unheard(id, again), again >= 100 + ANSWER_MS);
            now = again;
        }
        // Once more by hand, at once.
        assert!(!board.marks_told("t1", &change, 0, now));
        board.send_again(id);
        assert!(!board.unheard(id, now));
        assert_eq!(sent(&mut board, now), 1);
        assert!(!board.marks_told("t1", &change, 500, now));
        assert!(board.unheard(id, now + ANSWER_MS));
        board.as_at_hub(id, &clock());
        assert_eq!(is(&board), Some(3));
        assert!(!board.unheard(id, now + ANSWER_MS) && board.marks_again().is_none());
        assert_eq!(sent(&mut board, now + 1_000_000), 0);
        // Taken at last: nothing waits.
        board.prioritize(id, Some(0));
        assert_eq!(sent(&mut board, now), 1);
        assert!(!board.marks_told("t1", &change, 200, now));
        assert!(!board.marks_wait() && !board.unheard(id, i64::MAX / 2));
        assert_eq!(is(&board), Some(0));
    }

    #[test]
    fn the_agent_on_a_task_shows_until_it_lets_go_or_its_time_is_over() {
        let mut b = Board::empty();
        let mut task = Task::new(1, "Shared", 1);
        task.hub = "t1".into();
        b.hub_holders(&json!({}), 0);
        assert_eq!(b.holder(&task, 0), None);
        // The hub's clock is 500 ahead.
        let held =
            json!({"task_id": "t1", "agent": {"id": "a", "name": "Claude"}, "until_ms": 2500});
        b.hub_holders(&json!({"server_ms": 1500, "task_work": [held]}), 1000);
        assert_eq!(b.holder(&task, 1999).unwrap().name, "Claude");
        assert_eq!(b.holder(&task, 2000), None);
        assert_eq!(
            (b.next_release(1999), b.next_release(2000)),
            (Some(2000), None)
        );
        b.hub_holder(&json!({"task_id": "t1", "agent": {"name": "Codex"}, "until_ms": null}));
        assert_eq!(b.holder(&task, 9000).unwrap().until_ms, None);
        task.done = true;
        assert_eq!(b.holder(&task, 9000), None);
        task.done = false;
        b.hub_holder(&json!({"task_id": "t1", "agent": null, "until_ms": null}));
        assert_eq!(b.holder(&task, 9000), None);
    }

    #[test]
    fn agents_that_wait_for_a_person_are_listed_first() {
        let mut b = Board::empty();
        for (id, name) in [(1, "given"), (2, "worked"), (3, "waits"), (4, "over")] {
            let mut task = Task::new(id, name, 1);
            task.hub = name.into();
            b.tasks.push(task);
        }
        b.tasks.push(Task::new(5, "nobody's", 1));
        let held = |id: &str, until: Value, blocked: bool| json!({"task_id": id, "agent": {"name": "Claude"}, "until_ms": until, "blocked": blocked});
        b.hub_holders(
            &json!({"task_work": [held("given", Value::Null, false), held("worked", json!(900), false),
                held("waits", json!(900), true), held("over", json!(100), true)]}),
            0,
        );
        b.holder_offset_ms = 0;
        let names = |b: &Board| -> Vec<String> {
            let work = b.agents_at_work(500);
            work.into_iter().map(|one| one.title).collect()
        };
        assert_eq!(names(&b), ["waits", "worked", "given"]);
        b.tasks[2].done = true;
        assert_eq!(names(&b), ["worked", "given"]);
    }

    #[test]
    fn rows_are_grouped_by_column_person_and_priority() {
        let mut welcome = welcome();
        welcome["team_capabilities"] = json!({"team": true, "board_columns": true});
        welcome["lists"] = json!([{"id": "b", "space_id": "s2", "name": "Site",
            "columns": [{"id": "c1", "name": "To do"}, {"id": "c2", "name": "Done"}]}]);
        welcome["tasks"] = [
            ("a", "c2", json!(["p2", "p1"])),
            ("b", "c1", json!([])),
            ("c", "c1", json!(["p1", "p2"])),
            ("d", "c1", json!(["p1"])),
        ]
        .iter()
        .enumerate()
        .map(|(n, (id, column, people))| {
            json!({"id": id, "list_id": "b", "title": id, "column_id": column, "assignee_ids": people,
                "created_ms": n, "updated_ms": n, "due_date": null})
        })
        .collect();
        let mut board = Board::empty();
        board.hub_welcome(&welcome, &clock());
        board.marks_kept = true;
        board.mark_priority("d", Some(0));
        board.mark_priority("a", Some(3));
        let list = board.list_by_hub("b").unwrap();
        assert_eq!(
            board.groupings(list),
            [
                GroupBy::Due,
                GroupBy::Column,
                GroupBy::Person,
                GroupBy::Priority
            ]
        );
        assert_eq!(board.list_key(list), "b");
        let seen = |by| -> Vec<(usize, String, String)> {
            let tasks = board.tasks_in(View::List(list), today());
            (board.parts(&tasks, by).into_iter())
                .map(|part| {
                    let ids: Vec<&str> = part.tasks.iter().map(|t| t.hub.as_str()).collect();
                    (part.key.0, part.key.1.join("+"), ids.join(""))
                })
                .collect()
        };
        let group = |at: usize, names: &str, ids: &str| (at, names.to_owned(), ids.to_owned());
        assert_eq!(
            seen(GroupBy::Column),
            [group(0, "", "bcd"), group(1, "", "a")]
        );
        // Each task once; whose it is in whatever order is one group, nobody's the last.
        assert_eq!(
            seen(GroupBy::Person),
            [
                group(0, "Anna+Den", "ac"),
                group(0, "Den", "d"),
                group(1, "", "b")
            ]
        );
        assert_eq!(
            seen(GroupBy::Priority),
            [group(0, "", "d"), group(3, "", "a"), group(4, "", "bc")]
        );
        // A list of this computer's own has nothing else to be grouped by.
        let mut board = local_board();
        let own = board.add_list("Own").unwrap();
        assert_eq!(board.groupings(own), [GroupBy::Due]);
    }

    #[test]
    fn a_comment_is_told_of_once_and_only_on_what_is_mine() {
        let mut board = Board::empty();
        let mut hello = welcome();
        let me = hello["me"]["person_id"].as_str().unwrap().to_owned();
        hello["tasks"][0]["assignee_ids"] = json!([me]);
        board.hub_welcome(&hello, &clock());
        let task = hello["tasks"][0]["id"].clone();
        let said = |id: &str, by: &str, changed: i64| {
            json!({"id": id, "task_id": task, "text": "Hi", "by": by, "by_name": "Bob",
                   "created_ms": 10, "updated_ms": changed})
        };
        let first = said("c1", "bob", 10);
        let title = hello["tasks"][0]["title"].as_str().unwrap();
        assert_eq!(board.comment_news(&first).unwrap().0, title);
        board.hub_comment(&first);
        assert!(board.comment_news(&first).is_none());
        assert!(board.comment_news(&said("c2", "bob", 11)).is_none());
        assert!(board.comment_news(&said("c3", &me, 10)).is_none());
        // Nobody's: told only once this person wrote there.
        let id = board.task_by_hub(task.as_str().unwrap()).unwrap();
        board.task_mut(id).unwrap().assignees.clear();
        assert!(board.comment_news(&said("c4", "bob", 10)).is_none());
        board.hub_comment(&said("c3", &me, 10));
        assert!(board.comment_news(&said("c4", "bob", 10)).is_some());
        board.task_mut(id).unwrap().done = true;
        assert!(board.comment_news(&said("c5", "bob", 10)).is_none());
    }

    #[test]
    fn an_order_made_by_hand_goes_to_the_hub_and_survives_its_answer() {
        let mut welcome = welcome();
        welcome["team_capabilities"] =
            json!({"team": true, "task_order": true, "navigation": true, "board_columns": true});
        welcome["order"] = json!({"sorts": {"l1": "manual"}, "day_ranks": {}});
        welcome["tasks"] = (1..=3)
            .map(|n| {
                json!({"id": format!("o{n}"), "list_id": "l1", "title": format!("T{n}"),
                "created_ms": n, "updated_ms": n, "rank": null, "due_date": null})
            })
            .collect();
        let mut board = Board::empty();
        board.hub_welcome(&welcome, &clock());
        let list = board.list_by_hub("l1").unwrap();
        let view = View::List(list);
        let seen = |b: &Board| -> Vec<String> {
            b.tasks_in(view, today())
                .iter()
                .map(|t| t.title.clone())
                .collect()
        };
        assert!(board.by_hand(view) && board.may_order(view));
        assert_eq!(seen(&board), ["T1", "T2", "T3"]);
        assert!(board.changes(100, &clock(), &mut fresh_ids()).is_empty());
        let id = |b: &Board, n: usize| b.task_by_hub(&format!("o{n}")).unwrap();
        let (a, b, c) = (id(&board, 1), id(&board, 2), id(&board, 3));
        assert!(board.put_between(c, view, (Some(a), Some(b)), 100, "r".into()));
        assert_eq!(seen(&board), ["T1", "T3", "T2"]);
        // Only the moved one is told, once.
        let out = board.changes(101, &clock(), &mut fresh_ids());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["task"]["id"], "o3");
        let mut said = told_back(&welcome["tasks"][2], &out[0]["task"]);
        board.hub_task(&said, &clock());
        assert_eq!(seen(&board), ["T1", "T3", "T2"]);
        assert!(board.changes(102, &clock(), &mut fresh_ids()).is_empty());
        // What does not say a place leaves it.
        said.as_object_mut().unwrap().remove("rank");
        said["updated_ms"] = json!(103);
        board.hub_task(&said, &clock());
        assert_eq!(seen(&board), ["T1", "T3", "T2"]);
        // Sorted by itself again, here and as another device says.
        board.set_sort(view, Sort::Due, "s".into());
        assert_eq!(board.outbox.pop().unwrap()["sort"], "auto");
        assert!(!board.by_hand(view));
        // By priority, without one last; refused, it is as it was.
        for (task, n) in [("o3", 0), ("o1", 3)] {
            board.marks.insert(task.into(), (Some(n), false));
        }
        board.set_sort(view, Sort::Priority, "p".into());
        assert_eq!(board.outbox.pop().unwrap()["sort"], "priority");
        assert_eq!(seen(&board), ["T3", "T1", "T2"]);
        board.marks.insert("o2".into(), (Some(0), false));
        assert_eq!(seen(&board)[2], "T1");
        let refused = json!({"t": "team_result", "op": "sort_set", "request_id": "p", "ok": false});
        board.private_plan_reply(&refused, clock().today);
        assert_eq!(board.sort_of(view), Sort::Due);
        board.order_changed(&json!({"view": "l1", "sort": "priority"}));
        assert_eq!(board.sort_of(view), Sort::Priority);
        board.order_changed(&json!({"view": "l1", "sort": "manual"}));
        assert!(board.by_hand(view));
        // My day's order is the person's own: the task is not written.
        assert!(board.put_between(a, View::MyDay, (Some(b), None), 104, "d".into()));
        assert_eq!(board.outbox.pop().unwrap()["op"], "day_rank_set");
        assert!(board.changes(105, &clock(), &mut fresh_ids()).is_empty());
        // The hub says no: the order is as it was; an answer to what was changed again since changes nothing.
        let no = |id: &str, op: &str| json!({"t": "team_result", "op": op, "request_id": id, "ok": false});
        let day = clock().today;
        assert!(board.put_between(a, View::MyDay, (Some(c), None), 105, "e".into()));
        let newer = board.day_ranks["o1"].clone();
        board.private_plan_reply(&no("d", "day_rank_set"), day);
        assert_eq!(board.day_ranks["o1"], newer);
        board.private_plan_reply(&no("e", "day_rank_set"), day);
        assert!(!board.day_ranks.contains_key("o1"));
        board.set_sort(view, Sort::Due, "f".into());
        board.private_plan_reply(&no("f", "sort_set"), day);
        assert!(board.by_hand(view));
        board.outbox.clear();
        // A move undone: what it changed goes back, what another changed since stays.
        let was = board.placed(a).unwrap();
        assert!(board.put_between(a, view, (None, Some(c)), 106, "g".into()));
        board.task_mut(a).unwrap().due = Some(Due { day, minute: None });
        let is = board.placed(a).unwrap();
        board.task_mut(a).unwrap().due = None;
        assert!(board.move_back(&was, &is, "h".into()));
        assert_eq!(board.placed(a).unwrap(), was);
        assert!(board.outbox.is_empty());
        // An older hub: no order, no change.
        board.last_team = None;
        assert!(
            !board.by_hand(view) && !board.put_between(a, view, (Some(b), None), 1, "x".into())
        );
    }

    #[test]
    fn pasted_lines_become_steps() {
        let lines: Vec<String> =
            step_lines("- Milk\n\n\u{2022} Bread\r\n[ ] Eggs\n2. Salt\n3.5 kg flour\n  ").collect();
        assert_eq!(lines, ["Milk", "Bread", "Eggs", "Salt", "3.5 kg flour"]);
    }

    #[test]
    fn a_dragged_space_and_step_land_where_they_are_dropped() {
        let mut welcome = welcome();
        welcome["team_capabilities"] = json!({"navigation": true});
        welcome["spaces"] = ["h", "a", "b", "c"]
            .iter()
            .map(|id| json!({"id": id, "name": id, "role": "owner"}))
            .collect();
        welcome["lists"] = json!([{"id": "l1", "space_id": "h", "name": "T", "default": true}]);
        welcome["tasks"] = json!([{"id": "t", "list_id": "l1", "title": "T", "subtasks": [
            {"id": "1", "title": "1"}, {"id": "2", "title": "2"}, {"id": "3", "title": "3"}]}]);
        welcome["navigation"] = json!({"spaces": [], "pinned_spaces": ["c"], "pinned_lists": []});
        let mut board = Board::empty();
        board.hub_welcome(&welcome, &clock());
        let names =
            |b: &Board| -> String { b.shared_spaces().iter().map(|s| s.id.as_str()).collect() };
        assert_eq!(names(&board), "cab");
        board.place_space("a", 2);
        assert_eq!(
            (names(&board).as_str(), board.space_pinned("a")),
            ("cba", false)
        );
        board.place_space("a", 0);
        assert_eq!(
            (names(&board).as_str(), board.space_pinned("a")),
            ("acb", true)
        );
        board.place_space("a", 2);
        assert_eq!(
            (names(&board).as_str(), board.space_pinned("a")),
            ("cba", false)
        );
        let id = board.task_by_hub("t").unwrap();
        assert!(board.move_step(id, 0, 2) && !board.move_step(id, 1, 1));
        let steps: Vec<&str> = board
            .task(id)
            .unwrap()
            .subtasks
            .iter()
            .map(|s| s.title.as_str())
            .collect();
        assert_eq!(steps, ["2", "3", "1"]);
        board.hub_list(&json!({"id": "l3", "space_id": "a", "name": "C", "position": 2}));
        board.hub_list(&json!({"id": "l2", "space_id": "a", "name": "B", "position": 1}));
        let of = |b: &Board| -> Vec<String> {
            b.lists
                .iter()
                .filter(|l| l.space == "a")
                .map(|l| l.hub.clone())
                .collect()
        };
        assert_eq!(of(&board), ["l2", "l3"]);
        let moved = board.list_by_hub("l3").unwrap();
        assert!(board.place_list(moved, 0) && of(&board) == ["l3", "l2"]);
        let out = board.changes(9, &clock(), &mut fresh_ids());
        let sent: Vec<_> = out
            .iter()
            .filter(|m| m["t"] == "list")
            .map(|m| m["list"]["position"].clone())
            .collect();
        // The other one is where it was.
        assert_eq!(sent, [0]);
        assert_eq!(board.add_steps(id, "- 4\n- 5"), 2);
        assert_eq!(board.task(id).unwrap().subtasks.len(), 5);
    }

    #[test]
    fn comments_come_and_go() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        let id = board.task_by_hub("t1").unwrap();
        board.hub_comments(
            "t1",
            &json!([{"id": "c1", "task_id": "t1", "text": "Ready?", "by": "p2",
            "by_name": "Anna", "created_ms": 1, "updated_ms": 1}]),
        );
        let sent = board.comment(id, "  Almost  ", 7, "c2".to_owned()).unwrap();
        assert_eq!(sent["comment"]["text"], "Almost");
        assert_eq!(sent["comment"]["task_id"], "t1");
        assert_eq!(board.comments[&id].len(), 2);
        assert_eq!(board.comments[&id][0].agent, None);
        // An assistant with this person's account is not the person.
        board.hub_comments(
            "t1",
            &json!([{"id": "c1", "text": "Ready?", "by": "p2", "by_name": "Anna", "agent": null},
                {"id": "c2", "text": "Almost", "by": board.me.0, "by_name": "Me",
                 "agent": {"id": "a1", "name": "Claude", "kind": "oauth"}}]),
        );
        let agent = board.comments[&id][1].agent.clone().unwrap();
        assert_eq!((agent.name.as_str(), agent.ai), ("Claude", true));
        assert_eq!(agent.icon(), "isle-claude");
        // Only one's own is taken away.
        assert_eq!(board.uncomment(id, "c1"), None);
        assert_eq!(
            board.uncomment(id, "c2"),
            Some(json!({"t": "comment", "op": "delete", "id": "c2"}))
        );
        board.hub_comment_gone("t1", "c1");
        assert!(board.comments[&id].is_empty());
        // Not on a task this person only views.
        let milk = board.task_by_hub("t2").unwrap();
        assert_eq!(board.comment(milk, "Hi", 8, "c3".to_owned()), None);
    }

    /// A hub that deletes whole lists.
    fn list_delete_welcome() -> Value {
        let mut message = team_welcome();
        message["team_capabilities"]["list_delete"] = json!(true);
        message
    }

    fn list_of(board: &Board, hub: &str) -> u32 {
        board.lists.iter().find(|l| l.hub == hub).unwrap().id
    }

    #[test]
    fn only_a_hub_that_deletes_lists_offers_it_and_never_for_the_default_or_a_viewer() {
        let mut board = Board::empty();
        board.hub_welcome(&team_welcome(), &clock());
        let (tasks, office, groceries) = (
            list_of(&board, "l1"),
            list_of(&board, "l2"),
            list_of(&board, "l3"),
        );
        assert!(!board.list_deletable(office), "the hub lacks it");
        board.hub_welcome(&list_delete_welcome(), &clock());
        assert!(board.list(tasks).unwrap().default);
        assert!(!board.list_deletable(tasks), "the default list");
        assert!(!board.list_deletable(groceries), "a viewer's");
        assert!(board.list_deletable(office));
        assert!(board.list_renamable(office) && !board.list_renamable(groceries));
        board.hub_gone();
        assert!(
            !board.list_deletable(office),
            "offline, the hub's word is not known"
        );
    }

    #[test]
    fn a_deleted_list_is_asked_of_the_hub_with_its_tasks_gone_here() {
        let mut board = Board::empty();
        board.hub_welcome(&list_delete_welcome(), &clock());
        let office = list_of(&board, "l2");
        assert_eq!(board.tasks_of(office), 1);
        assert_eq!(board.delete_list(office, 50), Some(1));
        assert!(board.task_by_hub("t1").is_none() && board.list(office).is_none());
        let out = board.changes(51, &clock(), &mut fresh_ids());
        // The list alone: the hub deletes its tasks itself.
        assert_eq!(
            out,
            vec![
                json!({"t": "list", "op": "delete", "id": "l2", "updated_ms": 50,
                "request_id": "new1"})
            ]
        );
        assert!(board.changes(52, &clock(), &mut fresh_ids()).is_empty());
        // The hub's own messages about it, crossing the delete, don't bring it back.
        board.hub_list(&json!({"id": "l2", "space_id": "s2", "name": "Office"}));
        assert!(board.lists.iter().all(|l| l.hub != "l2"));
        assert_eq!(
            board.hub_list_result(&json!({"t": "list_result", "request_id": "new1", "ok": true})),
            Some(Ok(()))
        );
        board.hub_task_gone("t1");
        board.hub_list_gone("l2");
        assert!(board.changes(53, &clock(), &mut fresh_ids()).is_empty());
        // An answer to nothing asked is not this one's.
        assert_eq!(
            board.hub_list_result(&json!({"t": "list_result", "request_id": "x", "ok": true})),
            None
        );
    }

    #[test]
    fn a_refused_list_delete_takes_back_what_the_hub_sends_again() {
        let mut board = Board::empty();
        board.hub_welcome(&list_delete_welcome(), &clock());
        let office = list_of(&board, "l2");
        board.delete_list(office, 50);
        board.changes(51, &clock(), &mut fresh_ids());
        assert_eq!(
            board.hub_list_result(&json!({"t": "list_result", "ok": false, "error": "forbidden"})),
            Some(Err("forbidden".to_owned()))
        );
        board.hub_list(&json!({"id": "l2", "space_id": "s2", "name": "Office"}));
        let welcome = list_delete_welcome();
        board.hub_task(&welcome["tasks"][0], &clock());
        let back = list_of(&board, "l2");
        assert_eq!(board.tasks_of(back), 1);
        assert!(board.changes(52, &clock(), &mut fresh_ids()).is_empty());
    }

    #[test]
    fn a_list_deleted_on_another_device_goes_with_its_tasks() {
        let mut board = Board::empty();
        board.hub_welcome(&list_delete_welcome(), &clock());
        board.hub_list_gone("l2");
        assert!(board.task_by_hub("t1").is_none());
        assert!(board.lists.iter().all(|l| l.hub != "l2"));
        assert!(board.changes(5, &clock(), &mut fresh_ids()).is_empty());
    }

    #[test]
    fn a_list_delete_made_as_the_line_drops_is_asked_again_and_survives_the_welcome() {
        let mut board = Board::empty();
        board.hub_welcome(&list_delete_welcome(), &clock());
        board.delete_list(list_of(&board, "l2"), 50);
        assert_eq!(board.changes(51, &clock(), &mut fresh_ids()).len(), 1);
        board.hub_gone();
        assert!(board.changes(52, &clock(), &mut fresh_ids()).is_empty());
        board.hub_welcome(&list_delete_welcome(), &clock());
        assert!(board.lists.iter().all(|l| l.hub != "l2"));
        assert!(board.task_by_hub("t1").is_none());
        let out = board.changes(53, &clock(), &mut fresh_ids());
        assert_eq!(out.len(), 1);
        assert_eq!(
            (out[0]["op"].as_str(), out[0]["id"].as_str()),
            (Some("delete"), Some("l2"))
        );
    }

    #[test]
    fn a_deleted_task_waits_for_its_undo_before_the_hub_hears() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        let report = board.task_by_hub("t1").unwrap();
        let gone = board.delete_held(&[report]);
        assert_eq!(gone.len(), 1);
        assert!(board.task(report).is_none());
        assert!(board.changes(5, &clock(), &mut fresh_ids()).is_empty());
        // The hub's word on it meanwhile doesn't bring it back.
        board.hub_task(&welcome()["tasks"][0], &clock());
        assert!(board.task_by_hub("t1").is_none());
        // Undone: back as it was, nothing to tell.
        assert_eq!(board.restore(gone), 1);
        assert!(board.task(report).is_some());
        assert!(board.changes(6, &clock(), &mut fresh_ids()).is_empty());
        // Let go: told, with when.
        board.delete_held(&[report]);
        board.release(&[report]);
        assert_eq!(
            board.changes(7, &clock(), &mut fresh_ids()),
            vec![json!({"t": "task", "op": "delete", "id": "t1", "updated_ms": 7})]
        );
        // Only one's own to change.
        let milk = board.task_by_hub("t2").unwrap();
        assert!(board.delete_held(&[milk]).is_empty());
    }

    #[test]
    fn a_task_deleted_offline_is_told_once_the_hub_is_back() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        board.hub_gone();
        let report = board.task_by_hub("t1").unwrap();
        board.delete_held(&[report]);
        board.release(&[report]);
        assert!(board.changes(5, &clock(), &mut fresh_ids()).is_empty());
        board.hub_welcome(&welcome(), &clock());
        assert!(board.task_by_hub("t1").is_none());
        let out = board.changes(6, &clock(), &mut fresh_ids());
        assert_eq!(out.len(), 1);
        assert_eq!(
            (out[0]["op"].as_str(), out[0]["id"].as_str()),
            (Some("delete"), Some("t1"))
        );
    }

    #[test]
    fn completed_filter_overrides_hidden_cards_without_changing_preferences() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        let id = board.task_by_hub("t1").unwrap();
        let view = View::List(board.task(id).unwrap().list);
        board.task_mut(id).unwrap().done = true;
        for show in [true, false] {
            board.prefs.show_done = show;
            let completed = board.tasks_for_filter(view, today(), &Filter::Completed);
            assert!(completed.iter().all(|t| t.done));
            assert!(completed.iter().any(|t| t.id == id));
            assert!(
                board
                    .tasks_for_filter(view, today(), &Filter::Open)
                    .iter()
                    .all(|t| !t.done)
            );
            let seen = |board: &Board| board.tasks_in(view, today()).iter().any(|t| t.id == id);
            let day = today().number() * 86_400_000;
            // Ticked a moment ago, or today: it stays. Before today: as chosen.
            board.task_mut(id).unwrap().done_at_ms = None;
            assert!(seen(&board));
            board.task_mut(id).unwrap().done_at_ms = Some(day);
            assert!(seen(&board));
            board.task_mut(id).unwrap().done_at_ms = Some(day - 1);
            assert_eq!(seen(&board), show);
        }
    }

    #[test]
    fn clear_completed_takes_the_view_s_done_tasks_that_may_be_changed() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        let (report, milk) = (
            board.task_by_hub("t1").unwrap(),
            board.task_by_hub("t2").unwrap(),
        );
        let office = list_of(&board, "l2");
        let groceries = list_of(&board, "l3");
        assert!(board.completed_in(View::List(office), today()).is_empty());
        board.task_mut(report).unwrap().done = true;
        board.task_mut(milk).unwrap().done = true;
        // Hidden done tasks are cleared too; a viewer's never.
        board.prefs.show_done = false;
        assert_eq!(
            board.completed_in(View::List(office), today()),
            vec![report]
        );
        assert_eq!(board.completed_in(View::All, today()), vec![report]);
        assert!(
            board
                .completed_in(View::List(groceries), today())
                .is_empty()
        );
        let cleared = board.delete_held(&board.completed_in(View::All, today()));
        assert_eq!(cleared.len(), 1);
        assert!(board.task(report).is_none() && board.task(milk).is_some());
        assert_eq!(board.restore(cleared), 1);
    }

    #[test]
    fn undo_takes_the_newest_delete_until_its_time_is_up() {
        let start = std::time::Instant::now();
        let mut undos = Undos::default();
        let task = |id| Task::new(id, "T", 1);
        undos.push("Task deleted".to_owned(), vec![task(1)], start);
        let later = start + std::time::Duration::from_secs(2);
        undos.push(
            "Completed tasks cleared".to_owned(),
            vec![task(2), task(3)],
            later,
        );
        undos.push("Nothing".to_owned(), Vec::new(), later);
        assert_eq!(undos.next(), Some(start + UNDO_FOR));
        assert_eq!(undos.last(later).unwrap().words, "Completed tasks cleared");
        // Ctrl+Z: the newest; then the one before it.
        let undone = undos.undo(later).unwrap();
        assert_eq!(undone.tasks.len(), 2);
        assert_eq!(undos.last(later).unwrap().tasks[0].id, 1);
        // Its time up: let go, and nothing left to undo.
        let past = start + UNDO_FOR;
        assert!(undos.last(past).is_none() && undos.undo(past).is_none());
        assert_eq!(undos.expire(past), vec![1]);
        assert_eq!(undos.next(), None);
        undos.push("Task deleted".to_owned(), vec![task(4)], past);
        // Read, it stays longer, though not for ever.
        undos.hold(past + UNDO_FOR * 2);
        assert!(undos.last(past + UNDO_FOR).is_some());
        undos.hold(past + UNDO_HELD * 2);
        assert!(undos.last(past + UNDO_HELD).is_none());
        assert_eq!(undos.drain(), vec![4]);
    }

    #[test]
    fn changes_made_while_away_survive_the_welcome() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        board.hub_gone();
        let id = board.task_by_hub("t1").unwrap();
        board.task_mut(id).unwrap().note = "Written offline".to_owned();
        assert!(board.changes(5, &clock(), &mut fresh_ids()).is_empty());
        board.hub_welcome(&welcome(), &clock());
        assert_eq!(board.task(id).unwrap().note, "Written offline");
        let out = board.changes(6, &clock(), &mut fresh_ids());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["task"]["note"], "Written offline");
    }

    #[test]
    fn a_change_of_what_just_changed_elsewhere_is_joined_with_it() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        board.changes(5, &clock(), &mut fresh_ids());
        let id = board.task_by_hub("t1").unwrap();
        let task = board.task_mut(id).unwrap();
        task.tags.push("mine".into());
        task.title = "My report".into();
        let sent = board.changes(60, &clock(), &mut fresh_ids());
        assert_eq!(sent[0]["task"]["seen_ms"], json!([5]));
        // One more before the answer: it knows of its own.
        board.task_mut(id).unwrap().assignees.push("p1".into());
        let sent = board.changes(61, &clock(), &mut fresh_ids());
        assert_eq!(sent[0]["task"]["seen_ms"], json!([5, 60]));
        let mut theirs = welcome()["tasks"][0].clone();
        theirs["tags"] = json!(["work", "theirs"]);
        theirs["subtasks"][0]["done"] = json!(true);
        theirs["title"] = json!("Their report");
        theirs["updated_ms"] = json!(58);
        // Both puts are answered.
        for at in [62, 63] {
            board.hub_stale(&theirs, &clock());
            let task = board.task(id).unwrap();
            assert_eq!(task.title, "My report");
            assert_eq!(task.assignees, ["p2", "p1"]);
            assert!(task.subtasks.iter().all(|step| step.done));
            let sent = board.changes(at, &clock(), &mut fresh_ids());
            assert_eq!(sent.len(), 1);
            let put = &sent[0]["task"];
            assert_eq!(put["seen_ms"], json!([58]));
            assert_eq!(put["tags"], json!(["work", "mine", "theirs"]));
            assert!(put.get("subtasks").is_none());
        }
        // The other name is told of once.
        assert_eq!(board.met, [(id, Some("Their report".to_owned()))]);
    }

    #[test]
    fn a_change_that_has_nowhere_to_go_is_said() {
        let away = |new: bool| {
            let mut board = Board::empty();
            board.hub_welcome(&welcome(), &clock());
            board.changes(5, &clock(), &mut fresh_ids());
            board.hub_gone();
            let id = board.task_by_hub("t1").unwrap();
            let list = board.task(id).unwrap().list;
            board.task_mut(id).unwrap().note = "Written offline".into();
            if new {
                board.add("Made offline", list, 0, None, false).unwrap();
            }
            assert!(board.changes(6, &clock(), &mut fresh_ids()).is_empty());
            board
        };
        let of = |title: &str, there: bool, words: &str| Unkept {
            title: title.into(),
            there,
            words: words.into(),
        };
        // Deleted there meanwhile; the one not touched here that went too is not spoken of.
        let mut gone = welcome();
        gone["tasks"] = json!([]);
        // Or only to be read from now on: the task is as it is there, and the new one has no place.
        let mut read = welcome();
        read["spaces"][1]["role"] = json!("viewer");
        read["members"][1]["role"] = json!("viewer");
        for (said, new, lost) in [
            (&gone, false, vec![of("Report", false, "Written offline")]),
            (
                &read,
                true,
                vec![
                    of("Report", true, "Written offline"),
                    of("Made offline", false, "Made offline"),
                ],
            ),
            (&welcome(), true, vec![]),
        ] {
            let board = away(new);
            for mut board in [restarted(&board), board] {
                board.hub_welcome(said, &clock());
                assert_eq!(board.unkept, lost);
                let sent = board.changes(7, &clock(), &mut fresh_ids());
                assert_eq!(sent.is_empty(), !lost.is_empty());
                // Said once.
                board.unkept.clear();
                board.hub_gone();
                board.hub_welcome(said, &clock());
                assert!(board.unkept.is_empty());
            }
        }
    }

    #[test]
    fn a_change_the_hub_refuses_is_said_and_the_task_is_as_it_is_there() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        board.changes(5, &clock(), &mut fresh_ids());
        let id = board.task_by_hub("t1").unwrap();
        board.task_mut(id).unwrap().done = true;
        assert_eq!(board.changes(60, &clock(), &mut fresh_ids()).len(), 1);
        board.hub_refused(&welcome()["tasks"][0], &clock());
        assert!(!board.task(id).unwrap().done);
        let said = Unkept {
            title: "Report".into(),
            there: true,
            words: String::new(),
        };
        assert_eq!(std::mem::take(&mut board.unkept), [said]);
        assert!(board.changes(61, &clock(), &mut fresh_ids()).is_empty());
        // Once more, with nothing waiting for it: nothing new to say.
        board.hub_refused(&welcome()["tasks"][0], &clock());
        assert!(board.unkept.is_empty());
    }

    /// `board` as the app has it after being closed and started again: what the file kept, and nothing else.
    fn restarted(board: &Board) -> Board {
        let kept = board.unsent(&clock()).unwrap();
        let kept = serde_json::from_str(&serde_json::to_string(&kept).unwrap()).unwrap();
        let mut again = Board::empty();
        again.keep_unsent(Some(kept));
        again
    }

    #[test]
    fn a_change_made_away_leaves_what_others_changed_meanwhile() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        board.changes(5, &clock(), &mut fresh_ids());
        board.hub_gone();
        let id = board.task_by_hub("t1").unwrap();
        let task = board.task_mut(id).unwrap();
        task.note = "Written offline".to_owned();
        task.done = true;
        assert!(board.changes(6, &clock(), &mut fresh_ids()).is_empty());
        // Anna meanwhile: another title, day, step and person.
        let mut said = welcome();
        let theirs = &mut said["tasks"][0];
        theirs["title"] = json!("Report, for Friday");
        theirs["due_date"] = json!(today().add(3).key());
        theirs["due_time"] = Value::Null;
        theirs["subtasks"][0]["done"] = json!(true);
        theirs["assignee_ids"] = json!(["p1"]);
        theirs["updated_ms"] = json!(50);
        for mut board in [restarted(&board), board] {
            board.hub_welcome(&said, &clock());
            let id = board.task_by_hub("t1").unwrap();
            let task = board.task(id).unwrap();
            assert_eq!(task.note, "Written offline");
            assert_eq!(task.title, "Report, for Friday");
            assert_eq!(task.due.unwrap().day, today().add(3));
            assert!(task.subtasks[1].done);
            assert_eq!(task.assignees, ["p1"]);
            assert_eq!(task.attachments.len(), 1);
            let out = board.changes(60, &clock(), &mut fresh_ids());
            assert_eq!(out.len(), 1);
            assert_eq!(
                out[0]["task"],
                json!({"id": "t1", "title": "Report, for Friday", "title_kept": true, "note": "Written offline",
                    "done": true, "done_at_ms": 60, "updated_ms": 60, "seen_ms": [50]})
            );
        }
    }

    #[test]
    fn a_change_sent_and_taken_back_as_the_line_drops_ends_as_it_is_here() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        let id = board.task_by_hub("t1").unwrap();
        board.task_mut(id).unwrap().note = "Second thoughts".to_owned();
        let sent = board.changes(50, &clock(), &mut fresh_ids())[0]["task"].clone();
        board.hub_gone();
        board.task_mut(id).unwrap().note = "Q4".to_owned();
        // The hub took the first, its answer lost.
        let mut said = welcome();
        said["tasks"][0] = told_back(&said["tasks"][0], &sent);
        for mut board in [restarted(&board), board] {
            board.hub_welcome(&said, &clock());
            let out = board.changes(60, &clock(), &mut fresh_ids());
            assert_eq!(out[0]["task"]["note"], "Q4");
        }
    }

    #[test]
    fn unsent_changes_kept_by_0_9_0_are_still_told() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        board.hub_gone();
        let id = board.task_by_hub("t1").unwrap();
        board.task_mut(id).unwrap().note = "Written offline".to_owned();
        let mut kept = serde_json::to_value(board.unsent(&clock()).unwrap()).unwrap();
        assert!(
            kept["tasks"][0]
                .as_object_mut()
                .unwrap()
                .remove("base")
                .is_some()
        );
        let mut again = Board::empty();
        again.keep_unsent(Some(serde_json::from_value(kept).unwrap()));
        again.hub_welcome(&welcome(), &clock());
        let out = again.changes(60, &clock(), &mut fresh_ids());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["task"]["note"], "Written offline");
    }

    #[test]
    fn my_day_turns_with_the_day_while_the_hub_is_away_and_without_one() {
        let tomorrow = Clock {
            today: today().add(1),
            ..clock()
        };
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        board.changes(5, &clock(), &mut fresh_ids());
        board.hub_gone();
        let mut local = local_board();
        let list = local.first_list().unwrap();
        local.add("Milk", list, 0, None, true).unwrap();
        let later = local.add("Bread", list, 0, None, false).unwrap();
        local.task_mut(later).unwrap().plan_day = Some(today().add(1));
        for (board, title, next) in [(&mut board, "Report", 0), (&mut local, "Milk", 1)] {
            let titles = |board: &Board| -> Vec<String> {
                let chosen = board.tasks.iter().filter(|t| t.my_day);
                chosen.map(|t| t.title.clone()).collect()
            };
            board.changes(6, &clock(), &mut fresh_ids());
            assert_eq!(titles(board), [title]);
            assert!(board.changes(7, &tomorrow, &mut fresh_ids()).is_empty());
            let shown = titles(board);
            assert_eq!(shown.len(), next);
            assert!(!shown.contains(&title.to_owned()));
            // Put there again after midnight, it stays.
            let id = board.tasks.iter().find(|t| t.title == title).unwrap().id;
            board.task_mut(id).unwrap().my_day = true;
            board.changes(8, &tomorrow, &mut fresh_ids());
            board.changes(9, &tomorrow, &mut fresh_ids());
            assert!(titles(board).contains(&title.to_owned()));
        }
        // Its file says the day it was put there for, not each new one.
        let mut local = local_board();
        let list = local.first_list().unwrap();
        local.add("Milk", list, 0, None, true).unwrap();
        local.changes(6, &clock(), &mut fresh_ids());
        local.changes(7, &tomorrow, &mut fresh_ids());
        let file = local.local_file(tomorrow.today).unwrap();
        assert_eq!(file.lists[0].tasks[0].plan_day, Some(today().key()));
        // The hub is back: the old day is nothing to tell.
        let mut said = welcome();
        said["tasks"][0]["plan_day"] = json!(today().key());
        let mut board = Board::empty();
        board.hub_welcome(&said, &clock());
        board.changes(5, &clock(), &mut fresh_ids());
        board.hub_gone();
        board.hub_welcome(&said, &tomorrow);
        assert!(board.changes(10, &tomorrow, &mut fresh_ids()).is_empty());
    }

    #[test]
    fn a_change_sent_as_the_line_drops_is_told_again() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        let id = board.task_by_hub("t1").unwrap();
        let office = list_of(&board, "l2");
        board.task_mut(id).unwrap().note = "Lost on the way".to_owned();
        let new = board.add("New here", office, 0, None, false).unwrap();
        assert_eq!(board.changes(50, &clock(), &mut fresh_ids()).len(), 2);
        // Told once while the line is up.
        assert!(board.changes(51, &clock(), &mut fresh_ids()).is_empty());
        board.hub_gone();
        let hub = board.task(new).unwrap().hub.clone();
        for mut board in [restarted(&board), board] {
            // The hub never got them.
            board.hub_welcome(&welcome(), &clock());
            let id = board.task_by_hub("t1").unwrap();
            assert_eq!(board.task(id).unwrap().note, "Lost on the way");
            assert_eq!(board.task(id).unwrap().attachments.len(), 1);
            assert!(board.task_by_hub(&hub).is_some());
            let out = board.changes(60, &clock(), &mut fresh_ids());
            assert_eq!(out.len(), 2);
            assert_eq!(out[0]["task"]["note"], "Lost on the way");
            assert_eq!(out[1]["task"]["title"], "New here");
            assert_eq!(out[1]["task"]["id"], hub.as_str());
            // Taken: nothing is left to keep.
            let report = told_back(&welcome()["tasks"][0], &out[0]["task"]);
            board.hub_task(&report, &clock());
            board.hub_task(&out[1]["task"], &clock());
            assert_eq!(board.task(id).unwrap().note, "Lost on the way");
            assert_eq!(board.unsent(&clock()), None);
            assert!(board.changes(61, &clock(), &mut fresh_ids()).is_empty());
        }
    }

    #[test]
    fn a_change_the_hub_took_before_the_line_dropped_gives_way_to_a_newer_one() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        let id = board.task_by_hub("t1").unwrap();
        board.task_mut(id).unwrap().title = "Mine".to_owned();
        board.changes(50, &clock(), &mut fresh_ids());
        board.hub_gone();
        let mut said = welcome();
        said["tasks"][0]["title"] = json!("Anna's, after mine");
        said["tasks"][0]["updated_ms"] = json!(55);
        let mut again = restarted(&board);
        again.hub_welcome(&said, &clock());
        board.hub_welcome(&said, &clock());
        for mut board in [again, board] {
            let id = board.task_by_hub("t1").unwrap();
            assert_eq!(board.task(id).unwrap().title, "Anna's, after mine");
            assert!(board.changes(60, &clock(), &mut fresh_ids()).is_empty());
            assert_eq!(board.unsent(&clock()), None);
        }
    }

    #[test]
    fn an_older_word_from_the_hub_does_not_undo_a_change_on_its_way() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        let id = board.task_by_hub("t1").unwrap();
        board.task_mut(id).unwrap().title = "Mine".to_owned();
        let put = board.changes(50, &clock(), &mut fresh_ids())[0]["task"].clone();
        let mut other = welcome()["tasks"][0].clone();
        other["updated_ms"] = json!(49);
        board.hub_task(&other, &clock());
        assert_eq!(board.task(id).unwrap().title, "Mine");
        assert!(board.unsent(&clock()).is_some());
        board.hub_task(&told_back(&welcome()["tasks"][0], &put), &clock());
        assert_eq!(board.unsent(&clock()), None);
        // Put back as it was, while the first change is on its way: told too.
        board.task_mut(id).unwrap().title = "Other".to_owned();
        board.changes(60, &clock(), &mut fresh_ids());
        board.task_mut(id).unwrap().title = "Mine".to_owned();
        let out = board.changes(61, &clock(), &mut fresh_ids());
        assert_eq!(out[0]["task"]["title"], "Mine");
    }

    /// Told only where the hub knows of it or it was set here; another day is the day meant from then on.
    #[test]
    fn a_repeat_is_told_and_follows_the_due_date() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        let id = board.task_by_hub("t1").unwrap();
        let on = |day| {
            let minute = None;
            Day::new(2027, 1, day).map(|day| Due { day, minute })
        };
        board.task_mut(id).unwrap().title = "Mine".to_owned();
        let out = board.changes(50, &clock(), &mut fresh_ids());
        assert_eq!(out[0]["task"].get("repeat"), None);
        let task = board.task_mut(id).unwrap();
        task.set_due(on(31));
        task.set_repeat(Some(Rule::each(crate::again::Unit::Month)));
        let next = task.next_due(Day::new(2027, 1, 31).unwrap());
        assert_eq!(next, Day::new(2027, 2, 28));
        let out = board.changes(60, &clock(), &mut fresh_ids());
        assert_eq!(
            out[0]["task"]["repeat"],
            json!({"every": 1, "unit": "month", "from": "due", "day": 31})
        );
        board.task_mut(id).unwrap().set_due(on(12));
        let out = board.changes(70, &clock(), &mut fresh_ids());
        assert_eq!(out[0]["task"]["repeat"]["day"], 12);
        // Without a due date it does not come again, and the hub is told so.
        board.task_mut(id).unwrap().set_due(None);
        assert_eq!(board.task(id).unwrap().repeat, None);
        let out = board.changes(80, &clock(), &mut fresh_ids());
        assert_eq!(out[0]["task"]["repeat"], Value::Null);
    }

    #[test]
    fn a_reminder_before_the_due_time_goes_with_it_and_one_at_a_moment_stays() {
        let mut board = Board::empty();
        let mut hello = welcome();
        hello["team_capabilities"] = json!({"team": true, "remind_before": true});
        hello["tasks"][0]["remind_before"] = Value::Null;
        board.hub_welcome(&hello, &clock());
        let id = board.task_by_hub("t1").unwrap();
        assert!(board.may_remind_before(board.task(id).unwrap()));
        let day = |n| Day::new(2040, 5, n).unwrap();
        let due = |n, minute| {
            Some(Due {
                day: day(n),
                minute,
            })
        };
        let at = |board: &Board| board.task(id).unwrap().remind.map(|r| r.at);
        let task = board.task_mut(id).unwrap();
        task.set_due(due(10, Some(10)));
        task.remind_before(30);
        assert_eq!(at(&board), Some(At::new(day(9), 23, 40)));
        let out = board.changes(50, &clock(), &mut fresh_ids());
        assert_eq!(out[0]["task"]["remind_before"], 30);
        assert_eq!(
            out[0]["task"]["remind_at_ms"],
            crate::calendar::wall(day(9), 23, 40, 0, 0)
        );
        // A day without an hour counts as due at nine.
        board.task_mut(id).unwrap().set_due(due(12, None));
        assert_eq!(at(&board), Some(At::new(day(12), 8, 30)));
        board.task_mut(id).unwrap().remind_before(1440);
        assert_eq!(at(&board), Some(At::new(day(11), 9, 0)));
        // At a moment of its own it stays, and the hub is told it is no more before the due time.
        let own = At::new(day(1), 12, 0);
        board.task_mut(id).unwrap().remind = Some(Remind {
            at: own,
            repeat: Repeat::Never,
            before: None,
        });
        board.task_mut(id).unwrap().set_due(due(20, None));
        assert_eq!(at(&board), Some(own));
        let out = board.changes(60, &clock(), &mut fresh_ids());
        assert_eq!(out[0]["task"]["remind_before"], Value::Null);
        // Without a due date there is none; from the hub it comes as it is there.
        let task = board.task_mut(id).unwrap();
        task.remind_before(0);
        task.set_due(None);
        assert_eq!(at(&board), None);
        let mut told = hello["tasks"][0].clone();
        told["updated_ms"] = json!(99);
        told["due_date"] = json!("2040-05-10");
        told["remind_at_ms"] = json!(crate::calendar::wall(day(10), 8, 0, 0, 0));
        told["remind_before"] = json!(60);
        let mut other = Board::empty();
        other.hub_welcome(&hello, &clock());
        other.hub_task(&told, &clock());
        let task = other.task_mut(other.task_by_hub("t1").unwrap()).unwrap();
        assert_eq!(task.remind.and_then(|r| r.before), Some(60));
        task.set_due(due(11, None));
        assert_eq!(task.remind.map(|r| r.at), Some(At::new(day(11), 8, 0)));
    }

    #[test]
    fn a_hub_without_reminders_before_is_told_nothing_of_them() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        let id = board.task_by_hub("t1").unwrap();
        assert!(!board.may_remind_before(board.task(id).unwrap()));
        board.task_mut(id).unwrap().title = "Mine".to_owned();
        let out = board.changes(50, &clock(), &mut fresh_ids());
        assert_eq!(out[0]["task"].get("remind_before"), None);
    }

    #[test]
    fn a_delete_sent_as_the_line_drops_is_told_again() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        let report = board.task_by_hub("t1").unwrap();
        board.delete_held(&[report]);
        board.release(&[report]);
        assert_eq!(board.changes(50, &clock(), &mut fresh_ids()).len(), 1);
        board.hub_task(&welcome()["tasks"][0], &clock());
        assert!(board.task_by_hub("t1").is_none());
        board.hub_gone();
        let mut newer = restarted(&board);
        for mut board in [restarted(&board), board] {
            board.hub_welcome(&welcome(), &clock());
            assert!(board.task_by_hub("t1").is_none());
            let out = board.changes(60, &clock(), &mut fresh_ids());
            assert_eq!(out.len(), 1);
            assert_eq!(out[0]["op"], "delete");
            board.hub_task_gone("t1");
            assert_eq!(board.unsent(&clock()), None);
        }
        // Changed by someone after it was sent: it stays.
        let mut said = welcome();
        said["tasks"][0]["updated_ms"] = json!(55);
        newer.hub_welcome(&said, &clock());
        assert!(newer.task_by_hub("t1").is_some());
        assert!(newer.changes(60, &clock(), &mut fresh_ids()).is_empty());
    }

    #[test]
    fn a_new_task_undeleted_after_the_line_dropped_is_told() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        let new = board
            .add("New", list_of(&board, "l2"), 0, None, false)
            .unwrap();
        assert_eq!(board.changes(50, &clock(), &mut fresh_ids()).len(), 1);
        let gone = board.delete_held(&[new]);
        board.hub_gone();
        board.hub_welcome(&welcome(), &clock());
        assert!(board.changes(60, &clock(), &mut fresh_ids()).is_empty());
        assert_eq!(board.restore(gone), 1);
        let out = board.changes(61, &clock(), &mut fresh_ids());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["task"]["title"], "New");
    }

    #[test]
    fn lists_changed_while_away_outlive_the_app() {
        let mut board = Board::empty();
        board.hub_welcome(&columns_welcome(), &clock());
        let office = list_of(&board, "l2");
        // Made as the line drops (a list is made only while it is up), the rest after that.
        let made = board.add_to_space("s2", "Made offline").unwrap();
        assert_eq!(board.changes(49, &clock(), &mut fresh_ids()).len(), 1);
        board.hub_gone();
        board.add("First in it", made, 0, None, false).unwrap();
        board
            .lists
            .iter_mut()
            .find(|l| l.id == office)
            .unwrap()
            .name = "Renamed offline".to_owned();
        assert!(board.changes(50, &clock(), &mut fresh_ids()).is_empty());
        for mut board in [restarted(&board), board] {
            // Anna meanwhile added a column: only the name was changed here.
            let mut said = columns_welcome();
            let columns = said["lists"][1]["columns"].as_array_mut().unwrap();
            columns.push(json!({"id": "anna", "name": "Hers"}));
            let columns = said["lists"][1]["columns"].clone();
            board.hub_welcome(&said, &clock());
            let out = board.changes(60, &clock(), &mut fresh_ids());
            let lists: Vec<_> = out.iter().filter(|m| m["t"] == "list").collect();
            assert_eq!(lists.len(), 2);
            let renamed = lists.iter().find(|m| m["list"]["id"] == "l2").unwrap();
            assert_eq!(renamed["list"]["name"], "Renamed offline");
            assert_eq!(renamed["list"]["columns"], columns);
            let new = lists.iter().find(|m| m["list"]["id"] != "l2").unwrap();
            assert_eq!(new["list"]["name"], "Made offline");
            let tasks: Vec<_> = out.iter().filter(|m| m["t"] == "task").collect();
            assert_eq!(tasks.len(), 1);
            assert_eq!(tasks[0]["task"]["title"], "First in it");
            assert_eq!(tasks[0]["task"]["list_id"], new["list"]["id"]);
        }
    }

    #[test]
    fn unsent_changes_go_to_no_other_person_and_to_nothing_deleted_at_the_hub() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        board.hub_gone();
        let id = board.task_by_hub("t1").unwrap();
        board.task_mut(id).unwrap().title = "Mine".to_owned();
        board.changes(50, &clock(), &mut fresh_ids());
        let mut other = welcome();
        other["me"]["person_id"] = json!("p9");
        let mut deleted = welcome();
        deleted["tasks"].as_array_mut().unwrap().remove(0);
        let mut viewer = welcome();
        viewer["spaces"][1]["role"] = json!("viewer");
        viewer["members"][1]["role"] = json!("viewer");
        for said in [other, deleted, viewer] {
            let mut again = restarted(&board);
            again.hub_welcome(&said, &clock());
            assert!(again.tasks.iter().all(|t| t.title != "Mine"));
            assert!(again.changes(60, &clock(), &mut fresh_ids()).is_empty());
            assert_eq!(again.unsent(&clock()), None);
        }
        // Left the hub: nothing of it is kept.
        board.hub_left(today());
        assert_eq!(board.unsent(&clock()), None);
    }

    #[test]
    fn my_day_chosen_while_away_and_a_comment_on_its_way_are_kept() {
        let mut board = Board::empty();
        board.hub_welcome(&welcome(), &clock());
        let id = board.task_by_hub("t1").unwrap();
        board.changes(5, &clock(), &mut fresh_ids());
        assert!(board.comment(id, "On its way", 50, "c1".into()).is_some());
        board.hub_gone();
        board.task_mut(id).unwrap().my_day = false;
        board.changes(51, &clock(), &mut fresh_ids());
        for mut board in [restarted(&board), board] {
            board.outbox.clear();
            board.hub_welcome(&welcome(), &clock());
            let out = board.changes(60, &clock(), &mut fresh_ids());
            assert_eq!(out.len(), 1);
            assert_eq!(out[0]["task"]["plan_day"], Value::Null);
            let said = told_back(&welcome()["tasks"][0], &out[0]["task"]);
            board.hub_task(&said, &clock());
            assert_eq!(board.outbox.len(), 1);
            assert_eq!(board.outbox[0]["comment"]["text"], "On its way");
            board.hub_comment(&board.outbox[0]["comment"].clone());
            assert_eq!(board.unsent(&clock()), None);
        }
    }

    /// A hub that keeps boards' columns, Office's three of them, the report in the second.
    fn columns_welcome() -> Value {
        let mut message = team_welcome();
        message["team_capabilities"]["board_columns"] = json!(true);
        message["lists"][1]["columns"] = json!([
            {"id": "c1", "name": "To do"}, {"id": "c2", "name": "Doing"}, {"id": "c3", "name": "Done"}]);
        message["lists"][2]["columns"] = json!([]);
        message["tasks"][0]["column_id"] = json!("c2");
        message
    }

    fn column_names(board: &Board, list: u32) -> Vec<String> {
        board
            .list(list)
            .unwrap()
            .columns
            .iter()
            .map(|c| c.name.clone())
            .collect()
    }

    #[test]
    fn personal_columns_are_sent_without_changing_workspace_kind() {
        let mut board = Board::empty();
        board.hub_welcome(&columns_welcome(), &clock());
        let personal = board
            .lists
            .iter()
            .find(|l| l.kind == Kind::Personal && !l.hub.is_empty())
            .unwrap()
            .id;
        assert!(board.add_column(personal, "Plan"));
        assert_eq!(board.list(personal).unwrap().kind, Kind::Personal);
        assert!(!board.changes(10, &clock(), &mut fresh_ids()).is_empty());
        assert!(board.changes(11, &clock(), &mut fresh_ids()).is_empty());
    }

    #[test]
    fn a_board_s_columns_and_its_tasks_places_come_from_the_hub() {
        let mut board = Board::empty();
        board.hub_welcome(&columns_welcome(), &clock());
        assert!(board.board_columns());
        let office = list_of(&board, "l2");
        assert_eq!(column_names(&board, office), ["To do", "Doing", "Done"]);
        let report = board.task_by_hub("t1").unwrap();
        assert_eq!(board.task(report).unwrap().column, 1);
        // As it came, nothing to tell.
        assert!(board.changes(5, &clock(), &mut fresh_ids()).is_empty());
        // An unknown column, or none, is the first.
        let mut put = welcome()["tasks"][0].clone();
        put["column_id"] = json!("gone");
        board.hub_task(&put, &clock());
        assert_eq!(board.task(report).unwrap().column, 0);
        put["column_id"] = json!("c3");
        board.hub_task(&put, &clock());
        assert_eq!(board.task(report).unwrap().column, 2);
        put["column_id"] = Value::Null;
        board.hub_task(&put, &clock());
        assert_eq!(board.task(report).unwrap().column, 0);
        // Without the key, the column stays.
        put["column_id"] = json!("c2");
        board.hub_task(&put, &clock());
        put.as_object_mut().unwrap().remove("column_id");
        board.hub_task(&put, &clock());
        assert_eq!(board.task(report).unwrap().column, 1);
        // The columns changed on another device: the task keeps its column by id, or goes to the first.
        board.hub_list(&json!({"id": "l2", "space_id": "s2", "name": "Office",
            "columns": [{"id": "c3", "name": "Done"}, {"id": "c2", "name": "Doing now"}]}));
        assert_eq!(column_names(&board, office), ["Done", "Doing now"]);
        assert_eq!(board.task(report).unwrap().column, 1);
        board.hub_list(&json!({"id": "l2", "space_id": "s2", "name": "Office",
            "columns": [{"id": "c3", "name": "Done"}]}));
        assert_eq!(board.task(report).unwrap().column, 0);
        // A list put without columns leaves them.
        board.hub_list(&json!({"id": "l2", "space_id": "s2", "name": "Office"}));
        assert_eq!(column_names(&board, office), ["Done"]);
        assert!(board.changes(6, &clock(), &mut fresh_ids()).is_empty());
    }

    #[test]
    fn a_column_added_renamed_or_a_card_moved_is_told() {
        let mut board = Board::empty();
        board.hub_welcome(&columns_welcome(), &clock());
        let office = list_of(&board, "l2");
        assert!(!board.add_column(office, "   "));
        assert!(board.add_column(office, &format!("  {}  ", "R".repeat(50))));
        assert!(board.rename_column(office, 0, " Backlog "));
        let out = board.changes(7, &clock(), &mut fresh_ids());
        assert_eq!(out.len(), 1);
        assert_eq!(
            (out[0]["t"].as_str(), out[0]["op"].as_str()),
            (Some("list"), Some("put"))
        );
        assert_eq!(
            out[0]["list"]["columns"],
            json!([{"id": "c1", "name": "Backlog"}, {"id": "c2", "name": "Doing"},
                {"id": "c3", "name": "Done"}, {"id": "new1", "name": "R".repeat(COLUMN_NAME)}])
        );
        let report = board.task_by_hub("t1").unwrap();
        assert!(board.shift(report, true));
        let out = board.changes(8, &clock(), &mut fresh_ids());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["task"]["column_id"], "c3");
        // To a list without columns: null.
        let tasks = list_of(&board, "l1");
        assert!(board.move_to(report, tasks));
        let out = board.changes(9, &clock(), &mut fresh_ids());
        assert_eq!(out[0]["task"]["column_id"], Value::Null);
        // At most twelve.
        while board.add_column(office, "More") {}
        assert_eq!(board.list(office).unwrap().columns.len(), MOST_COLUMNS);
    }

    #[test]
    fn a_deleted_column_s_tasks_go_to_the_first_other_column() {
        let mut board = Board::empty();
        board.hub_welcome(&columns_welcome(), &clock());
        let office = list_of(&board, "l2");
        let report = board.task_by_hub("t1").unwrap();
        let other = board.add("Slides", office, 2, None, false).unwrap();
        board.changes(9, &clock(), &mut fresh_ids());
        assert_eq!(board.tasks_in_column(office, 1), 1);
        assert_eq!(board.column_heir(office, 1).unwrap().name, "To do");
        assert_eq!(board.column_heir(office, 0).unwrap().name, "Doing");
        assert_eq!(board.delete_column(office, 1), Some(1));
        assert_eq!(column_names(&board, office), ["To do", "Done"]);
        assert_eq!(board.task(report).unwrap().column, 0);
        assert_eq!(board.task(other).unwrap().column, 1);
        let out = board.changes(10, &clock(), &mut fresh_ids());
        // The columns first, then the task that moved; the one that only shifted place keeps its column id.
        assert_eq!(out.len(), 2);
        assert_eq!(
            out[0]["list"]["columns"],
            json!([{"id": "c1", "name": "To do"}, {"id": "c3", "name": "Done"}])
        );
        assert_eq!(
            (out[1]["task"]["id"].as_str(), &out[1]["task"]["column_id"]),
            (Some("t1"), &json!("c1"))
        );
        // The first column deleted: its tasks go to what was second.
        assert_eq!(board.delete_column(office, 0), Some(1));
        assert_eq!(column_names(&board, office), ["Done"]);
        assert_eq!(board.task(report).unwrap().column, 0);
        // Never the last column.
        assert!(!board.column_deletable(office, 0));
        assert_eq!(board.delete_column(office, 0), None);
    }

    #[test]
    fn reordered_columns_keep_cards_on_both_clients() {
        let mut message = columns_welcome();
        let mut extra = message["tasks"][0].clone();
        extra["id"] = json!("implicit");
        extra["column_id"] = Value::Null;
        message["tasks"].as_array_mut().unwrap().push(extra);
        let mut a = Board::empty();
        a.hub_welcome(&message, &clock());
        let mut b = a.clone();
        let list = list_of(&a, "l2");
        let report = a.task_by_hub("t1").unwrap();
        let other = a.task_by_hub("implicit").unwrap();
        assert!(!a.move_column(list, 0, 0));
        assert!(!a.move_column(list, 3, 0));
        assert!(a.changes(1, &clock(), &mut fresh_ids()).is_empty());
        assert!(a.move_column(list, 0, 2));
        let out = a.changes(2, &clock(), &mut fresh_ids());
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["list"]["columns"][2]["id"], "c1");
        assert_eq!(out[1]["task"]["id"], "implicit");
        assert_eq!(out[1]["task"]["column_id"], "c1");
        b.hub_list(&out[0]["list"]);
        let implicit = message["tasks"].as_array().unwrap().last().unwrap();
        b.hub_task(&told_back(implicit, &out[1]["task"]), &clock());
        for board in [&mut a, &mut b] {
            assert_eq!(column_names(board, list), ["Doing", "Done", "To do"]);
            assert_eq!(board.task(report).unwrap().column, 0);
            assert_eq!(board.task(other).unwrap().column, 2);
            assert_eq!(
                board.tasks.len(),
                message["tasks"].as_array().unwrap().len()
            );
            assert!(board.changes(3, &clock(), &mut fresh_ids()).is_empty());
        }
        assert!(b.move_column(list, 2, 0));
        let out = b.changes(4, &clock(), &mut fresh_ids());
        assert_eq!(out.len(), 1);
        a.hub_list(&out[0]["list"]);
        assert_eq!(a.task(report).unwrap().column, 1);
        assert_eq!(a.task(other).unwrap().column, 0);
        assert_eq!(column_names(&a, list), ["To do", "Doing", "Done"]);
    }

    #[test]
    fn a_viewer_changes_no_columns() {
        let mut board = Board::empty();
        let mut welcome = columns_welcome();
        welcome["lists"][2]["columns"] =
            json!([{"id": "g1", "name": "Need"}, {"id": "g2", "name": "Got"}]);
        board.hub_welcome(&welcome, &clock());
        let groceries = list_of(&board, "l3");
        assert!(!board.columns_editable(groceries));
        assert!(!board.move_column(groceries, 0, 1));
        assert!(!board.add_column(groceries, "Later"));
        assert!(!board.rename_column(groceries, 0, "Want"));
        assert!(!board.column_deletable(groceries, 0));
        // Changed all the same: undone, as the hub has them.
        board
            .lists
            .iter_mut()
            .find(|l| l.id == groceries)
            .unwrap()
            .columns
            .pop();
        assert!(board.changes(5, &clock(), &mut fresh_ids()).is_empty());
        assert_eq!(column_names(&board, groceries), ["Need", "Got"]);
    }

    #[test]
    fn an_older_hub_hears_nothing_of_columns() {
        let mut board = Board::empty();
        let mut welcome = columns_welcome();
        welcome["team_capabilities"]["board_columns"] = json!(false);
        board.hub_welcome(&welcome, &clock());
        assert!(!board.board_columns());
        let office = list_of(&board, "l2");
        // Its words about columns are not taken: they are this window's own, as before.
        assert!(column_names(&board, office).is_empty());
        assert!(board.add_column(office, "To do") && board.add_column(office, "Done"));
        assert!(board.rename_column(office, 1, "Finished"));
        let report = board.task_by_hub("t1").unwrap();
        assert!(board.shift(report, true));
        assert!(board.changes(5, &clock(), &mut fresh_ids()).is_empty());
        assert_eq!(board.delete_column(office, 1), Some(1));
        assert!(board.changes(6, &clock(), &mut fresh_ids()).is_empty());
        // A change of its own carries no column.
        board.task_mut(report).unwrap().title = "Report, final".to_owned();
        let out = board.changes(7, &clock(), &mut fresh_ids());
        assert_eq!(out.len(), 1);
        assert!(out[0]["task"].get("column_id").is_none());
        board
            .lists
            .iter_mut()
            .find(|l| l.id == office)
            .unwrap()
            .name = "Office 2".to_owned();
        let out = board.changes(8, &clock(), &mut fresh_ids());
        assert!(out[0]["list"].get("columns").is_none());
    }

    #[test]
    fn the_hub_announces_board_columns() {
        let welcome = columns_welcome();
        assert!(TeamCapabilities::of(&welcome).unwrap().board_columns);
        assert!(!TeamCapabilities::of(&team_welcome()).unwrap().board_columns);
    }

    #[test]
    fn an_account_s_hub_says_so_in_its_welcome() {
        let mut welcome = team_welcome();
        assert!(!TeamCapabilities::of(&welcome).unwrap().account);
        welcome["team_capabilities"]["account"] = json!(true);
        assert!(TeamCapabilities::of(&welcome).unwrap().account);
    }

    // This computer's own tasks (onboarding-spec.md, C9)

    #[test]
    fn a_reminder_of_this_computer_is_kept_and_moves_on() {
        let mut board = local_board();
        let list = board.local_lists()[0];
        let clock = clock();
        let ms = |at| (clock.ms_of)(at).unwrap();
        let at = |month, day, hour| At::new(Day::new(2027, month, day).unwrap(), hour, 30);
        let mut made = |title: &str, remind: Option<(At, Repeat)>| {
            let id = board.add(title, list, 0, None, false).unwrap();
            board.task_mut(id).unwrap().remind = remind.map(|(at, repeat)| Remind {
                at,
                repeat,
                before: None,
            });
            id
        };
        let daily = made("Таблетки", Some((at(1, 2, 9), Repeat::Daily)));
        let monthly = made("Счёт", Some((at(1, 31, 9), Repeat::Monthly)));
        let once = made("Банк", Some((at(1, 2, 9), Repeat::Never)));
        let hour = made("В срок", None);
        let day = made("В день", None);
        let due = |minute| {
            Some(Due {
                day: at(1, 2, 0).day,
                minute,
            })
        };
        board.task_mut(hour).unwrap().due = due(Some(600));
        board.task_mut(day).unwrap().due = due(None);
        let moments = board.local_moments(&clock);
        let of = |id: u32| moments.iter().find(|one| one.0 == id).map(|one| one.1);
        assert_eq!(of(daily), Some(ms(at(1, 2, 9))));
        assert_eq!(of(hour), Some(ms(At::new(at(1, 2, 0).day, 10, 0))));
        assert_eq!(of(day), None);
        // Rung three days late: the next one is still to come.
        for id in [daily, once] {
            board.local_rang(id, &clock, ms(at(1, 5, 12)));
        }
        board.local_rang(monthly, &clock, ms(at(1, 31, 9)));
        let when = |board: &Board, id: u32| board.task(id).unwrap().remind.unwrap().at;
        assert_eq!(when(&board, daily), at(1, 6, 9));
        assert_eq!(when(&board, monthly), at(2, 28, 9));
        assert_eq!(when(&board, once), at(1, 2, 9));
        // Kept in the file, and there after a start.
        let file = board.local_file(today()).unwrap();
        let mut back = Board::empty();
        back.take_local(Some(&file), true, today());
        let kept = |title: &str| {
            let task = back.tasks.iter().find(|task| task.title == title);
            task.unwrap()
                .remind
                .map(|remind| (remind.at, remind.repeat))
        };
        assert_eq!(kept("Таблетки"), Some((at(1, 6, 9), Repeat::Daily)));
        assert_eq!(kept("Банк"), Some((at(1, 2, 9), Repeat::Never)));
        assert_eq!(kept("В день"), None);
    }

    fn local_board() -> Board {
        let mut board = Board::empty();
        board.take_local(None, true, today());
        board
    }

    #[test]
    fn without_a_hub_tasks_work_on_this_computer() {
        let mut board = local_board();
        assert!(board.only_local());
        let list = board.first_list().unwrap();
        assert_eq!(board.list(list).unwrap().name, "Tasks");
        assert_eq!(board.space_name(LOCAL_SPACE), "This computer");
        let milk = board
            .add(
                "Milk",
                list,
                0,
                Some(Due {
                    day: today().add(1),
                    minute: Some(9 * 60 + 30),
                }),
                true,
            )
            .unwrap();
        let task = board.task_mut(milk).unwrap();
        task.note = "2 l".into();
        task.tags = vec!["shop".into()];
        task.subtasks.push(Subtask {
            id: String::new(),
            title: "Bag".into(),
            done: true,
        });
        let gifts = board.add_list("Gifts").unwrap();
        assert_eq!(board.list(gifts).unwrap().space, LOCAL_SPACE);
        board.add("Book", gifts, 0, None, false).unwrap();
        // Nothing for a hub, and nothing lost by asking.
        assert!(board.changes(1, &clock(), &mut fresh_ids()).is_empty());
        assert_eq!(board.local_count(), 2);
        // Kept and read back as it was.
        let file = board.local_file(today()).unwrap();
        assert_eq!(file.tasks(), 2);
        assert_eq!(file.lists[0].tasks[0].due_time.as_deref(), Some("09:30"));
        assert_eq!(file.lists[0].tasks[0].plan_day, Some(today().key()));
        let mut again = Board::empty();
        again.take_local(Some(&file), true, today());
        assert_eq!(again.local_file(today()), Some(file.clone()));
        let milk = again.search("milk")[0];
        assert!(milk.my_day && milk.subtasks[0].done);
        // Read once: a second time adds nothing.
        again.take_local(Some(&file), true, today());
        assert_eq!(again.local_count(), 2);
        // A local list deletes without a hub.
        let gifts = again.lists[1].id;
        assert!(again.list_deletable(gifts));
        assert!(!again.list_deletable(again.lists[0].id));
    }

    #[test]
    fn joined_the_local_tasks_stay_apart_until_moved() {
        let mut board = local_board();
        let list = board.first_list().unwrap();
        let id = board.add("Milk", list, 0, None, false).unwrap();
        board.task_mut(id).unwrap().note = "2 l".into();
        board.task_mut(id).unwrap().tags = vec!["shop".into()];
        board.task_mut(id).unwrap().subtasks.push(Subtask {
            id: String::new(),
            title: "Bag".into(),
            done: false,
        });
        board.hub_welcome(&welcome(), &clock());
        // Kept beside the hub's, never told, and new tasks go to the hub's list.
        assert_eq!(board.local_count(), 1);
        assert_eq!(board.role(LOCAL_SPACE), "owner");
        assert!(!board.only_local());
        assert!(board.changes(1, &clock(), &mut fresh_ids()).is_empty());
        let hub_list = board.first_list().unwrap();
        assert_ne!(hub_list, list);
        assert_eq!(board.list(hub_list).unwrap().hub, "l1");
        assert_ne!(board.own_space().as_deref(), Some(LOCAL_SPACE));
        // Not moved across one at a time.
        assert!(!board.move_to(id, hub_list));
        board.keep_local();
        assert_eq!(board.list(list).unwrap().name, KEPT_LIST);
        // Moved: new tasks in the default list, the local list gone.
        assert_eq!(board.move_local(), Some(1));
        assert!(board.local_lists().is_empty());
        assert_eq!(board.local_file(today()), None);
        let out = board.changes(2, &clock(), &mut fresh_ids());
        let put: Vec<&Value> = out.iter().filter(|m| m["t"] == "task").collect();
        assert_eq!(put.len(), 1);
        let task = &put[0]["task"];
        assert_eq!(task["list_id"], "l1");
        assert_eq!(task["title"], "Milk");
        assert_eq!(task["note"], "2 l");
        assert_eq!(task["tags"], json!(["shop"]));
        assert_eq!(task["subtasks"][0]["title"], "Bag");
        assert!(!task["id"].as_str().unwrap().is_empty());
    }

    #[test]
    fn moving_waits_for_the_hub_and_leaving_keeps_only_this_computer_s() {
        let mut board = local_board();
        let list = board.first_list().unwrap();
        board.add("Milk", list, 0, None, false).unwrap();
        assert_eq!(board.move_local(), None);
        board.hub_welcome(&welcome(), &clock());
        board.hub_gone();
        assert_eq!(board.move_local(), None);
        board.hub_welcome(&welcome(), &clock());
        let hub_tasks = board.tasks.len() - 1;
        assert!(hub_tasks > 0);
        board.hub_left(today());
        assert!(board.only_local());
        assert_eq!(board.tasks.len(), 1);
        assert!(!board.online);
    }
}
