// SPDX-License-Identifier: GPL-3.0-or-later

//! The Tasks window: a planner of its own beside the island, in three zones — the menu of views, lists and the
//! space's boards on the left, the tasks (a list, a board, the calendar) in the middle, the open task on the right.
//! A window of its own, as Settings is, because three zones want room the island's panel doesn't have, it is resized
//! and Alt+Tabbed to like any program, and Esc and Tab work in it as they do in any window. The tasks are the hub's
//! (`planner.rs`, fed by `tasks_hub.rs`): what is changed here goes to the hub and every device, and the hub rings
//! the reminders.

use crate::settings::Panels;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::UI::Composition::{
    CompositionDrawingSurface, CompositionStretch, ContainerVisual, SpriteVisual,
};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, ID2D1DeviceContext5};
use windows::Win32::Graphics::Dwm::{
    DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_F, VK_F2, VK_LEFT, VK_NEXT, VK_PRIOR,
    VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::Result;
use windows_numerics::Vector2;

use super::graphics::Graphics;
use super::icons::Icons;
use super::nav::{self, Push, blocks};
use super::paint::{self, Format, Text, color};
use super::settings_window::{Palette, high_contrast, ring};
use crate::calendar::{self, Day};
use crate::drafts::Place as DraftPlace;
use crate::planner::{
    self, Ask, At, Board, BoardLook, Due, Filter, GroupBy, Kind, Lang, REPEATS, Remind, Repeat,
    Subtask, Theme, View,
};

/// The window as it first opens, and no smaller (pixels at 96 DPI).
pub const SIZE: (f64, f64) = (1180.0, 760.0);
pub const LEAST: (f64, f64) = (520.0, 460.0);

/// The island's strip at the window's top, over the page and the rail.
const BAR: f64 = 62.0;
const PANEL: f64 = 392.0;
/// How far down the window's own buttons reach.
const CAPTION: f64 = 40.0;
/// The middle never narrower than this beside the open task (else the task comes over it); the menu's measures
/// are the navigation's (`nav.rs`), which Settings shares.
const LEAST_MIDDLE: f64 = 420.0;
/// A field's corners, and those of a row under the pointer.
const RADIUS: f64 = 12.0;
/// The line under a field that says what is wrong with what was typed in it.
const WRONG: f64 = 18.0;
/// A dialog's foot: its buttons, and the room under them.
const FOOT: f64 = 52.0;

#[derive(Clone, Copy, Default)]
struct BoardStrip {
    pitch: f64,
    limit: f64,
    track: f64,
    thumb: f64,
}

impl BoardStrip {
    fn new(width: f64, s: f64, count: usize) -> Self {
        let gap = page_view::GAP * s;
        let count = count.max(1) as f64;
        let visible = ((width + gap) / (236. * s + gap)).floor().clamp(1., count);
        let pitch = ((width + gap) / visible).min(410. * s);
        let total = count * pitch - gap;
        let track = (width - 84. * s).max(1.);
        Self {
            pitch,
            limit: if visible == count {
                0.
            } else {
                (total - width).max(0.)
            },
            track,
            thumb: (track * width / total).max(32. * s).min(track),
        }
    }
    fn travel(self) -> f64 {
        (self.track - self.thumb).max(1.)
    }
}

/// How long one page takes to become another.
const FADE_MS: i64 = 200;

/// What the window shows, as far as a change of it comes in softly.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stage {
    view: View,
    side: Side,
    whole: bool,
    over: Option<Over>,
}

/// What the window showed before, over what it shows now.
struct Ghost {
    visual: SpriteVisual,
    surface: RefCell<CompositionDrawingSurface>,
}

impl Ghost {
    fn new(graphics: &Graphics, over: &SpriteVisual) -> Result<Self> {
        let visual = graphics.compositor.CreateSpriteVisual()?;
        visual.SetIsVisible(false)?;
        over.Children()?.InsertAtTop(&visual)?;
        Ok(Self {
            visual,
            surface: RefCell::new(graphics.surface(1, 1)?),
        })
    }
}

/// Something on screen a click or a key can reach.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Hit {
    Scope(usize),
    PersonFilter(usize),
    Destination(u32),
    Browse(bool, usize),
    ResetFilters,
    InviteBoard(u32),
    HubChat,
    /// Files to and from people: the menu's line, and what its window offers.
    Files,
    FilesPress(files_view::Press),
    /// What an assistant asks to do: seen, and answered.
    Approval(approvals_view::Press),
    /// The person's own time on a task.
    Time(time_view::Press),
    /// What a task said before, and the bin.
    Past(past_view::Press),
    Auto(auto_view::Press),
    /// How the open task comes again.
    Repeat(repeat_view::Press),
    /// The person's own routine.
    Routine(routine_view::Press),
    HubChatField,
    HubChatSend,
    HubChatCopy,
    /// Behind an overlay: a click there closes it.
    Scrim,
    Collapse,
    /// The menu's edge, or the open task's: dragged, or moved by the arrows.
    Edge(Wide),
    Nav(View),
    /// What is assigned to the person, a new task, and the person's own menu: in the island.
    Mine,
    NewTask,
    Person,
    /// The open task's menu.
    TaskMenu,
    /// A task in the day's black panel.
    AgendaTask(u32),
    /// A day of the calendar, for that panel.
    CalDay(i64),
    CreateView,
    ListsHead,
    SpacesMenu,
    WorkspaceMenu(usize),
    Workspace(usize),
    PinSpace(usize),
    /// A space one place up (`true`) or down in the person's own menu.
    MoveSpace(usize, bool),
    FoldAll,
    /// Whether the spaces start as they were left.
    KeepOpen,
    ManageSpace(usize),
    /// A space handed over to another of its people.
    HandOver(usize),
    /// Out of a shared space, or off a board shared alone.
    LeaveSpace(usize),
    EmptyList(usize),
    PreviewSpace,
    /// A workspace's menu: deleting it, asked first.
    DeleteSpace(usize),
    /// The tick that says everyone losing the workspace is understood.
    DialogSure,
    Symbol(usize),
    People(usize),
    AddPeople(u32),
    TeamClose,
    /// A person, or an invitation nobody answered, in the window of people; and their page's buttons.
    TeamLine(usize),
    TeamBack,
    MemberRole(bool),
    MemberOut,
    MemberOutYes,
    MemberStay,
    NextHands(usize),
    TeamPage(usize),
    TeamTab(bool),
    BoardTeam(u32),
    InviteRole(bool),
    PickPerson(usize),
    SendInvite,
    ConnectHub,
    NewList,
    NewTeamList(u32),
    NewWorkspace,
    InviteEmail(u32),
    ClaimEmailInvite,
    RefreshInvites,
    AcceptInvite(usize),
    DeclineInvite(usize),
    Search,
    Bell,
    Gear,
    /// Ondaero's Settings, at the foot of the menu: the same window shows them instead.
    AppSettings,
    Quick,
    QuickDay(i64),
    QuickColumn(usize),
    AddColumn,
    Pan(bool),
    Track,
    Thumb,
    /// A board's column, where a card can be dropped.
    Column(usize),
    ColumnHead(usize),
    /// A column's ⋯ on its header, under the pointer: its menu.
    ColumnMenu(usize),
    Check(u32),
    Row(u32),
    /// Its title while it is written over there.
    RowTitle(u32),
    RowMenu(u32),
    CardDay(u32),
    CardDue(u32),
    CardAssign(u32),
    /// A list's ⋯ in the menu, under the pointer: its menu.
    ListMenu(u32),
    /// What the person hid, to be brought back; and what All tasks is made of.
    HiddenMenu,
    InAllMenu,
    /// A shared space hidden; in All tasks, or left out of it.
    HideSpace(usize),
    SpaceInAll(usize),
    /// A row's own delete, beside its ⋯ under the pointer.
    RowDelete(u32),
    Suggest,
    SuggestAdd(u32),
    Look(BoardLook),
    MakeBoard,
    /// The words being typed: kept as Enter does, or let go as Esc does.
    EditSave,
    EditCancel,
    /// The page's title, a list's name: renamed in its place.
    HeadName(u32),
    /// The workspace's name under it: its name changed, by its owner.
    HeadSpace(u32),
    /// The list's ⋯ among its tools.
    FilterButton,
    CalToday,
    CalStep(bool),
    CalPeriod(u8),
    CalAdd,
    CalSlot(i64, u32),
    Close,
    ExpandTask,
    Device(bool),
    DeviceFilter(bool),
    Title,
    Note,
    ListButton,
    DueButton,
    DueClear,
    RemindButton,
    RemindOff,
    RepeatButton,
    MyDayButton,
    PinButton,
    PriorityButton,
    HotButton,
    /// The view in the order made by hand, or by date.
    OwnOrder,
    GroupButton,
    PeriodButton,
    /// The all-day tasks of a day that did not fit in the calendar.
    CalMore(i64),
    /// An address in the open note.
    NoteLink(usize),
    /// The ground the note's tools stand on; a tool; what is done to the table the caret is in.
    NoteBar,
    NoteTool(note_view::Tool),
    NoteTable(crate::note_edit::Table),
    /// The address being put on words: its field, and the two ways out of it.
    NoteAddress,
    NoteAddressSave,
    NoteAddressClose,
    /// On a line of the note: its box ticked, its picture or file opened, taken out, made smaller or larger.
    NoteCheck(usize),
    NoteOpen(usize),
    NoteTake(usize),
    NoteSize(usize, bool),
    /// A picture on the whole window.
    Viewer(note_view::Viewing),
    AssignButton,
    StageButton,
    FileAdd,
    FileOpen(usize),
    /// A page an assistant tied to the open task, and the task taken back from it.
    WorkLink(usize),
    WorkFree,
    FileRemove(usize),
    /// A change the hub did not take: sent again, or the task as it is there.
    SendAgain,
    AsAtHub,
    /// A file on its way: let go, or sent again (its number).
    UploadStop(u64),
    UploadAgain(u64),
    CommentAdd,
    CommentRemove(usize),
    Done,
    SubCheck(usize),
    SubTitle(usize),
    SubRemove(usize),
    SubAdd,
    TagAdd,
    TagRemove(usize),
    /// A task given to Claude Code or Codex.
    Given(give_view::Press),
    Delete,
    Pop(usize),
    /// A day of the month's grid (its number), the month before or after, the time's field.
    PickDate(i64),
    PickMonth(bool),
    PickTime,
    PickMinute(i32),
    PickAllDay,
    PickSave,
    PickCancel,
    DialogYes,
    DialogNo,
    DialogPick(usize),
    DialogField,
    SearchField,
    Found(u32),
    FoundList(u32),
    /// The search goes through the open list only, or through everything.
    SearchHere(bool),
    /// What was written under a task, by its place in what the hub found.
    FoundSaid(usize),
    FeedItem(usize),
    FeedClear,
    ToastUndo,
    ToastClose,
    /// What was typed in a task that is gone, copied.
    ToastCopy,
    /// The bar of several picked tasks.
    Pick(pick_view::Act),
}

impl Hit {
    /// Whether Tab stops on it.
    fn stops(self) -> bool {
        !matches!(
            self,
            Hit::Scrim
                | Hit::Track
                | Hit::Thumb
                | Hit::ColumnHead(_)
                | Hit::Column(_)
                | Hit::CalSlot(..)
                | Hit::NoteBar
                | Hit::NoteAddress
                | Hit::Viewer(note_view::Viewing::Picture)
        )
    }
}

/// The text being typed, and into what.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Edit {
    HubChat,
    Quick,
    QuickDay(i64),
    QuickColumn(usize),
    Column,
    /// A column's new name, typed where its name was.
    RenameColumn(usize),
    Title,
    /// A task's title, typed where it is in its row or card.
    RowTitle(u32),
    Note,
    NewList,
    NewTeamList(u32),
    /// A list's new name, typed where its name was.
    RenameList(u32),
    /// The same, typed in the page's title.
    HeadName(u32),
    NewWorkspace,
    InviteEmail(u32),
    ClaimEmailInvite,
    Subtask,
    RenameStep(usize),
    Tag,
    Search,
    Dialog,
    /// The time in the date and time picker.
    PickTime,
    Comment,
}

/// What is typed in a column, its column now `at` (none: deleted): a new card goes on in the first one, where the
/// deleted column's cards go; a name goes with its column.
fn in_column(edit: Edit, at: Option<usize>) -> Option<Edit> {
    match edit {
        Edit::QuickColumn(_) => Some(Edit::QuickColumn(at.unwrap_or(0))),
        Edit::RenameColumn(_) => at.map(Edit::RenameColumn),
        _ => Some(edit),
    }
}

/// A small menu by what opened it.
#[derive(Debug, Clone, PartialEq)]
enum PopKind {
    /// The person's own: files, theme, settings.
    Person,
    Spaces,
    Workspace(String),
    Remind,
    Due,
    List,
    Repeat,
    Tag,
    /// How important a task is.
    Priority(u32),
    PickPriority,
    Row(u32),
    /// A list's own menu (a right click on it in the menu).
    ListMenu(u32),
    Hidden,
    /// The spaces and lists All tasks is made of.
    InAll,
    /// A board's column's menu (its header's ⋯, or a right click on it).
    ColumnMenu(usize),
    Filter,
    /// What the rows are grouped by.
    Groups,
    /// How a list is sorted.
    Sort,
    /// How many days a list's calendar shows.
    Period,
    /// What can be set of the page in sight (the gear).
    Page,
    Stage,
    Assign,
    /// A day for all the picked tasks, and where they go.
    PickDue,
    PickMove,
}

/// What a board column's menu offers.
#[derive(Debug, Clone, Copy, PartialEq)]
enum ColumnAction {
    /// To stand there among the others.
    To(usize),
    Rename,
    Delete,
}

/// How important a task may be, in words.
const PRIORITIES: [(Option<u8>, &str); 5] = [
    (Some(0), "Urgent"),
    (Some(1), "High"),
    (Some(2), "Normal"),
    (Some(3), "Low"),
    (None, "No priority"),
];

/// What a task's menu offers.
#[derive(Debug, Clone, Copy, PartialEq)]
enum RowAction {
    Done,
    Open,
    Rename,
    MyDay,
    Pin,
    Due(Day),
    NoDue,
    Evening,
    /// Shown by itself once a device is unlocked: the tag that says so.
    Device(&'static str),
    Shift(bool),
    Priority,
    Hot,
    /// Several tasks picked, this one first.
    Several,
    /// To it on the web.
    Link,
    Delete,
}

impl RowAction {
    /// The group it stands in: a line parts one from the next.
    fn group(self) -> u8 {
        match self {
            Self::Open | Self::Rename | Self::Done | Self::MyDay | Self::Pin => 0,
            Self::Due(_) | Self::NoDue => 1,
            Self::Evening | Self::Device(_) => 2,
            Self::Shift(_) | Self::Priority | Self::Hot => 3,
            Self::Several | Self::Link | Self::Delete => 4,
        }
    }
}

/// What a list's menu offers.
#[derive(Debug, Clone, Copy, PartialEq)]
enum ListAction {
    Rename,
    /// Its workspace's name.
    RenameSpace,
    ClearDone,
    Pin,
    Unpin,
    Up,
    Down,
    Hide,
    BringBack,
    LeaveOut,
    ShowInAll,
    Automations,
    Delete,
}

/// What the gear offers on a page.
#[derive(Debug, Clone, Copy, PartialEq)]
enum PageAction {
    ShowDone,
    /// The view Tasks opens on.
    Start,
    Suggestions,
    Period(u8),
    Filter,
    InAll,
    ClearDone,
    RenameView(u32),
    DeleteView(u32),
    List(ListAction),
}

impl ListAction {
    fn words(self) -> &'static str {
        match self {
            Self::Rename => "Rename list",
            Self::RenameSpace => "Workspace name\u{2026}",
            Self::ClearDone => "Clear completed\u{2026}",
            Self::Pin => "Pin at the top",
            Self::Unpin => "Unpin",
            Self::Up => "Move up",
            Self::Down => "Move down",
            Self::Hide => "Hide from me",
            Self::BringBack => "Bring back to the menu",
            Self::LeaveOut => "Leave out of All tasks",
            Self::ShowInAll => "Show in All tasks",
            Self::Automations => "Automations\u{2026}",
            Self::Delete => "Delete list\u{2026}",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Pop {
    kind: PopKind,
    /// Where it opens: below this rect.
    under: [f64; 4],
    /// What Esc gives the focus back to.
    from: Option<Hit>,
}

/// The calendar's page of a month: six weeks.
const MONTH: u8 = 42;
/// How many days the calendar can show, and their names.
const PERIODS: [(u8, &str); 4] = [(1, "Day"), (3, "3 days"), (7, "Week"), (MONTH, "Month")];

/// Choosing a date and time: for the due date (a time optional) or the reminder.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Picker {
    remind: bool,
    /// The last day of a repeat, without a time.
    until: bool,
    day: Day,
    minute: Option<u32>,
    /// A day of the month its grid shows.
    month: Day,
    /// What is typed as the time isn't one.
    wrong: bool,
}

impl Picker {
    fn new(remind: bool, day: Day, minute: Option<u32>) -> Self {
        Self {
            remind,
            until: false,
            day,
            minute,
            month: day,
            wrong: false,
        }
    }

    fn go(&mut self, day: Day) {
        (self.day, self.month) = (day, day);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Dialog {
    ManageSpace,
    DeleteSpace,
    LeaveSpace,
    /// A new owner for a space, or the offer that waits for an answer.
    HandOver,
    EmptyList,
    /// A list and its tasks, for everyone in its space: the one delete that asks first (it can't be undone).
    DeleteList(u32),
    /// The done tasks of a view, all at once.
    ClearDone(View),
    /// A task's file, by its place, for everyone who sees the task.
    DeleteFile(u32, usize),
    /// One's own comment on a task, for everyone who sees it.
    DeleteComment(u32),
    /// How long a forgotten timer's work really was: it stops (`true`) or pauses.
    WorkedTime(bool),
    CreateView,
    /// A new task on a day (and at a time) from the calendar: its title asked for.
    NewTask(Due),
    /// A board's column that has tasks: they go to the first other column.
    DeleteColumn(u32, usize),
    /// Another name for a view of one's own.
    RenameView(u32),
    /// A board with no columns yet: its first column's name asked for.
    NewColumn(u32),
    /// A task for Claude Code or Codex: which, in what folder, and what it is told.
    Give(u32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Over {
    Team(u32),
    Files,
    Approvals,
    Time,
    Past,
    Auto,
    Repeat,
    Routine,
    HubChat,
    Pop,
    Picker,
    Dialog,
    Search,
    Feed,
    /// A picture of the open task on the whole window.
    Viewer,
}

/// What the right of the window shows.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Side {
    Nothing,
    Task(u32),
    Suggestions,
}

#[path = "hub_chat.rs"]
mod hosted_chat;

#[path = "approvals_view.rs"]
mod approvals_view;
#[path = "auto_view.rs"]
mod auto_view;
#[path = "past_view.rs"]
mod past_view;
#[path = "repeat_view.rs"]
pub(super) mod repeat_view;
#[path = "routine_view.rs"]
pub(super) mod routine_view;
#[path = "search_view.rs"]
mod search_view;
#[path = "time_view.rs"]
pub(super) mod time_view;
#[path = "work_view.rs"]
mod work_view;

#[path = "files_view.rs"]
mod files_view;

#[path = "give_view.rs"]
pub(super) mod give_view;

#[path = "drag_view.rs"]
pub(super) mod drag_view;
/// A task's note: its words, tools, pictures and files.
#[path = "note_view.rs"]
mod note_view;
/// The page: lists, a board, the week, the calendar.
#[path = "owner_view.rs"]
mod owner_view;
#[path = "people_view.rs"]
mod people_view;
#[path = "spoken_view.rs"]
mod spoken_view;

#[path = "page_view.rs"]
pub(super) mod page_view;
/// Several tasks at once.
#[path = "pick_view.rs"]
mod pick_view;
/// What is round the page: the island, the rail, the person's menu.
#[path = "shell_view.rs"]
mod shell_view;
pub(super) use shell_view::tell_island;
/// The open task.
#[path = "task_view.rs"]
mod task_view;

use drag_view::{Held, Zone};

/// What an edge makes wider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wide {
    Menu,
    Task,
}

/// An edge held: how wide it was, before the scale, and what was kept.
#[derive(Debug, Clone, Copy)]
struct Widening {
    edge: Wide,
    from: f64,
    kept: Panels,
}

struct ColumnDrag {
    list: u32,
    from: usize,
    // Invalidate a gesture if another client edited the columns mid-drag.
    original: Vec<planner::Column>,
    active: bool,
}

pub const COLUMN_TIMER: usize = 991;
/// Letters typed in a menu sooner than this after each other are one word.
const MENU_TYPING: Duration = Duration::from_millis(1000);
/// The pointer rested on a thing: what it does is said (`TasksWindow::explain`).
pub const REST_TIMER: usize = 993;
const REST: u32 = 600;

/// How many pages Back remembers.
const SPOTS: usize = 50;

/// A page as it was left.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Spot {
    page: (View, bool),
    scroll: f64,
    pan: f64,
}

pub struct TasksWindow {
    hub_chat: hosted_chat::Chat,
    hub_chat_scroll: f64,
    hub_chat_limit: Cell<f64>,
    files: files_view::State,
    asked: approvals_view::State,
    timed: time_view::State,
    past: past_view::State,
    found: search_view::State,
    auto: auto_view::State,
    repeats: repeat_view::State,
    routine: routine_view::State,
    give: give_view::State,
    pub hwnd: HWND,
    /// Settings were asked for (the menu's foot): the window shows them instead, once Isle has the click.
    pub wants_settings: bool,
    /// Windows' own dialog asked for, shown once the app is free (settings_asks.rs).
    pub wants_pick: Option<Pick>,
    /// And on its Tasks page (the gear in Tasks' top bar).
    /// Asked for in the page's menu, and kept with the settings: done tasks shown, the view Tasks opens on.
    pub wants_start: Option<View>,
    /// The window's theme, chosen in the person's menu.
    pub wants_theme: Option<Theme>,
    /// The events of the days shown in black, as the calendars have them.
    agenda: Vec<(Day, Vec<page_view::Event>)>,
    /// The calendar's day pressed.
    cal_day: Option<Day>,
    /// Where the page's blocks start, as last drawn.
    block_top: Cell<f64>,
    /// How far a menu longer than the window is scrolled, and how far it can be.
    pop_scroll: f64,
    most_pop: Cell<f64>,
    /// Where it is as drawn, and what was typed to find one of its items.
    pop_at: Cell<f64>,
    pop_typed: Option<(String, Instant)>,
    visual: SpriteVisual,
    surface: RefCell<CompositionDrawingSurface>,
    /// What was shown before, over it, going as what is shown now comes (`fade`).
    ghost: Ghost,
    size: (u32, u32),
    mica: bool,
    icons: Icons,
    board: Board,
    view: View,
    collapsed: bool,
    /// In a narrow window the menu shows its icons; opened, it comes over the middle.
    menu_over: bool,
    /// How wide the menu and the open task are.
    panels: Panels,
    widening: Option<Widening>,
    /// The last press on an edge, for a second one.
    edge_click: Option<(Instant, Wide)>,
    lists_open: bool,
    /// The spaces turned from how they start: folded with the person's own menu, unfolded with an older hub.
    turned: std::collections::HashSet<String>,
    /// Whose menu `turned` is for.
    menu_of: Option<String>,
    people: Option<String>,
    board_only: bool,
    inviting: Option<String>,
    recipient: Option<String>,
    team_page: usize,
    team_adding: bool,
    /// Whose page is open in the window of people, and whether taking them out is asked about there.
    team_open: Option<people_view::Opened>,
    team_out: bool,
    heir_page: usize,
    /// What was mailed for this space and not answered, and the question to the hub about it.
    mailed: Vec<people_view::Mailed>,
    mailed_ask: Option<String>,
    /// What to say once the hub agrees to what was asked of it.
    team_said: Option<String>,
    read_only: bool,
    pub wants_devices: bool,
    side: Side,
    expanded: bool,
    row_click: Option<(Instant, u32, f64, f64)>,
    /// A click on a column's name: a second one there renames it.
    head_click: Option<(Instant, usize, f64, f64)>,
    /// What the task was opened from: the focus goes back there when it closes.
    opened_from: Option<Hit>,
    over: Option<Over>,
    pop: Option<Pop>,
    /// What opened the dialog or the picture: it gets the focus back.
    over_from: Option<Hit>,
    picker: Option<Picker>,
    dialog: Option<Dialog>,
    dialog_pick: usize,
    dialog_sure: bool,
    edit: Option<Edit>,
    /// The workspace being created, by its request's id, and since when.
    creating_workspace: Option<(String, Instant)>,
    high_surrogate: Option<u16>,
    deleting_column: Option<String>,
    managed_space: serde_json::Value,
    team_request: Option<(String, &'static str, Instant)>,
    text: String,
    /// The caret and what is selected in `text`, with what Ctrl+Z brings back.
    caret: crate::typing::Caret,
    /// Words under a field that was asked of in vain ("Type a title first").
    error: Option<(Edit, &'static str)>,
    /// A word at the foot of the middle, gone with the next click.
    toast: Option<String>,
    /// The toast that says something went wrong: red, and there until it is closed or the next click.
    failed: Option<String>,
    /// What was being typed in a task that went away meanwhile, to copy.
    lost: Option<Lost>,
    /// Since when the hub is out of reach.
    cut_since: Cell<Option<Instant>>,
    /// The toast last drawn, and until when it stays.
    toast_seen: std::cell::RefCell<Option<(String, Instant)>>,
    /// Where the message in sight is.
    toast_at: std::cell::Cell<[f64; 4]>,
    /// The file asked about before it is deleted: its id and name.
    deleting: Option<(String, String)>,
    /// The toast says that what was typed does not fit: it goes once the words get shorter.
    cut: Option<String>,
    /// Where the caret was drawn, for an input method's window.
    caret_at: Cell<Option<[f64; 4]>>,
    /// Deletes that can be undone a while (the newest shows with its Undo).
    undos: planner::Undos,

    step_id: String,
    /// The hub's id of the column being typed in: its place among the others may change meanwhile.
    edit_column: String,
    filter: Filter,
    /// Only tasks with this tag.
    tag: Option<String>,
    /// What narrows besides them (views.rs).
    more: crate::views::More,
    /// How the other pages were left: each has a filter of its own, while the program runs.
    sifts: HashMap<View, Sift>,
    /// The list in sight as it was last known: itself, its space, and both their names.
    place: Option<Place>,
    /// The space this person leaves or deletes here: they are not told that it is gone.
    leaving: Option<String>,
    /// What the rows of a list are grouped by, where it is not when they are due (`Board::list_key`).
    pub groupings: std::collections::BTreeMap<String, GroupBy>,
    /// What people of this computer saved of All tasks under a name (`own_views`: this person's).
    pub saved: Vec<planner::SavedView>,
    /// Which pages were told to show their done tasks or not, and whose choice it is.
    pages_done: HashMap<String, bool>,
    pages_of: Option<String>,
    /// The pages Back and Forward come to, the nearest last.
    behind: Vec<Spot>,
    ahead: Vec<Spot>,
    // None includes all workspaces. An empty id denotes personal lists.
    scope: Option<String>,
    // Empty person id denotes unassigned tasks.
    assignee: Option<String>,
    destination: Option<u32>,
    pages: [usize; 2],
    period: u8,
    cal_start: Day,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    press_at: (f64, f64),
    dragging: Option<Held>,
    /// Where what is dragged can be let go, as last drawn.
    zones: RefCell<Vec<([f64; 4], Zone)>>,
    /// The open task's panel, as last drawn.
    panel_rect: Cell<[f64; 4]>,
    /// The task files held over the window would go to.
    file_over: Option<u32>,
    /// They are over its note.
    file_note: bool,
    /// The note being typed in, and as last drawn: where a click puts the caret.
    pad: Option<crate::note_edit::NoteEdit>,
    noted: note_view::Shown,
    /// An address is being put on the note's words (typed in `text`).
    note_link: bool,
    /// How far across Up and Down keep to.
    note_goal: Option<f64>,
    /// The last press on the note's words: when, where, and how many there were at once.
    note_click: Option<(Instant, f64, f64, u8)>,
    /// What was last copied from a note, as it looked, with its plain words.
    pad_copy: Option<(String, crate::note_edit::Piece)>,
    /// The note as its task had it when `pad` was opened or last kept.
    pad_from: String,
    /// What the field being typed in held at first.
    edit_from: String,
    viewer: note_view::Viewer,
    /// What the window showed when it was last drawn: another page comes in softly.
    stage: Cell<Option<Stage>>,
    /// The note's words are being selected with the pointer.
    selecting: bool,
    column_drag: Option<ColumnDrag>,
    /// The pointer has rested on one thing long enough to say what it does.
    rested: bool,
    pointer: (f64, f64),
    focus: Option<Hit>,
    /// Its place among all Tab stops on, as last drawn: once it is gone (a task done), the keyboard goes on from there.
    focus_at: Cell<usize>,
    ringed: bool,
    scroll: f64,
    pan: Cell<f64>,
    strip: Cell<BoardStrip>,
    strip_top: Cell<f64>,
    /// The cards added since the board was opened: first in their column, under where they were typed.
    fresh: Vec<u32>,
    /// The tasks picked to be changed at once; none while that is not going on.
    picked: Option<std::collections::BTreeSet<u32>>,
    pan_start: f64,
    menu_scroll: f64,
    /// How far the open task is scrolled, and how far it can be.
    panel_scroll: f64,
    most_panel: Cell<f64>,
    /// The same of its second column (what is set of it, and the comments), and where that is.
    talk_scroll: f64,
    most_talk: Cell<f64>,
    talk_rect: Cell<[f64; 4]>,
    most_scroll: Cell<f64>,
    most_menu: Cell<f64>,
    targets: RefCell<Vec<([f64; 4], Hit)>>,
    /// Where the overlay's own targets start: Tab keeps within them.
    modal_from: Cell<usize>,
    /// What stood over the page as a screen reader was last told of it: what opens since is said.
    said_over: RefCell<Option<String>>,
    /// The troubles and states it was told of then.
    said_heeds: RefCell<Vec<String>>,
    /// All it was told of so far, for a test.
    #[cfg(test)]
    said_news: RefCell<Vec<String>>,
    theme_dark: Option<bool>,
    /// A letter that comes after a key Tasks took (N), not typed.
    swallow_char: bool,
    /// What a screen reader was told last.
    #[cfg(test)]
    spoken: RefCell<Vec<super::spoken::Node>>,
    /// The clock as last drawn: 12-hour or not.
    twelve: Cell<bool>,
}

fn now() -> At {
    let (day, hour, minute, ..) = calendar::civil(super::calendar::now_wall());
    At::new(day, hour, minute)
}

/// A moment from the hub (ms UTC) on the clock here.
fn at_of_ms(ms: i64) -> Option<At> {
    let wall = super::calendar::wall_at_ms(ms)?;
    let (day, hour, minute, ..) = calendar::civil(wall);
    Some(At::new(day, hour, minute))
}

/// The day of a moment (ms UTC) on the clock here.
pub(super) fn day_of_ms(ms: i64) -> Option<Day> {
    at_of_ms(ms).map(|at| at.day)
}

/// A file's size in words: "740 KB", "3.2 MB".
fn size_words(size: u64) -> String {
    const KB: f64 = 1024.0;
    let size = size as f64;
    if size < KB {
        format!("{size} B")
    } else if size < KB * KB {
        format!("{:.0} KB", size / KB)
    } else {
        format!("{:.1} MB", size / KB / KB)
    }
}

/// What is picked in Windows' own dialog, and what for.
pub(super) enum Pick {
    /// A file for a task; in its note (`true`).
    Attach(u32, bool),
    /// A file to send to a person: their id and name.
    Send(String, String),
    /// The folder an assistant works in.
    Folder,
}

impl Pick {
    /// Shows the dialog, which runs its own loop of messages.
    pub(super) fn ask(&self, owner: HWND) -> Option<std::path::PathBuf> {
        match self {
            Self::Folder => pick_folder(owner),
            _ => pick_kind_of_file(owner, None),
        }
    }
}

/// A folder, in Windows' own dialog.
fn pick_folder(owner: HWND) -> Option<std::path::PathBuf> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
    };
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog
            .SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
            .ok()?;
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path.map(std::path::PathBuf::from)
    }
}

/// A file picked in Windows' own Open dialog, if one was; with `only`, showing only files of a kind: its name and its pattern ("*.exe").
pub(super) fn pick_kind_of_file(
    owner: HWND,
    only: Option<(&str, &str)>,
) -> Option<std::path::PathBuf> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
    };
    use windows::core::{HSTRING, PCWSTR};
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog
            .SetOptions(options | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM)
            .ok()?;
        if let Some((name, pattern)) = only {
            let (name, pattern) = (HSTRING::from(name), HSTRING::from(pattern));
            let spec = COMDLG_FILTERSPEC {
                pszName: PCWSTR(name.as_ptr()),
                pszSpec: PCWSTR(pattern.as_ptr()),
            };
            let _ = dialog.SetFileTypes(&[spec]);
        }
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path.map(std::path::PathBuf::from)
    }
}

/// Where to save a file, in Windows' own Save dialog, which asks before it replaces one; `name` is offered.
pub(super) fn name_a_file(
    owner: HWND,
    (kind, pattern): (&str, &str),
    name: &str,
) -> Option<std::path::PathBuf> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FileSaveDialog, IFileSaveDialog,
        SIGDN_FILESYSPATH,
    };
    use windows::core::{HSTRING, PCWSTR};
    unsafe {
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog
            .SetOptions(options | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM)
            .ok()?;
        let extension = HSTRING::from(pattern.trim_start_matches("*."));
        let (kind, pattern) = (HSTRING::from(kind), HSTRING::from(pattern));
        let spec = COMDLG_FILTERSPEC {
            pszName: PCWSTR(kind.as_ptr()),
            pszSpec: PCWSTR(pattern.as_ptr()),
        };
        dialog.SetFileTypes(&[spec]).ok()?;
        dialog.SetDefaultExtension(&extension).ok()?;
        dialog.SetFileName(&HSTRING::from(name)).ok()?;
        dialog.Show(Some(owner)).ok()?;
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path.map(std::path::PathBuf::from)
    }
}

pub(super) fn lang() -> Lang {
    if super::ru::on() { Lang::Ru } else { Lang::En }
}

/// How tall a dialog is: its title, its words under it, what it asks for, and its buttons.
/// What leaving a space or a board shared alone is called, and what it does.
fn leave_words(space: &str) -> (&'static str, &'static str, &'static str) {
    if space.starts_with("board:") {
        (
            "Leave board",
            "You will no longer see \u{201C}{place}\u{201D}.",
            "It disappears from all your devices. Everyone else keeps everything, but tasks are no longer assigned to you. \
             Only a new invitation brings you back.",
        )
    } else {
        (
            "Leave workspace",
            "You will no longer be a member of \u{201C}{place}\u{201D}.",
            "Its lists disappear from all your devices. Everyone else keeps everything, but tasks are no longer assigned \
             to you. Only a new invitation brings you back.",
        )
    }
}

fn dialog_height(title: f64, words: f64, content: f64, s: f64) -> f64 {
    let gap = if content > 0.0 { 12.0 + 14.0 } else { 22.0 };
    20.0 * s + title + 8.0 * s + words + gap * s + content + FOOT * s
}

/// Where a message `wide` pixels wide goes: in the middle of the page (`left` to `right`), at least 16 from either
/// edge of the window (`window` wide), and no wider than that leaves. Its left, and its width.
fn toast_place(left: f64, right: f64, window: f64, wide: f64, s: f64) -> (f64, f64) {
    let edge = 16.0 * s;
    let wide = wide.min(window - 2.0 * edge);
    let x = left + (right - left - wide) / 2.0;
    (x.clamp(edge, (window - edge - wide).max(edge)), wide)
}

fn inside(r: [f64; 4], x: f64, y: f64) -> bool {
    x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3]
}

const SYMBOLS: [&str; 8] = ["🚀 ", "📌 ", "🎨 ", "💻 ", "📦 ", "💡 ", "🔥 ", "✅ "];

fn tr(words: &str) -> String {
    super::ru::tr(words).into_owned()
}

const GONE: &str = "This task was deleted or is not open to your account";

/// What was typed in a task that is gone, and what is said of that.
struct Lost {
    text: String,
    whose: String,
    words: String,
    until: Instant,
}

/// How long it is offered.
const LOST_FOR: std::time::Duration = std::time::Duration::from_secs(60);

/// What a toast says of a task done, or open again.
/// A reminder before the due time, in words.
fn before_words(minutes: u32) -> String {
    match minutes {
        0 => tr("When it is due"),
        30 => tr("30 minutes before"),
        60 => tr("An hour before"),
        1440 => tr("A day before"),
        m if m.is_multiple_of(1440) => {
            tr("{n} days before").replace("{n}", &(m / 1440).to_string())
        }
        m if m.is_multiple_of(60) => tr("{n} h before").replace("{n}", &(m / 60).to_string()),
        m => tr("{n} min before").replace("{n}", &m.to_string()),
    }
}

fn finished_words(done: bool, title: &str, next: Option<Day>) -> String {
    let what = if done { "Completed" } else { "Open again" };
    let quoted = |title: &str| format!("{} \u{201C}{title}\u{201D}", tr(what));
    match next {
        Some(day) if done => {
            let day = repeat_view::said_day(day, now().day);
            // A long title would leave no room for the day.
            let words = match title.char_indices().nth(40) {
                Some((end, _)) => quoted(&format!("{}\u{2026}", title[..end].trim_end())),
                None => quoted(title),
            };
            format!("{words}. {}", tr("Next: {day}").replace("{day}", &day))
        }
        _ => quoted(title),
    }
}

/// How long a workspace request waits for the hub's answer, as Hub chat's do; then it is given up
/// (`TasksWindow::team_expired`, on `TEAM_TIMER`).
const TEAM_WAIT: Duration = Duration::from_secs(45);
/// The main window's timer for the wait above.
pub const TEAM_TIMER: usize = 98;
/// When the newest delete can no longer be undone (its delete then goes to the hub).
pub const UNDO_TIMER: usize = 97;
/// The open note kept a moment after the last letter (`TasksWindow::keep_note`).
pub const NOTE_TIMER: usize = 96;
/// An agent's time on a task is over: drawn again without it.
pub const HOLDER_TIMER: usize = 992;
/// For the moment when the hub has been out of reach long enough to say so.
pub const CUT_TIMER: usize = 995;
/// Not for a start or a short break, which would move the page and back.
const CUT_FOR: std::time::Duration = std::time::Duration::from_secs(3);

fn team_pages(count: usize, space: f64, requested: usize) -> (usize, usize, usize) {
    let reserve = if count as f64 * 42. > space { 36. } else { 0. };
    let per = (((space - reserve) / 42.).floor() as usize).max(1);
    let pages = count.div_ceil(per).max(1);
    (requested.min(pages - 1), pages, per)
}

fn candidates<'a>(board: &'a Board, space: &str) -> Vec<&'a planner::Member> {
    let mut seen = std::collections::HashSet::from([board.me.0.as_str()]);
    seen.extend(
        board
            .members
            .iter()
            .filter(|m| m.space == space)
            .map(|m| m.person.as_str()),
    );
    board
        .members
        .iter()
        .filter(|m| {
            !m.space.starts_with("board:") && !m.person.is_empty() && seen.insert(m.person.as_str())
        })
        .collect()
}

/// Who invites this person and where.
pub(super) fn invite_words(invite: &crate::invites::Invite) -> String {
    let words = match (invite.inviter.is_empty(), invite.board) {
        _ if invite.owner => "{name} offers to make you the owner of \u{201C}{place}\u{201D}",
        (true, false) => "You are invited to \u{201C}{place}\u{201D}",
        (true, true) => "You are invited to the board \u{201C}{place}\u{201D}",
        (false, false) => "{name} invites you to \u{201C}{place}\u{201D}",
        (false, true) => "{name} invites you to the board \u{201C}{place}\u{201D}",
    };
    tr(words)
        .replace("{name}", &invite.inviter)
        .replace("{place}", &invite.place)
}

fn member_role(role: &str) -> &'static str {
    match role {
        "owner" => "Owner",
        "editor" => "Can edit",
        _ => "View only",
    }
}

/// Input guard only, refusing what the hub refuses (`invite_mail_address` in ondaero-hub, on the trimmed address):
/// at most 254 bytes, a local part of 1 to 64 of the atom's characters with no dot first, last or twice, and a
/// domain of dotted labels of letters, digits and inner hyphens. The hub still decides, without saying whether
/// anyone has the address.
fn email_looks_valid(address: &str) -> bool {
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    address.len() <= 254
        && !local.is_empty()
        && local.len() <= 64
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && local
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".!#$%&'*+-/=?^_`{|}~".contains(&c))
        && domain.contains('.')
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}

#[cfg(test)]
#[test]
fn invite_email_form_rejects_names_ids_and_malformed_addresses() {
    assert!(email_looks_valid("Teammate+shop@example.test"));
    assert!(email_looks_valid("first.last@sub.example-mail.test"));
    let long_local = format!("{}@example.test", "a".repeat(65));
    let long_label = format!("a@{}.test", "b".repeat(64));
    let long_address = format!("a@{}.test", vec!["c".repeat(60); 5].join("."));
    for bad in [
        "Teammate",
        "1029384756abcdff",
        "name@@example.test",
        "@example.test",
        "a@.test",
        "a b@example.test",
        "first..last@example.test",
        ".first@example.test",
        "last.@example.test",
        "a@example..test",
        "a@-example.test",
        "a@example-.test",
        "a@localhost",
        "a\r\nBcc: x@example.test",
        "a@example.test\r\n",
        "a\u{e9}@example.test",
        "a@ex_ample.test",
        long_local.as_str(),
        long_label.as_str(),
        long_address.as_str(),
    ] {
        assert!(!email_looks_valid(bad), "{bad:?}");
    }
}

fn mail_pending_label(op: &str) -> Option<&'static str> {
    match op {
        "board_invite_create" | "invite_create" => Some("Sending invitation…"),
        "invite_email" => Some("Waiting for the hub to queue the invitation…"),
        "invite_email_claim" => Some("Checking the invitation code…"),
        _ => None,
    }
}

#[cfg(test)]
#[test]
fn email_invite_pending_labels_distinguish_queueing_from_claiming() {
    assert_eq!(
        mail_pending_label("invite_email"),
        Some("Waiting for the hub to queue the invitation…")
    );
    assert_eq!(
        mail_pending_label("invite_email_claim"),
        Some("Checking the invitation code…")
    );
    assert_eq!(mail_pending_label("invites_list"), None);
}

impl TasksWindow {
    /// Tasks in Ondaero's window `hwnd`, drawn in a visual of its own under `root` (the window's, which Settings
    /// shares).
    pub fn new(
        hwnd: HWND,
        graphics: &Graphics,
        board: Board,
        root: &ContainerVisual,
    ) -> Result<Self> {
        unsafe {
            let _ = DwmExtendFrameIntoClientArea(
                hwnd,
                &MARGINS {
                    cxLeftWidth: -1,
                    cxRightWidth: -1,
                    cyTopHeight: -1,
                    cyBottomHeight: -1,
                },
            );
        }
        let surface = graphics.surface(1, 1)?;
        let visual = graphics.compositor.CreateSpriteVisual()?;
        let brush = graphics
            .compositor
            .CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        visual.SetBrush(&brush)?;
        root.Children()?.InsertAtTop(&visual)?;
        let ghost = Ghost::new(graphics, &visual)?;
        let today = now().day;
        let view = board.prefs.start_view;
        let week = planner::week_of(today, board.prefs.week_start);
        let mut window = Self {
            hub_chat: hosted_chat::Chat::default(),
            hub_chat_scroll: 0.0,
            hub_chat_limit: Cell::new(0.0),
            files: files_view::State::default(),
            asked: approvals_view::State::default(),
            timed: time_view::State::default(),
            past: past_view::State::default(),
            found: search_view::State::default(),
            auto: auto_view::State::default(),
            repeats: repeat_view::State::default(),
            routine: routine_view::State::default(),
            hwnd,
            wants_settings: false,
            wants_pick: None,
            wants_start: None,
            wants_theme: None,
            agenda: Vec::new(),
            cal_day: None,
            block_top: Cell::new(BAR),
            pop_scroll: 0.0,
            most_pop: Cell::new(0.0),
            pop_at: Cell::new(0.0),
            pop_typed: None,
            cut: None,
            caret_at: Cell::new(None),
            visual,
            surface: RefCell::new(surface),
            ghost,
            size: (1, 1),
            mica: false,
            icons: Icons::window(),
            board,
            view,
            collapsed: false,
            menu_over: false,
            panels: Panels::default(),
            widening: None,
            edge_click: None,
            lists_open: true,
            turned: Default::default(),
            menu_of: None,
            people: None,
            board_only: false,
            inviting: None,
            recipient: None,
            team_page: 0,
            team_adding: false,
            team_open: None,
            team_out: false,
            heir_page: 0,
            mailed: Vec::new(),
            mailed_ask: None,
            team_said: None,
            read_only: false,
            wants_devices: false,
            side: Side::Nothing,
            expanded: false,
            row_click: None,
            head_click: None,
            opened_from: None,
            over: None,
            pop: None,
            over_from: None,
            picker: None,
            dialog: None,
            dialog_pick: 0,
            dialog_sure: false,
            edit: None,
            creating_workspace: None,
            high_surrogate: None,
            deleting_column: None,
            managed_space: serde_json::Value::Null,
            team_request: None,
            text: String::new(),
            caret: crate::typing::Caret::default(),
            error: None,
            toast: None,
            failed: None,
            lost: None,
            cut_since: Cell::new(None),
            toast_seen: std::cell::RefCell::default(),
            toast_at: std::cell::Cell::default(),
            deleting: None,
            undos: planner::Undos::default(),
            give: give_view::State::default(),

            step_id: String::new(),
            edit_column: String::new(),
            filter: Filter::Everything,
            tag: None,
            more: crate::views::More::default(),
            sifts: HashMap::new(),
            place: None,
            leaving: None,
            groupings: Default::default(),
            saved: Vec::new(),
            pages_done: HashMap::new(),
            pages_of: None,
            behind: Vec::new(),
            ahead: Vec::new(),
            scope: None,
            assignee: None,
            destination: None,
            pages: [0; 2],
            period: 7,
            cal_start: week,
            hover: None,
            pressed: None,
            press_at: (0.0, 0.0),
            dragging: None,
            zones: RefCell::default(),
            panel_rect: Cell::default(),
            file_over: None,
            file_note: false,
            pad: None,
            noted: note_view::Shown::default(),
            note_link: false,
            note_goal: None,
            note_click: None,
            pad_copy: None,
            pad_from: String::new(),
            edit_from: String::new(),
            viewer: note_view::Viewer::default(),
            stage: Cell::new(None),
            selecting: false,
            column_drag: None,
            rested: false,
            pointer: (0.0, 0.0),
            focus: None,
            ringed: false,
            scroll: 0.0,
            pan: Cell::new(0.),
            strip: Cell::default(),
            strip_top: Cell::new(0.),
            fresh: Vec::new(),
            picked: None,
            pan_start: 0.,
            menu_scroll: 0.0,
            panel_scroll: 0.0,
            most_panel: Cell::new(0.0),
            talk_scroll: 0.0,
            most_talk: Cell::new(0.0),
            talk_rect: Cell::default(),
            most_scroll: Cell::new(0.0),
            most_menu: Cell::new(0.0),
            targets: RefCell::default(),
            modal_from: Cell::new(0),
            said_over: RefCell::default(),
            said_heeds: RefCell::default(),
            #[cfg(test)]
            said_news: RefCell::default(),
            focus_at: Cell::new(0),
            #[cfg(test)]
            spoken: RefCell::default(),
            theme_dark: None,
            swallow_char: false,
            twelve: Cell::new(true),
        };
        window.theme();
        window.menu_came();
        window.resize(graphics)?;
        Ok(window)
    }

    fn space_open_now(&self, id: &str) -> bool {
        self.turned.contains(id) == self.board.menu.is_some()
    }

    fn open_space(&mut self, id: &str, open: bool) {
        if open == self.board.menu.is_some() {
            self.turned.insert(id.to_owned());
        } else {
            self.turned.remove(id);
        }
        self.keep_open();
    }

    /// What is unfolded now, for the next start.
    fn keep_open(&self) {
        if let Some(person) = &self.menu_of
            && let Some(dir) = super::sync::dir()
        {
            crate::own_menu::save(
                &dir,
                crate::own_menu::FILE,
                person,
                self.turned.iter().cloned().collect(),
            );
        }
    }

    /// The hub said how the person keeps their menu: the spaces start folded, or as they were left.
    pub fn menu_came(&mut self) {
        self.pages_came();
        let whose = self.board.menu.is_some().then(|| self.board.me.0.clone());
        if self.menu_of == whose {
            return;
        }
        self.turned.clear();
        if let Some(menu) = &self.board.menu
            && menu.remember_open
            && let Some(dir) = super::sync::dir()
        {
            self.turned = crate::own_menu::load(&dir, crate::own_menu::FILE, &self.board.me.0)
                .into_iter()
                .collect();
        }
        self.menu_of = whose;
    }

    /// Whether a list of this space is in sight: its folded name says so.
    fn space_here(&self, id: &str) -> bool {
        matches!(self.view, View::List(list) if self.board.list(list).is_some_and(|l| l.space == id))
    }

    fn scale(&self) -> f64 {
        #[cfg(test)]
        if let Some(scale) = super::graphics::pictures::scale() {
            return scale;
        }
        super::frame::scale(self.hwnd)
    }

    /// Light or dark as Tasks' Theme has it: the whole window's (Settings draws in it too).
    fn dark(&self) -> bool {
        nav::set_dark(match self.board.prefs.theme {
            Theme::Auto => None,
            Theme::Light => Some(false),
            Theme::Dark => Some(true),
        });
        nav::dark()
    }

    /// Its title bar and backdrop as the theme has them now.
    pub fn theme(&mut self) {
        let contrast = high_contrast();
        let dark = self.dark() && !contrast;
        self.theme_dark = Some(dark);
        let dark = i32::from(dark);
        unsafe {
            let _ = DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const dark).cast(),
                4,
            );
            let mica = DWMSBT_MAINWINDOW;
            self.mica = DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                (&raw const mica).cast(),
                4,
            )
            .is_ok()
                && !contrast;
        }
        super::settings_window::caption(self.hwnd);
    }

    /// Shown in the window, or kept behind Settings.
    pub fn set_shown(&self, shown: bool) {
        let _ = self.visual.SetIsVisible(shown);
    }

    pub fn resize(&mut self, graphics: &Graphics) -> Result<()> {
        let mut rect = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rect)? };
        let size = (
            (rect.right - rect.left).max(1) as u32,
            (rect.bottom - rect.top).max(1) as u32,
        );
        if size != self.size {
            self.size = size;
            graphics.resize(&self.surface.borrow(), size.0, size.1)?;
            let _ = self.ghost.visual.SetIsVisible(false);
            self.visual.SetSize(Vector2 {
                x: size.0 as f32,
                y: size.1 as f32,
            })?;
        }
        Ok(())
    }

    /// What is shown now stays over the window and fades out, as what is drawn next comes in under it.
    fn fade(&self, graphics: &Graphics) {
        let faded = || -> Result<()> {
            if !super::island::animations_on() || self.size.0 < 2 {
                return Ok(());
            }
            let now = self.surface.borrow().clone();
            let next = self.ghost.surface.replace(now);
            graphics.resize(&next, self.size.0, self.size.1)?;
            self.surface.replace(next);
            let brush = |surface: &CompositionDrawingSurface| -> Result<_> {
                let brush = graphics.compositor.CreateSurfaceBrushWithSurface(surface)?;
                brush.SetStretch(CompositionStretch::None)?;
                Ok(brush)
            };
            let ghost = &self.ghost.visual;
            ghost.SetBrush(&brush(&self.ghost.surface.borrow())?)?;
            self.visual.SetBrush(&brush(&self.surface.borrow())?)?;
            ghost.SetSize(Vector2 {
                x: self.size.0 as f32,
                y: self.size.1 as f32,
            })?;
            ghost.SetIsVisible(true)?;
            let compositor = &graphics.compositor;
            let animation = compositor.CreateScalarKeyFrameAnimation()?;
            let ease = compositor.CreateCubicBezierEasingFunction(
                Vector2 { x: 0.3, y: 0.0 },
                Vector2 { x: 0.3, y: 1.0 },
            )?;
            animation.InsertKeyFrame(0.0, 1.0)?;
            animation.InsertKeyFrameWithEasingFunction(1.0, 0.0, &ease)?;
            animation.SetDuration(windows::Foundation::TimeSpan {
                duration: FADE_MS * 10_000,
            })?;
            ghost.StartAnimation(&windows::core::HSTRING::from("Opacity"), &animation)
        };
        if faded().is_err() {
            let _ = self.ghost.visual.SetIsVisible(false);
        }
    }

    /// The graphics device gone: its icons read again on the new one.
    /// The window or the app going: what is being typed is kept, and what could still be undone is deleted for good.
    pub fn settle(&mut self) {
        self.finish_edit(true);
        let ids = self.undos.drain();
        self.board.release(&ids);
    }

    /// The tasks, for the app to keep while the window is closed.
    pub fn take_board(&mut self) -> Board {
        self.settle();
        std::mem::replace(&mut self.board, Board::empty())
    }

    /// Tasks deleted, an Undo offered for a while instead of asking first; `words` say what was done.
    fn delete_tasks(&mut self, ids: &[u32], words: &str) {
        self.finish_edit(true);
        let gone = self.board.delete_held(ids);
        if gone.is_empty() {
            self.fail(tr("Only those who may change these tasks delete them"));
            return;
        }
        if let Side::Task(id) = self.side
            && gone.iter().any(|t| t.id == id)
        {
            self.side = Side::Nothing;
            self.opened_from = None;
        }
        // The focus on a row that went: the next row, else the field to add one.
        if let Some(Hit::Row(id) | Hit::Check(id) | Hit::RowMenu(id) | Hit::RowDelete(id)) =
            self.focus
            && gone.iter().any(|t| t.id == id)
        {
            self.focus = Some(Hit::Quick);
        }
        let words = if gone.len() > 1 && words == "Task deleted" {
            format!("{} {}", tr("Tasks deleted:"), gone.len())
        } else {
            tr(words)
        };
        self.toast = None;
        self.undos.push(words, gone, Instant::now());
        self.arm_undo_timer();
    }

    /// The newest delete undone (Undo, Ctrl+Z); whether there was one.
    fn undo(&mut self) -> bool {
        let Some(undo) = self.undos.undo(Instant::now()) else {
            return false;
        };
        if !undo.moved.is_empty() {
            let several = undo.moved.len() > 1;
            let mut back = 0;
            for (was, is) in &undo.moved {
                let request = super::tasks_hub::new_id();
                back += usize::from(self.board.move_back(was, is, request));
            }
            self.toast = Some(match back {
                0 => tr("You can no longer change this task"),
                _ if several => format!("{} {back}", tr("Tasks put back as they were:")),
                _ => tr("Put back where it was"),
            });
            self.failed = self.toast.clone().filter(|_| back == 0);
            self.arm_undo_timer();
            return true;
        }
        let back = self.board.restore(undo.tasks);
        self.toast = Some(if back == 0 {
            tr("It was deleted meanwhile")
        } else {
            tr("Restored")
        });
        self.failed = self.toast.clone().filter(|_| back == 0);
        self.arm_undo_timer();
        true
    }

    fn arm_undo_timer(&self) {
        use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
        unsafe {
            let _ = KillTimer(Some(self.hwnd), UNDO_TIMER);
            let now = super::sync::hub_now_ms();
            let unheard = self.board.next_unheard(now).map(|at| {
                let wait = u64::try_from(at - now).unwrap_or(0);
                Instant::now() + std::time::Duration::from_millis(wait)
            });
            let toast = self.toast_seen.borrow().as_ref().map(|(_, until)| *until);
            let lost = self.lost.as_ref().map(|lost| lost.until);
            if let Some(until) = [self.undos.next(), unheard, toast, lost]
                .into_iter()
                .flatten()
                .min()
            {
                let wait = until.saturating_duration_since(Instant::now());
                let ms = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX).max(1);
                SetTimer(Some(self.hwnd), UNDO_TIMER, ms, None);
            }
        }
    }

    /// `HOLDER_TIMER` for the next agent whose time on a task ends.
    pub(super) fn arm_holder_timer(&self) {
        use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
        let now = super::tasks_hub::now_ms();
        unsafe {
            let _ = KillTimer(Some(self.hwnd), HOLDER_TIMER);
            if let Some(until) = self.board.next_release(now) {
                let ms = u32::try_from(until - now).unwrap_or(u32::MAX).max(1);
                SetTimer(Some(self.hwnd), HOLDER_TIMER, ms, None);
            }
        }
    }

    /// The agent on a task, in words, and its mark.
    fn holder_words(&self, task: &planner::Task) -> Option<(String, &'static str)> {
        let held = self.board.holder(task, super::tasks_hub::now_ms())?;
        let words = if held.until_ms.is_none() {
            tr("Assigned: {name}")
        } else {
            tr("{name} is on it")
        };
        Some((
            words.replace("{name}", &held.name),
            planner::CommentAgent::icon_of(&held.name),
        ))
    }

    /// How long a message stays: long enough to read it.
    fn toast_for(words: &str) -> std::time::Duration {
        std::time::Duration::from_millis((2000 + words.chars().count() as u64 * 80).max(6000))
    }

    /// Says what went wrong.
    pub(super) fn fail(&mut self, words: String) {
        self.failed = Some(words.clone());
        self.toast = Some(words);
    }

    /// The message in sight, timed from when it is first drawn; that of a field too full stays with the field, and
    /// what went wrong stays until it is closed.
    fn time_toast(&self) {
        let mut seen = self.toast_seen.borrow_mut();
        let shown = self.toast.as_ref().filter(|words| {
            self.cut.as_ref() != Some(words) && self.failed.as_ref() != Some(words)
        });
        if seen.as_ref().map(|(words, _)| words) != shown {
            *seen = shown.map(|words| (words.clone(), Instant::now() + Self::toast_for(words)));
        }
        drop(seen);
        self.arm_undo_timer();
    }

    /// Whether the message is not to go by itself: the pointer or the focus is on it.
    fn toast_held(&self) -> bool {
        inside(self.toast_at.get(), self.pointer.0, self.pointer.1)
            || matches!(
                self.focus,
                Some(Hit::ToastUndo | Hit::ToastCopy | Hit::ToastClose)
            )
    }

    /// `UNDO_TIMER` came: deletes past their Undo let go (told to the hub), a message read by now gone, a change the
    /// hub should have answered by now; whether anything changed.
    pub(super) fn undo_expired(&mut self) -> bool {
        let now = super::sync::hub_now_ms();
        if self.toast_held() {
            let until = Instant::now() + std::time::Duration::from_secs(2);
            if self.undos.count() > 0 {
                self.undos.hold(until);
            } else if let Some((_, seen)) = self.toast_seen.borrow_mut().as_mut() {
                *seen = until.max(*seen);
            } else if let Some(lost) = &mut self.lost {
                lost.until = until.max(lost.until);
            }
        }
        let unheard = self.board.tasks.iter().any(|t| {
            let id = t.id;
            self.board.unheard(id, now) && !self.board.unheard(id, now - 2000)
        });
        let read = self
            .toast_seen
            .borrow_mut()
            .take_if(|(_, until)| *until <= Instant::now())
            .is_some();
        if read {
            self.toast = None;
        }
        let lost = self.lost.take_if(|lost| lost.until <= Instant::now());
        let before = self.undos.count();
        let ids = self.undos.expire(Instant::now());
        self.board.release(&ids);
        self.arm_undo_timer();
        read || unheard || lost.is_some() || self.undos.count() != before
    }

    fn spaces_actions(&self) -> Vec<(&'static str, Hit)> {
        let mut actions = Vec::new();
        if self.board.teams() {
            if self.creating_workspace.is_none() {
                actions.push(("New workspace", Hit::NewWorkspace));
            }
            actions.push(("Incoming invitations", Hit::RefreshInvites));
            if self.board.email_invites && self.team_request.is_none() {
                actions.push(("Join by code", Hit::ClaimEmailInvite));
            }
        }
        if self.board.menu.is_some() {
            if !self.turned.is_empty() {
                actions.push(("Fold all", Hit::FoldAll));
            }
            actions.push(("Remember open spaces", Hit::KeepOpen));
        }
        actions
    }

    /// What adds a list to the shared space `i`, where this person may.
    fn new_list_in(&self, i: usize) -> Option<Hit> {
        let id = &self.board.shared_spaces().get(i)?.id;
        self.workspace_actions(id)
            .into_iter()
            .map(|(_, hit)| hit)
            .find(|hit| matches!(hit, Hit::NewTeamList(_) | Hit::EmptyList(_)))
    }

    // Resolve the ID again on menu selection: sync may have reordered or removed spaces.
    fn workspace_actions(&self, id: &str) -> Vec<(&'static str, Hit)> {
        let spaces = self.board.shared_spaces();
        let Some(i) = spaces.iter().position(|s| s.id == id) else {
            return Vec::new();
        };
        let space = spaces[i];
        let anchor = self
            .board
            .lists
            .iter()
            .find(|l| l.space == id && l.kind == Kind::Board);
        let shown = self
            .board
            .lists
            .iter()
            .find(|l| l.space == id && l.kind == Kind::Board && !self.board.list_hidden(l));
        let mut actions = Vec::new();
        let writable = self.board.teams() && !id.starts_with("board:");
        if writable && matches!(space.role.as_str(), "owner" | "editor") {
            actions.push((
                "New list",
                shown.map_or(Hit::EmptyList(i), |l| Hit::NewTeamList(l.id)),
            ));
        }
        actions.push(("Members", Hit::People(i)));
        if let Some(list) = anchor.filter(|_| writable && space.role == "owner") {
            actions.push(("Add people", Hit::AddPeople(list.id)));
        }
        // This computer's own tasks are no space of the hub's: they stay last.
        if self.board.menu.is_some() && id != planner::LOCAL_SPACE {
            let pinned = self.board.space_pinned(id);
            actions.push((
                if pinned { "Unpin" } else { "Pin at the top" },
                Hit::PinSpace(i),
            ));
            let group = self.board.space_group(id);
            if group.first().is_some_and(|first| first != id) {
                actions.push(("Move up", Hit::MoveSpace(i, true)));
            }
            if group.last().is_some_and(|last| last != id) {
                actions.push(("Move down", Hit::MoveSpace(i, false)));
            }
        }
        // A guest's board is hidden by its own menu.
        if self.board.seen.is_some() && id != planner::LOCAL_SPACE && !id.starts_with("board:") {
            actions.push((
                if self.board.space_in_all(id) {
                    "Leave out of All tasks"
                } else {
                    "Show in All tasks"
                },
                Hit::SpaceInAll(i),
            ));
            actions.push(("Hide from me", Hit::HideSpace(i)));
        }
        let managed = self.board.team.is_some_and(|v| v.space_manage);
        if managed && writable && space.role == "owner" {
            actions.push(("Manage workspace", Hit::ManageSpace(i)));
            if self.may_hand_over(id) {
                actions.push(("Hand over ownership", Hit::HandOver(i)));
            }
            actions.push(("Delete workspace", Hit::DeleteSpace(i)));
        }
        if self.board.may_leave(id) {
            actions.push((leave_words(id).0, Hit::LeaveSpace(i)));
        }
        actions
    }

    /// The workspace `list` is in, by its place among the shared ones, if this person may rename it.
    fn space_renamable(&self, list: u32) -> Option<usize> {
        let list = self.board.list(list)?;
        let able = list.kind == Kind::Board
            && !list.space.starts_with("board:")
            && self.board.teams()
            && self.board.team.is_some_and(|team| team.space_manage)
            && self.board.role(&list.space) == "owner";
        able.then(|| {
            self.board
                .shared_spaces()
                .iter()
                .position(|space| space.id == list.space)
        })?
    }

    fn list_actions(&self, list: u32) -> Vec<ListAction> {
        let mut actions = Vec::new();
        if self.board.list_renamable(list) {
            actions.push(ListAction::Rename);
        }
        if self.space_renamable(list).is_some() {
            actions.push(ListAction::RenameSpace);
        }
        if !self
            .board
            .completed_in(View::List(list), now().day)
            .is_empty()
        {
            actions.push(ListAction::ClearDone);
        }
        if self.board.menu.is_some() && self.board.list(list).is_some_and(|l| !l.hub.is_empty()) {
            let pinned = self.board.pinned_lists();
            match pinned.iter().position(|l| l.id == list) {
                None => actions.push(ListAction::Pin),
                Some(at) => {
                    actions.push(ListAction::Unpin);
                    if at > 0 {
                        actions.push(ListAction::Up);
                    }
                    if at + 1 < pinned.len() {
                        actions.push(ListAction::Down);
                    }
                }
            }
        }
        if !actions.contains(&ListAction::Unpin) {
            for (up, action) in [(true, ListAction::Up), (false, ListAction::Down)] {
                if self.board.list_beside(list, up).is_some() {
                    actions.push(action);
                }
            }
        }
        if let Some(l) = self.board.list(list).filter(|l| self.board.may_turn(l)) {
            if self.board.list_hidden(l) {
                actions.push(ListAction::BringBack);
            } else {
                // With its whole space left out, its own switch changes nothing.
                if self.board.space_in_all(&l.space) {
                    actions.push(if self.board.list_in_all(l) {
                        ListAction::LeaveOut
                    } else {
                        ListAction::ShowInAll
                    });
                }
                // New tasks go to the default one: hidden, they would seem lost.
                if !l.default {
                    actions.push(ListAction::Hide);
                }
            }
        }
        actions.extend(self.auto_action(list));
        if self.board.list_deletable(list) {
            actions.push(ListAction::Delete);
        }
        actions
    }

    /// What can be set of the page in sight: its words, what it does, and whether it is on.
    fn page_actions(&self) -> Vec<(&'static str, PageAction, bool)> {
        let mut actions = Vec::new();
        if self.view == View::Calendar {
            for (n, name) in PERIODS {
                actions.push((name, PageAction::Period(n), self.period == n));
            }
        }
        if self.view == View::MyDay {
            actions.push((
                "Suggestions",
                PageAction::Suggestions,
                self.side == Side::Suggestions,
            ));
        }
        actions.push((
            "Show completed tasks",
            PageAction::ShowDone,
            self.board.shows_done(),
        ));
        if matches!(self.view, View::MyDay | View::Next7 | View::All) {
            actions.push((
                "Open Tasks on this page",
                PageAction::Start,
                self.board.prefs.start_view == self.view,
            ));
        }
        if let View::Custom(id) = self.view {
            actions.push(("Rename view\u{2026}", PageAction::RenameView(id), false));
            actions.push(("Delete view", PageAction::DeleteView(id), false));
        }
        // My day is what was picked by hand: nothing is left out of it. A view is what was saved.
        if !matches!(
            self.view,
            View::MyDay | View::Calendar | View::Next7 | View::Custom(_)
        ) {
            actions.push(("Filter\u{2026}", PageAction::Filter, self.filtered()));
        }
        if self.view == View::All && !self.mine() && self.board.seen.is_some() {
            actions.push(("What to show\u{2026}", PageAction::InAll, false));
        }
        if let View::List(id) = self.view {
            actions.extend(
                self.list_actions(id)
                    .into_iter()
                    .map(|action| (action.words(), PageAction::List(action), false)),
            );
        } else if matches!(
            self.view,
            View::MyDay | View::All | View::Hot | View::Custom(_)
        ) && !self.done_shown(self.view).is_empty()
        {
            actions.push(("Clear completed\u{2026}", PageAction::ClearDone, false));
        }
        actions
    }

    /// The done tasks of `view` that clearing it would delete: only what is in sight.
    fn done_shown(&self, view: View) -> Vec<u32> {
        let today = now().day;
        let mut ids = self.board.completed_in(view, today);
        if view == self.view {
            ids.retain(|id| {
                self.board
                    .task(*id)
                    .is_some_and(|t| self.visible_task(t, today))
            });
        }
        ids
    }

    /// Asked first, with how many they are.
    fn ask_clear_done(&mut self, view: View) {
        if self.done_shown(view).is_empty() {
            self.toast = Some(tr("No completed tasks here"));
            return;
        }
        self.dialog = Some(Dialog::ClearDone(view));
        self.show_dialog();
        self.focus = Some(Hit::DialogNo);
    }

    /// Done tasks of `view` cleared, with an Undo.
    fn clear_done(&mut self, view: View) {
        let ids = self.done_shown(view);
        if ids.is_empty() {
            self.toast = Some(tr("No completed tasks here"));
            return;
        }
        let n = ids.len();
        self.delete_tasks(&ids, &format!("{} {n}", tr("Completed tasks cleared:")));
    }

    fn note_place(&mut self) {
        let View::List(id) = self.view else {
            self.place = None;
            return;
        };
        if let Some(l) = self.board.list(id).filter(|l| !l.hub.is_empty()) {
            self.place = Some(Place {
                id,
                name: super::ru::list_name(&l.name),
                space: l.space.clone(),
                space_name: self.board.space_name(&l.space),
            });
        }
    }

    /// Why the page that was in sight is no more, unless it is this person's own doing.
    fn lost_words(&self, id: u32) -> Option<String> {
        let was = self.place.as_ref().filter(|was| was.id == id)?;
        // Signed out of the hub, nothing of it is here.
        if self.leaving.as_ref() == Some(&was.space) || self.board.spaces.is_empty() {
            return None;
        }
        let here = self.board.spaces.iter().any(|s| s.id == was.space);
        let (words, name) = if was.space.starts_with("board:") {
            (
                "\u{201C}{name}\u{201D} was deleted or you were removed from it.",
                &was.name,
            )
        } else if here {
            ("The list \u{201C}{name}\u{201D} was deleted.", &was.name)
        } else {
            (
                "The space \u{201C}{name}\u{201D} was deleted or you were removed from it.",
                &was.space_name,
            )
        };
        Some(tr(words).replace("{name}", name))
    }

    /// The hub said about lists: a view on a list that is gone goes to My day, and that is said; a refused delete too.
    pub(super) fn lists_heard(&mut self, refused: Option<&str>) {
        // Before its page goes, which would take what is typed in it along.
        let before = self.toast.clone();
        self.meet_open();
        if let View::List(id) = self.view
            && self.board.list(id).is_none()
        {
            let words = self.lost_words(id);
            self.go(View::MyDay);
            // Its list went too: that is said instead.
            match (&mut self.lost, words) {
                (Some(lost), Some(words)) => lost.words = words,
                (_, words) => self.toast = words.or(before),
            }
        }
        self.note_place();
        if let Some(Hit::Nav(View::List(id))) = self.focus
            && self.board.list(id).is_none()
        {
            self.focus = Some(Hit::Nav(View::MyDay));
        }
        // What one person typed is not offered to the next.
        let whose = &self.board.drafts_of;
        self.lost.take_if(|lost| lost.whose != *whose);
        self.follow_column();
        self.meet_note();
        if let Some(error) = refused {
            let words = match error {
                "forbidden" => "The hub did not delete the list: only its space's editors may",
                "default_list" => "The hub did not delete the list: it is your default list",
                _ => "The hub could not delete the list. It is back as it was.",
            };
            self.fail(tr(words));
            self.board.note(tr(words), None);
        }
    }

    /// Changes that have nowhere to go: each is said, and what was written is offered to copy.
    pub(super) fn say_unkept(&mut self) {
        let mut all = Vec::new();
        let mut last = None;
        for one in std::mem::take(&mut self.board.unkept) {
            let words = tr(if one.there {
                "Your change of \u{201C}{name}\u{201D} was not saved: you may no longer change this task."
            } else {
                "Your change of \u{201C}{name}\u{201D} was not saved: the task was deleted or is not open to your account."
            })
            .replace("{name}", &one.title);
            self.board.note(words.clone(), None);
            last = Some(words);
            all.extend((!one.words.is_empty()).then_some(one.words));
        }
        let Some(words) = last else {
            return;
        };
        if all.is_empty() {
            return self.fail(words);
        }
        // What is offered already stays with it.
        let before = self
            .lost
            .take()
            .filter(|lost| lost.whose == self.board.drafts_of);
        all.splice(0..0, before.map(|lost| lost.text));
        self.toast = None;
        self.lost = Some(Lost {
            text: all.join("\n\n"),
            whose: self.board.drafts_of.clone(),
            words,
            until: Instant::now() + LOST_FOR,
        });
        self.arm_undo_timer();
    }

    /// The open task deleted elsewhere, or no more open to this person: its place closes, and that is said.
    fn meet_open(&mut self) {
        let Side::Task(id) = self.side else {
            return;
        };
        if self.board.task(id).is_some() {
            return;
        }
        // What was being typed has no task to go to: offered to copy.
        let typed = self.typed_in_task(id);
        // Open over it, and its own.
        for _ in 0..2 {
            let its_own = match self.over {
                Some(Over::Past | Over::Repeat | Over::Picker | Over::Viewer) => true,
                Some(Over::Pop) => self.pop.as_ref().is_some_and(|pop| {
                    matches!(
                        pop.kind,
                        PopKind::Remind
                            | PopKind::Due
                            | PopKind::List
                            | PopKind::Repeat
                            | PopKind::Tag
                            | PopKind::Priority(_)
                            | PopKind::Row(_)
                            | PopKind::Stage
                            | PopKind::Assign
                    )
                }),
                Some(Over::Dialog) => matches!(
                    self.dialog,
                    Some(Dialog::DeleteFile(..) | Dialog::DeleteComment(_))
                ),
                _ => false,
            };
            if its_own {
                self.close_over(false);
            }
        }
        if self.edits_task() {
            self.finish_edit(false);
        }
        self.expanded = false;
        self.side = Side::Nothing;
        self.opened_from = None;
        // What is typed elsewhere goes on.
        if self.edit.is_none() && self.over.is_none() {
            self.focus = Some(Hit::Quick);
        }
        // Signed out of the hub, nothing of it is here.
        if self.board.spaces.is_empty() {
            return;
        }
        self.board.comment_drafts.remove(&id);
        self.toast = None;
        if typed.is_empty() {
            self.toast = Some(tr(GONE));
            return;
        }
        self.lost = Some(Lost {
            text: typed,
            whose: self.board.drafts_of.clone(),
            words: tr(GONE),
            until: Instant::now() + LOST_FOR,
        });
        self.arm_undo_timer();
    }

    /// Whether what is typed now is the open task's.
    fn edits_task(&self) -> bool {
        matches!(
            self.edit,
            Some(
                Edit::Title
                    | Edit::Note
                    | Edit::Subtask
                    | Edit::RenameStep(_)
                    | Edit::Tag
                    | Edit::Comment
            )
        )
    }

    /// What was typed in the open task and is nowhere else: its note as it is now, a name, a step, a comment.
    fn typed_in_task(&self, id: u32) -> String {
        let here = match (self.edit, &self.pad) {
            (Some(Edit::Note), Some(pad)) => {
                let typed = pad.changed || pad.can_undo();
                typed.then(|| pad.write())
            }
            _ if self.edits_task() => (self.text != self.edit_from).then(|| self.text.clone()),
            _ => None,
        };
        let comment = self.board.comment_drafts.get(&id).cloned();
        let all = here.into_iter().chain(comment);
        let all: Vec<_> = all.filter(|text| !text.trim().is_empty()).collect();
        all.join("\n\n")
    }

    /// The hub's task `hub` shown: the list it is in now, the task open on the right. Not known yet, it is once the hub
    /// has said what there is; known to be nowhere, that is said.
    pub fn show_hub_task(&mut self, hub: &str) {
        self.board.wanted_task = None;
        if let Some(id) = self.board.task_by_hub(hub) {
            self.show_task_id(id);
            return;
        }
        self.toast = Some(tr(if self.board.online {
            GONE
        } else {
            self.board.wanted_task = Some(hub.to_owned());
            "The task opens once Ondaero is signed in and connected"
        }));
    }

    /// Whether the hub's task `hub` is the one open beside the page.
    pub fn reads(&self, hub: &str) -> bool {
        matches!(self.side, Side::Task(id) if self.board.task_by_hub(hub) == Some(id))
    }

    /// The hub said what there is: the task a link asked for before that is shown.
    pub fn show_wanted(&mut self) {
        if let Some(hub) = self.board.wanted_task.take() {
            // It said the task is waited for.
            self.toast = None;
            self.show_hub_task(&hub);
        }
    }

    pub fn show_task_id(&mut self, id: u32) {
        if self.board.task(id).is_some() {
            self.close_over(false);
            if let Some(list) = self.board.task(id).map(|t| t.list) {
                self.go(View::List(list));
            }
            self.open_task(id, Some(Hit::Row(id)));
        }
    }

    /// A list shown, as when picked in the menu.
    pub fn show_list(&mut self, id: u32) {
        if self.board.list(id).is_some() {
            self.close_over(false);
            self.close_side(false);
            self.go(View::List(id));
        }
    }

    pub fn board(&self) -> &Board {
        &self.board
    }

    pub fn board_mut(&mut self) -> &mut Board {
        &mut self.board
    }

    pub fn forget(&self) {
        self.icons.forget();
    }

    // Where things are.

    fn narrow(&self) -> bool {
        f64::from(self.size.0) < nav::NARROW * self.scale()
    }

    fn menu_width(&self) -> f64 {
        self.rail_width(false)
    }

    /// Whether the open task's panel comes over the middle (the window too narrow for both).
    fn full_task(&self) -> bool {
        self.expanded && matches!(self.side, Side::Task(_))
    }

    /// Whether what is open comes over the page.
    fn covered(&self) -> bool {
        self.side_open() && (self.full_task() || self.panel_over())
    }

    fn side_open(&self) -> bool {
        self.side != Side::Nothing
    }

    /// The hub these tasks live on is out of reach.
    fn cut_off(&self) -> bool {
        !self.board.online && !self.board.only_local()
    }

    /// Times that, before a drawing.
    fn time_cut(&self) {
        use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
        let since = self
            .cut_off()
            .then(|| self.cut_since.get().unwrap_or_else(Instant::now));
        self.cut_since.set(since);
        let left = since.map(|since| CUT_FOR.saturating_sub(since.elapsed()));
        unsafe {
            let _ = KillTimer(Some(self.hwnd), CUT_TIMER);
            if let Some(left) = left.filter(|left| !left.is_zero()) {
                let ms = u32::try_from(left.as_millis()).unwrap_or(u32::MAX) + 1;
                SetTimer(Some(self.hwnd), CUT_TIMER, ms, None);
            }
        }
    }

    /// It has been so for a while: said over the page.
    fn cut_off_long(&self) -> bool {
        self.cut_off() && (self.cut_since.get()).is_some_and(|since| since.elapsed() >= CUT_FOR)
    }

    /// What is said of that: how much waits to be sent, once anything does.
    fn cut_off_words(&self) -> String {
        let waiting = self.board.unsent_count + self.board.uploads.waiting();
        if waiting == 0 {
            return tr("Not connected to the hub. Changes made now are sent once it is back.");
        }
        tr("Not connected to the hub. Waiting to be sent: {n}. It goes by itself once the hub is back, and closing the app loses nothing.")
            .replace("{n}", &waiting.to_string())
    }

    /// Signed in, and nothing has come from the hub yet.
    fn waiting(&self) -> bool {
        self.cut_off() && self.board.lists.is_empty()
    }

    /// What an icon with no words by it is, for the pointer over it.
    fn tip(&self, hit: Hit) -> Option<String> {
        let words = match hit {
            Hit::Gear => "Page settings",
            Hit::Bell => "Notifications",
            Hit::Search => "Search",
            Hit::NewTask => "New task",
            Hit::Person => "Account",
            Hit::Mine => "Assigned to me",
            Hit::Nav(View::MyDay) => "My day",
            Hit::Nav(View::Next7) => "Next 7 days",
            Hit::Nav(View::All) => "All tasks",
            Hit::Nav(View::Hot) => "Hot tasks",
            Hit::Nav(View::Calendar) => "Calendar",
            Hit::CalStep(false) => "Earlier",
            Hit::CalStep(true) => "Later",
            Hit::RowDelete(_) | Hit::SubRemove(_) | Hit::FileRemove(_) | Hit::CommentRemove(_) => {
                "Delete"
            }
            Hit::UploadStop(_) => "Cancel",
            Hit::RowMenu(_)
            | Hit::TaskMenu
            | Hit::ListMenu(_)
            | Hit::WorkspaceMenu(_)
            | Hit::ColumnMenu(_)
            | Hit::SpacesMenu => "More",
            Hit::BoardTeam(_) => "Members",
            Hit::InviteBoard(_) => "Invite to board",
            Hit::Look(BoardLook::Rows) => "List",
            Hit::Look(BoardLook::Columns) => "Board",
            Hit::Look(BoardLook::Calendar) => "Calendar",
            Hit::FilterButton => "Filter",
            Hit::InAllMenu => "What to show",
            Hit::OwnOrder => "Own order",
            Hit::GroupButton => "Groups",
            Hit::PeriodButton => "Days shown",
            Hit::Suggest => "Suggestions",
            Hit::AddColumn => "Add column",
            Hit::MakeBoard => "Set up columns",
            Hit::DeviceFilter(true) => "PC only",
            Hit::DeviceFilter(false) => "Phone only",
            Hit::CalAdd => "Add",
            Hit::ExpandTask if self.full_task() => "Smaller",
            Hit::ExpandTask => "Whole window",
            Hit::Close | Hit::TeamClose | Hit::ToastClose => "Close",
            Hit::TeamBack => "Back",
            Hit::CardDay(_) => "My day",
            Hit::CardDue(_) => "Due",
            Hit::CardAssign(_) => "Assigned to",
            Hit::PersonFilter(usize::MAX) => "Unassigned",
            Hit::PersonFilter(i) => {
                let View::List(id) = self.view else {
                    return None;
                };
                return self.people(id).get(i).map(|m| m.name.clone());
            }
            Hit::Collapse if self.menu_width() == 0.0 => "Show the lists",
            Hit::Collapse => "Hide the lists",
            Hit::NewList | Hit::NewTeamList(_) | Hit::EmptyList(_) => "New list",
            Hit::CreateView => "Save what the filter shows as a view in the menu",
            Hit::ListsHead => "Only you see these lists",
            _ => Self::note_tip(hit)?,
        };
        Some(tr(words))
    }

    /// What a button does, where its own words name it and no more.
    fn explain(&self, hit: Hit) -> Option<String> {
        let words = match hit {
            Hit::OwnOrder if self.board.may_sort_by_priority(self.view) => {
                "How the tasks follow one another"
            }
            Hit::OwnOrder if self.board.by_hand(self.view) => {
                "On: drag tasks into any order. Press to sort by date again"
            }
            Hit::OwnOrder => "Arrange the tasks yourself by dragging them",
            Hit::GroupButton => "What the tasks are put together by",
            Hit::HiddenMenu => "Hidden from you only. Press to bring something back",
            Hit::InAllMenu => "Lists left out of All tasks. Press to choose",
            Hit::Nav(View::List(id)) if !self.board.in_all(id) => "Not shown in All tasks",
            Hit::Suggest => "Overdue and upcoming tasks to choose for today",
            Hit::DeviceFilter(true) => "Tasks shown when you unlock a PC",
            Hit::DeviceFilter(false) => "Tasks shown when you unlock a phone",
            Hit::Device(true) => "Shows this task when you unlock a PC",
            Hit::Device(false) => "Shows this task when you unlock a phone",
            Hit::MyDayButton => "Your plan for today. The due date stays as it is",
            Hit::HotButton => "Everyone who sees the task will find it among the hot ones",
            Hit::PinButton => "Keeps the task at the top of its list and in My day",
            Hit::Edge(_) => "Drag to change the width. A double click brings the usual one back",
            _ => return None,
        };
        Some(tr(words))
    }

    /// The words of the icon under the pointer: beside the menu's, under the others.
    fn draw_tip(&self, p: &Painter) {
        let covered = self.over.is_some_and(|over| over != Over::Viewer);
        if covered || self.menu_over || self.dragging.is_some() {
            return;
        }
        // The words by keyboard too, as the ring shows where it is.
        let Some(hit) = self.hover.or(p.focus) else {
            return;
        };
        let s = p.s;
        let at = self.rect_of(hit);
        // A button that has its words on it needs none at once, but may need what it does.
        let edge = matches!(hit, Hit::Edge(_));
        let words = if edge && self.hover.is_none() {
            Some(tr("Arrow keys change the width"))
        } else if at[2] <= 48.0 * s && !edge {
            self.tip(hit)
        } else if self.rested && self.hover == Some(hit) {
            self.explain(hit)
        } else {
            None
        };
        let Some(words) = words.filter(|_| at[2] > 1.0) else {
            return;
        };
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let wide = (p.measure(&words, &p.f.small) + 20.0 * s).min(w - 16.0 * s);
        let tall = 26.0 * s;
        let (x, y) = if edge {
            let y = at[1] + at[3] / 2.0 + 28.0 * s;
            (at[0] + (at[2] - wide) / 2.0, y)
        } else if at[0] + at[2] <= self.menu_width() {
            (at[0] + at[2] + 8.0 * s, at[1] + (at[3] - tall) / 2.0)
        } else {
            (at[0] + (at[2] - wide) / 2.0, at[1] + at[3] + 6.0 * s)
        };
        let r = [
            x.clamp(8.0 * s, w - wide - 8.0 * s),
            y.min(h - tall - 8.0 * s),
            wide,
            tall,
        ];
        p.fill(r, r[3] / 2.0, p.ui.solid);
        p.text_mid(
            &words,
            &p.f.small,
            r[0] + 10.0 * s,
            r,
            p.ui.on_solid,
            wide - 18.0 * s,
        );
    }

    fn look(&self, list: u32) -> BoardLook {
        self.board.layouts.get(&list).copied().unwrap_or_else(|| {
            if self.board.list(list).is_some_and(|l| !l.columns.is_empty()) {
                BoardLook::Columns
            } else {
                BoardLook::Rows
            }
        })
    }

    fn board_shown(&self) -> Option<u32> {
        match self.view {
            View::List(id) if self.look(id) != BoardLook::Rows => Some(id),
            _ => None,
        }
    }

    fn view_name(&self) -> String {
        match self.view {
            View::MyDay => tr("My day"),
            View::Next7 => tr("Next 7 days"),
            View::All if self.mine() => tr("Assigned to me"),
            View::All => tr("All tasks"),
            View::Hot => tr("Hot tasks"),
            View::Calendar => tr("Calendar"),
            View::List(id) => self
                .board
                .list(id)
                .map(|l| super::ru::list_name(&l.name))
                .unwrap_or_default(),
            View::Custom(id) => self
                .saved_view(id)
                .map(|view| super::ru::own(&view.name))
                .unwrap_or_default(),
        }
    }

    // Drawing.

    pub fn draw(&self, graphics: &Graphics, twelve: bool) -> Result<()> {
        self.time_cut();
        let s = self.scale();
        let dark = self.theme_dark.unwrap_or_else(|| self.dark());
        let ui = nav::window_colors(dark);
        let font = |size: f64, weight: f32| graphics.system_text((size * s) as f32, weight);
        let fonts = Fonts {
            nav: nav::Fonts::new(graphics, s)?,
            big: font(blocks::TITLE, 600.0)?,
            title: font(blocks::TASK, 600.0)?,
            head: font(blocks::BODY, 600.0)?,
            task: font(blocks::BODY, 500.0)?,
            count: font(blocks::HEADING, 400.0)?,
            body: font(blocks::BODY, 400.0)?,
            small: font(blocks::SMALL, 400.0)?,
        };
        self.strip.set(BoardStrip::default());
        self.targets.borrow_mut().clear();
        self.zones.borrow_mut().clear();
        self.panel_rect.set([0.0; 4]);
        self.talk_rect.set([0.0; 4]);
        self.caret_at.set(None);
        self.noted.start();
        self.modal_from.set(0);
        if cfg!(test) || super::spoken::wanted(self.hwnd) {
            super::spoken::listen();
        }
        let now = now();
        self.twelve.set(twelve);
        let size = self.size;
        let stage = Stage {
            view: self.view,
            side: self.side,
            whole: self.full_task(),
            over: self.over,
        };
        if self
            .stage
            .replace(Some(stage))
            .is_some_and(|was| was != stage)
        {
            self.fade(graphics);
        }
        let surface = self.surface.borrow().clone();
        graphics.draw(&surface, |context| {
            let p = Painter {
                c: context,
                g: graphics,
                ui,
                s,
                f: &fonts,
                icons: &self.icons,
                targets: &self.targets,
                clip: Cell::new(None),
                hover: self.hover,
                focus: self.focus.filter(|_| self.ringed),
                pressed: self.pressed,
                lang: lang(),
                twelve,
                now,
                typing: self.caret.shown(&self.text),
                caret_at: &self.caret_at,
            };
            let (w, h) = (f64::from(size.0), f64::from(size.1));
            p.fill([0.0, 0.0, w, h], 0.0, ui.background);
            self.draw_island(&p);
            if !self.full_task() {
                if self.menu_width() > 0.0 {
                    self.draw_rail(&p, false);
                    self.draw_edge(&p, Wide::Menu);
                }
                self.draw_middle(&p);
            }
            if self.side_open() {
                self.draw_edge(&p, Wide::Task);
            }
            match self.side {
                Side::Task(id) => self.draw_panel(&p, id),
                Side::Suggestions => self.draw_suggestions(&p),
                Side::Nothing => {}
            }
            if self.menu_over && self.narrow() {
                self.scrim(&p);
                self.draw_rail(&p, true);
            }
            self.time_toast();
            self.toast_at.set([0.0; 4]);
            if let Some(undo) = self.undos.last(Instant::now()) {
                self.draw_toast(&p, &undo.words, Some(("Undo", Hit::ToastUndo)));
            } else if let Some(words) = &self.toast {
                self.draw_toast(&p, words, None);
            } else if let Some(lost) = &self.lost {
                let copy = ("Copy what I typed", Hit::ToastCopy);
                self.draw_toast(&p, &lost.words, Some(copy));
            }
            // Without how much waits: that changes with every task.
            if self.cut_off_long() {
                let words = "Not connected to the hub. Changes made now are sent once it is back.";
                super::spoken::heed(&tr(words));
            }
            if let Some(over) = self.over {
                self.modal_from.set(self.targets.borrow().len());
                super::spoken::cover();
                let p = p.on_raised();
                match over {
                    Over::Team(anchor) => self.draw_team(&p, anchor),
                    Over::Pop => self.draw_pop(&p),
                    Over::Picker => self.draw_picker(&p),
                    Over::Dialog => self.draw_dialog(&p),
                    Over::Search => self.draw_search(&p),
                    Over::HubChat => self.draw_hub_chat(&p),
                    Over::Feed => self.draw_feed(&p),
                    Over::Files => self.draw_files(&p),
                    Over::Approvals => self.draw_approvals(&p),
                    Over::Time => self.draw_my_time(&p),
                    Over::Past => self.draw_past(&p),
                    Over::Auto => self.draw_auto(&p),
                    Over::Repeat => self.draw_repeat(&p),
                    Over::Routine => self.draw_routine(&p),
                    Over::Viewer => self.draw_viewer(&p),
                }
            }
            self.say(super::spoken::heard());
            let row = match self.focus {
                Some(Hit::Check(id) | Hit::RowMenu(id) | Hit::RowDelete(id)) => Some(Hit::Row(id)),
                focus => focus,
            };
            let all = self.focusable();
            if let Some(at) = all
                .iter()
                .position(|h| *h == self.focus.unwrap_or(Hit::Scrim))
            {
                // The first of its row: all of it goes at once.
                let first = all.iter().position(|h| Some(*h) == row);
                self.focus_at.set(first.map_or(at, |first| first.min(at)));
            }
            self.draw_tip(&p);
            self.draw_drag(&p);
            if let Some(drag) = self.column_drag.as_ref().filter(|d| d.active) {
                self.draw_held(&p, &drag.original[drag.from].name);
            }
            // In a picture, the window's own buttons, which the frame draws over the page.
            #[cfg(test)]
            super::frame::draw(p.c, w, s, false, None);
        })
    }

    fn scoped(&self) -> bool {
        matches!(self.view, View::All | View::Next7 | View::Custom(_))
    }

    fn own_views(&self) -> impl Iterator<Item = &planner::SavedView> {
        let me = &self.board.me.0;
        self.saved
            .iter()
            .filter(move |view| view.who == *me && !view.gone)
    }

    fn saved_view(&self, id: u32) -> Option<&planner::SavedView> {
        self.own_views().find(|view| view.id == id)
    }

    /// Whether All tasks is narrowed to something worth a name.
    fn may_save_view(&self) -> bool {
        self.view == View::All && !self.mine() && (self.filtered() || self.scope.is_some())
    }

    /// The hub's views as they are now. The one in sight is shown as it is there.
    pub(super) fn views_came(&mut self, saved: Vec<planner::SavedView>) {
        self.saved = saved;
        let View::Custom(id) = self.view else {
            return;
        };
        let now = self.saved_view(id).map(Sift::of);
        match now {
            Some(sift) => self.sift(sift),
            None => {
                self.go(View::All);
                self.toast = Some(tr("This view was deleted on another device"));
            }
        }
    }

    /// What the page in sight is narrowed to, as a view would keep it.
    fn choice(&self) -> planner::SavedView {
        planner::SavedView {
            who: self.board.me.0.clone(),
            filter: self.filter,
            tag: self.tag.clone(),
            scope: self.scope.clone(),
            person: self.assignee.clone(),
            more: self.more.clone(),
            ..Default::default()
        }
    }

    /// What a page is narrowed to, in words: "Overdue · #home · Bakery".
    fn choice_words(&self, of: &planner::SavedView) -> String {
        let mut words = Vec::new();
        if of.filter != Filter::Everything {
            words.push(filter_name(&of.filter));
        }
        words.extend(of.more.period.map(period_words));
        words.extend(
            of.more
                .device
                .as_ref()
                .map(|one| tag_label(&format!("{}{one}", crate::views::DEVICE))),
        );
        words.extend(of.tag.as_deref().map(tag_label));
        words.extend(of.more.priority.map(priority_filter));
        words.extend(of.more.hot.then(|| tr("Hot")));
        words.extend(of.person.as_deref().map(|id| match id {
            "" => tr("Unassigned"),
            _ if id == self.board.me.0 => tr("Assigned to me"),
            _ => match self.board.person_name(id) {
                name if name.is_empty() => tr("Former member"),
                name => super::ru::own(&name),
            },
        }));
        words.extend(of.scope.as_deref().map(|id| {
            let name = self.board.space_name(id);
            match id {
                "" => tr("My lists"),
                _ if name.is_empty() => tr("This space is no longer open to you"),
                _ => super::ru::own(&name),
            }
        }));
        words.join(" \u{B7} ")
    }

    fn includes(&self, list: &planner::List) -> bool {
        match self.scope.as_deref() {
            None => true,
            Some("") => list.kind == Kind::Personal,
            Some(space) => list.kind == Kind::Board && list.space == space,
        }
    }

    fn visible_task(&self, t: &planner::Task, today: Day) -> bool {
        planner::passes(&self.filter, t, today) && self.matches_scope(t)
    }

    /// How many lists All tasks leaves out.
    fn left_out(&self) -> usize {
        let lists = self.board.lists.iter();
        lists.filter(|l| !self.board.in_all(l.id)).count()
    }

    /// What All tasks is made of, to be ticked: each space in sight with its lists under it. This computer's own
    /// lists are always there.
    fn in_all_rows(&self) -> Vec<(crate::visibility::Kind, String, String, bool)> {
        use crate::visibility::Kind as What;
        let own = self.board.own_space();
        let own = own.filter(|id| id != planner::LOCAL_SPACE);
        let mut rows = Vec::new();
        let shared = self.board.shared_spaces();
        let spaces = own
            .iter()
            .map(|id| (id.clone(), tr("My lists")))
            .chain(shared.iter().map(|s| (s.id.clone(), s.name.clone())));
        for (id, name) in spaces.filter(|(id, _)| !self.board.space_hidden(id)) {
            let whole = self.board.space_in_all(&id);
            // A board someone is a guest of is one row.
            let guest = id.starts_with("board:");
            if !guest {
                rows.push((What::Space, id.clone(), name, whole));
            }
            let lists = self.board.lists.iter().filter(|l| l.space == id);
            // With the whole space left out, its lists' ticks change nothing.
            for l in lists.filter(|l| (whole || guest) && !self.board.list_hidden(l)) {
                let gap = if guest { "" } else { "      " };
                let name = format!("{gap}{}", super::ru::list_name(&l.name));
                let on = self.board.list_in_all(l);
                rows.push((What::List, l.hub.clone(), name, on));
            }
        }
        rows
    }

    /// Hidden at once; the words say where it went.
    fn hide(&mut self, kind: crate::visibility::Kind, id: &str, name: &str) {
        self.board
            .turn_seen(kind, id, crate::visibility::Switch::Hidden, true);
        let where_to = tr("is hidden from you. To bring it back: Hidden, in the menu on the left");
        self.toast = Some(format!("\u{201C}{name}\u{201D} {where_to}"));
    }

    fn filtered(&self) -> bool {
        self.filter != Filter::Everything || self.tag.is_some() || self.more != Default::default()
    }

    fn matches_scope(&self, t: &planner::Task) -> bool {
        if self.tag.as_ref().is_some_and(|tag| !t.tags.contains(tag)) {
            return false;
        }
        // What is assigned to the person is shown from every list.
        if matches!(self.view, View::All | View::Custom(_))
            && !self.mine()
            && !self.board.in_all(t.list)
        {
            return false;
        }
        if self.scoped()
            && self.scope.is_some()
            && !self
                .board
                .list(t.list)
                .is_some_and(|list| self.includes(list))
        {
            return false;
        }
        let crate::views::More {
            priority,
            period,
            device,
            hot,
        } = &self.more;
        if (*hot && !self.board.is_hot(t))
            || priority.is_some_and(|one| self.board.marks(t).0 != one)
            || device
                .as_ref()
                .is_some_and(|one| !t.tags.contains(&format!("{}{one}", crate::views::DEVICE)))
        {
            return false;
        }
        // Of what is done: what is not is shown or left out by its state.
        if t.done
            && let Some(period) = period
            && !(t.done_at_ms.and_then(super::tasks_hub::day_of))
                .is_some_and(|day| period.has(day, now().day))
        {
            return false;
        }
        match self.assignee.as_deref() {
            None => true,
            Some("") => t.assignees.is_empty(),
            Some(id) => t.assignees.iter().any(|p| p == id),
        }
    }

    fn destinations(&self) -> Vec<&planner::List> {
        self.board
            .lists
            .iter()
            .filter(|l| self.includes(l) && self.board.writable(l.id) && !self.board.list_hidden(l))
            .collect()
    }

    fn capture_list(&self) -> Option<u32> {
        if let View::List(id) = self.view {
            return self.board.writable(id).then_some(id);
        }
        if !self.scoped() || self.scope.is_none() {
            return self.board.first_list();
        }
        let lists = self.destinations();
        if let Some(id) = self.destination {
            return lists.iter().any(|l| l.id == id).then_some(id);
        }
        if self.scope.as_deref() == Some("") {
            return self
                .board
                .first_list()
                .filter(|id| lists.iter().any(|l| l.id == *id))
                .or_else(|| lists.first().map(|l| l.id));
        }
        if let [list] = lists.as_slice() {
            Some(list.id)
        } else {
            None
        }
    }

    fn people(&self, id: u32) -> Vec<&planner::Member> {
        let mut members = self.board.people_of(id);
        members.sort_by_key(|m| m.space.starts_with("board:"));
        let mut seen = std::collections::HashSet::new();
        members.retain(|m| seen.insert(&m.person));
        members
    }

    /// The buttons that keep (`yes`) and let go of what is typed, side by side across `r`.
    fn entry_buttons(&self, p: &Painter, r: [f64; 4], yes: &str) {
        let s = p.s;
        let half = ((r[2] - 8.0 * s) / 2.0).min(130.0 * s);
        for (i, (words, hit)) in [(yes, Hit::EditSave), ("Cancel", Hit::EditCancel)]
            .into_iter()
            .enumerate()
        {
            let b = [r[0] + i as f64 * (half + 8.0 * s), r[1], half, r[3]];
            if hit == Hit::EditSave {
                p.main_button(b, "", words, hit);
            } else {
                p.pill_button(b, "", words, hit, false);
            }
        }
    }

    /// The field typed in, with its buttons at its right: in words, or as icons where it is narrow. What was wrong
    /// with nothing typed is said in its place.
    fn entry(&self, p: &Painter, r: [f64; 4], hint: &str, yes: &str, under: Option<Hit>) {
        let s = p.s;
        let worded = r[2] >= 430.0 * s;
        let h = (r[3] - 4.0 * s).min(36.0 * s);
        let buttons = if worded { 208.0 * s } else { 2.0 * h + 4.0 * s };
        let field = [r[0], r[1], r[2] - buttons - 6.0 * s, r[3]];
        let hint = match self.error {
            Some((failed, words)) if self.edit == Some(failed) => words,
            _ => hint,
        };
        p.field(field, &self.text, hint, true);
        if let Some(hit) = under {
            p.hit(field, hit);
        }
        let x = field[0] + field[2] + 6.0 * s;
        let y = r[1] + (r[3] - h) / 2.0;
        if worded {
            self.entry_buttons(p, [x, y, buttons, h], yes);
            return;
        }
        for (i, (icon, hit)) in [
            ("isle-check-symbolic", Hit::EditSave),
            ("isle-close-symbolic", Hit::EditCancel),
        ]
        .into_iter()
        .enumerate()
        {
            let b = [x + i as f64 * (h + 4.0 * s), y, h, h];
            if hit == Hit::EditSave {
                p.main_button(b, "", "", hit);
                let size = 16.0 * s;
                let (ix, iy) = (b[0] + (h - size) / 2.0, y + (h - size) / 2.0);
                p.icon(icon, ix, iy, size, p.ui.on_solid);
            } else {
                p.pill_button(b, icon, "", hit, false);
            }
        }
    }

    fn draw_toast(&self, p: &Painter, words: &str, button: Option<(&'static str, Hit)>) {
        let s = p.s;
        let p = &p.on_island();
        let ui = p.ui;
        let (left, right) = self.middle();
        let wrong = button.is_none() && self.failed.as_deref() == Some(words);
        let ink = if wrong { ui.danger } else { ui.text };
        let words = tr(words);
        let tw = p.measure(&words, &p.f.body);
        let u = button.map_or(0.0, |(name, _)| p.measure(&tr(name), &p.f.head) + 28.0 * s);
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        // The words' own margin, the button and the cross.
        let gap = if button.is_some() { 12.0 * s } else { 0.0 };
        let around = 18.0 * s + gap + u + 46.0 * s;
        let (x, width) = toast_place(left, right, w, tw + around, s);
        let foot = self.pick_room(p, left, (right - left).max(80.0 * s));
        let most = width - around + 2.0 * s;
        // What does not fit in one line goes on in the next.
        let high = if tw > most {
            (p.wrapped_height(&words, &p.f.body, most) + 24.0 * s).max(44.0 * s)
        } else {
            44.0 * s
        };
        let r = [x, h - 28.0 * s - high - foot, width, high];
        self.toast_at.set(r);
        p.ink().black(r);
        p.stroke(r, blocks::ISLAND_RADIUS * s, ui.line);
        // A press on the words is not one on what they lie over.
        p.hit(r, Hit::Scrim.not_scrim());
        if tw > most {
            p.wrapped(
                &words,
                &p.f.body,
                r[0] + 18.0 * s,
                r[1] + 12.0 * s,
                most,
                ink,
            );
        } else {
            p.text_mid(&words, &p.f.body, r[0] + 18.0 * s, r, ink, most);
        }
        let middle = r[1] + (high - 32.0 * s) / 2.0;
        let cross = [r[0] + r[2] - 38.0 * s, middle, 32.0 * s, 32.0 * s];
        if let Some((name, hit)) = button {
            let u = [cross[0] - 4.0 * s - u, middle, u, 32.0 * s];
            p.pill_button(u, "", name, hit, false);
        }
        p.button_small(cross, "isle-close-symbolic", Hit::ToastClose);
    }

    /// What the page can be narrowed to: everything, one state of a task, a priority, or one of the tags it has here.
    fn filter_options(&self) -> Vec<Narrow> {
        // All tasks has buttons for these two.
        let own = |tag: &String| {
            self.view != View::All || !matches!(tag.as_str(), "ondaero-pc" | "ondaero-phone")
        };
        let tags = self.board.tags_in(self.view, now().day);
        let hot = self.view != View::Hot && (self.more.hot || self.board.any_hot());
        let ranked = self.more.priority.is_some()
            || (self.board.tasks.iter()).any(|t| self.board.marks(t).0.is_some());
        [
            Filter::Everything,
            Filter::Open,
            Filter::Completed,
            Filter::Today,
            Filter::Overdue,
            Filter::NoDate,
        ]
        .into_iter()
        .filter(|one| *one != Filter::Today || matches!(self.view, View::List(_)))
        .map(Narrow::State)
        .chain(hot.then_some(Narrow::Hot))
        .chain(
            PRIORITIES
                .map(|(one, _)| Narrow::Priority(one))
                .into_iter()
                .filter(|_| ranked),
        )
        .chain(tags.into_iter().filter(own).map(Narrow::Tag))
        .collect()
    }

    /// The reminders before its due time that are still to come.
    fn befores(&self, task: &planner::Task) -> Vec<(u32, At)> {
        let Some(due) = task.due.filter(|_| self.board.may_remind_before(task)) else {
            return Vec::new();
        };
        planner::BEFORE
            .iter()
            .map(|before| (*before, planner::before_due(due, *before)))
            .filter(|(_, at)| *at > now())
            .collect()
    }

    fn pop_items(&self, kind: &PopKind, lang: Lang, twelve: bool) -> Vec<(String, String, bool)> {
        let now = now();
        let today = now.day;
        let task = match self.side {
            Side::Task(id) => self.board.task(id),
            _ => None,
        };
        match kind {
            PopKind::Remind => {
                let mut items = Vec::new();
                if let Some(task) = task {
                    for (before, at) in self.befores(task) {
                        let on = task.remind.and_then(|r| r.before) == Some(before);
                        items.push((before_words(before), planner::exact(at, lang, twelve), on));
                    }
                }
                if let Some(at) = planner::this_evening(now) {
                    items.push((tr("This evening"), planner::exact(at, lang, twelve), false));
                }
                let morning = planner::tomorrow_morning(now, planner::MORNING);
                items.push((
                    tr("Tomorrow morning"),
                    planner::exact(morning, lang, twelve),
                    false,
                ));
                items.push((tr("Pick date and time\u{2026}"), String::new(), false));
                if task.is_some_and(|t| t.remind.is_some()) {
                    items.push((tr("Turn off"), String::new(), false));
                }
                items
            }
            PopKind::Due => {
                let monday = planner::next_weekday(today, 1);
                let mut items = vec![
                    (tr("Today"), planner::long_date(today, lang), false),
                    (
                        tr("Tomorrow"),
                        planner::long_date(today.add(1), lang),
                        false,
                    ),
                    (tr("Next week"), planner::long_date(monday, lang), false),
                    (tr("Pick date and time\u{2026}"), String::new(), false),
                ];
                if task.is_some_and(|t| t.due.is_some()) {
                    items.push((tr("No due date"), String::new(), false));
                }
                items
            }
            PopKind::List => self
                .places()
                .into_iter()
                .map(|l| {
                    // Two spaces may have lists of one name.
                    let of = if l.kind == Kind::Board {
                        self.board.space_name(&l.space)
                    } else {
                        String::new()
                    };
                    let on = task.is_some_and(|t| t.list == l.id);
                    (super::ru::list_name(&l.name), of, on)
                })
                .collect(),
            PopKind::Repeat => REPEATS
                .iter()
                .map(|r| {
                    (
                        tr(r.name()),
                        String::new(),
                        task.and_then(|t| t.remind).is_some_and(|x| x.repeat == *r),
                    )
                })
                .collect(),
            PopKind::Tag => {
                let mut items: Vec<(String, String, bool)> = self
                    .board
                    .tags()
                    .into_iter()
                    .map(|t| {
                        let on = task.is_some_and(|x| x.tags.contains(&t));
                        (t, String::new(), on)
                    })
                    .collect();
                items.push((tr("New tag\u{2026}"), String::new(), false));
                items
            }
            PopKind::Row(id) => self
                .row_actions(*id)
                .into_iter()
                .map(|(words, action, on)| {
                    let detail = match action {
                        RowAction::Delete => "Del".to_owned(),
                        RowAction::Priority => self
                            .board
                            .task(*id)
                            .and_then(|t| self.board.marks(t).0)
                            .map_or(String::new(), |p| priority_name(Some(p))),
                        _ => String::new(),
                    };
                    (tr(words), detail, on)
                })
                .collect(),
            PopKind::PickDue => {
                let monday = planner::next_weekday(today, 1);
                let days = [
                    ("Today", today),
                    ("Tomorrow", today.add(1)),
                    ("Next week", monday),
                ];
                let days =
                    days.map(|(words, day)| (tr(words), planner::long_date(day, lang), false));
                let none = (tr("No due date"), String::new(), false);
                days.into_iter().chain([none]).collect()
            }
            PopKind::PickMove => self.pick_place_words(),
            PopKind::Priority(id) => {
                let now = self.board.task(*id).map(|t| self.board.marks(t).0);
                PRIORITIES
                    .iter()
                    .map(|(p, words)| (tr(words), String::new(), now == Some(*p)))
                    .collect()
            }
            PopKind::PickPriority => {
                let words = PRIORITIES.iter();
                words
                    .map(|(_, words)| (tr(words), String::new(), false))
                    .collect()
            }
            PopKind::ColumnMenu(column) => self
                .column_actions(*column)
                .into_iter()
                .map(|(words, _)| (tr(words), String::new(), false))
                .collect(),
            PopKind::Spaces | PopKind::Workspace(_) => {
                let actions = if let PopKind::Workspace(id) = kind {
                    self.workspace_actions(id)
                } else {
                    self.spaces_actions()
                };
                actions
                    .into_iter()
                    .map(|(name, hit)| {
                        let on = hit == Hit::KeepOpen
                            && self.board.menu.as_ref().is_some_and(|m| m.remember_open);
                        (tr(name), String::new(), on)
                    })
                    .collect()
            }
            PopKind::ListMenu(id) => self
                .list_actions(*id)
                .into_iter()
                .map(|action| (tr(action.words()), String::new(), false))
                .collect(),
            PopKind::Hidden => {
                let (spaces, lists) = self.board.hidden_ones();
                let spaces = spaces
                    .into_iter()
                    .map(|s| (s.name.clone(), tr("the whole space"), false));
                let lists = lists.into_iter().map(|l| {
                    let of = if l.kind == Kind::Board {
                        self.board.space_name(&l.space)
                    } else {
                        tr("My lists")
                    };
                    (super::ru::list_name(&l.name), of, false)
                });
                spaces.chain(lists).collect()
            }
            PopKind::InAll => self
                .in_all_rows()
                .into_iter()
                .map(|(_, _, name, on)| (name, String::new(), on))
                .collect(),
            PopKind::Page => self
                .page_actions()
                .into_iter()
                .map(|(words, _, on)| (tr(words), String::new(), on))
                .collect(),
            PopKind::Person => self
                .own_actions()
                .into_iter()
                .map(|(words, detail, _, on)| (words, detail, on))
                .collect(),
            PopKind::Stage => task
                .and_then(|t| {
                    self.board.list(t.list).map(|l| {
                        l.columns
                            .iter()
                            .enumerate()
                            .map(|(i, c)| (c.name.clone(), String::new(), i == t.column))
                            .collect()
                    })
                })
                .unwrap_or_default(),
            PopKind::Assign => match task {
                Some(task) => self
                    .board
                    .assignable(task.list)
                    .into_iter()
                    .map(|m| {
                        let name = if m.person == self.board.me.0 {
                            format!("{} ({})", m.name, tr("me"))
                        } else {
                            m.name.clone()
                        };
                        (name, String::new(), task.assignees.contains(&m.person))
                    })
                    .collect(),
                None => Vec::new(),
            },
            PopKind::Sort => {
                let now = self.board.sort_of(self.view);
                let of = |sort| (tr(sort_name(sort)), String::new(), sort == now);
                planner::Sort::ALL.into_iter().map(of).collect()
            }
            PopKind::Groups => {
                let hand = self.board.sort_of(self.view) != planner::Sort::Due;
                let of = |by| {
                    (
                        grouping_name(by, hand),
                        String::new(),
                        by == self.grouping(),
                    )
                };
                self.grouping_options().into_iter().map(of).collect()
            }
            PopKind::Period => PERIODS
                .iter()
                .map(|(n, name)| (tr(name), String::new(), self.period == *n))
                .collect(),
            PopKind::Filter => self
                .filter_options()
                .into_iter()
                .map(|one| {
                    let (label, on) = match one {
                        Narrow::Tag(tag) => (tag_label(&tag), self.tag.as_ref() == Some(&tag)),
                        Narrow::Hot => (tr("Hot"), self.more.hot),
                        Narrow::Priority(one) => {
                            (priority_filter(one), self.more.priority == Some(one))
                        }
                        Narrow::State(Filter::Everything) => (tr("Everything"), !self.filtered()),
                        Narrow::State(filter) => (filter_name(&filter), filter == self.filter),
                    };
                    (label, String::new(), on)
                })
                .collect(),
        }
    }

    fn draw_pop(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let Some(pop) = &self.pop else {
            return;
        };
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        p.hit([0.0, 0.0, w, h], Hit::Scrim);
        let items = self.pop_items(&pop.kind, p.lang, p.twelve);
        let title = match pop.kind {
            PopKind::Remind => Some("Remind me"),
            PopKind::Due | PopKind::PickDue => Some("Due"),
            PopKind::List | PopKind::PickMove => Some("Move to"),
            PopKind::Repeat => Some("Reminds"),
            PopKind::Tag => Some("Tags"),
            PopKind::Filter => Some("Filter of this page"),
            PopKind::Groups => Some("Groups"),
            PopKind::Sort => Some("Order"),
            PopKind::Period => Some("Days shown"),
            PopKind::Page => Some("This page"),
            PopKind::Hidden => Some("Press to bring back"),
            PopKind::InAll => Some("Show in All tasks"),
            PopKind::Stage => Some("Column"),
            PopKind::Priority(_) | PopKind::PickPriority => Some("Task priority"),
            PopKind::Assign => Some("Assigned to"),
            PopKind::Spaces
            | PopKind::Workspace(_)
            | PopKind::Row(_)
            | PopKind::ListMenu(_)
            | PopKind::Person
            | PopKind::ColumnMenu(_) => None,
        };
        let space_actions = if matches!(pop.kind, PopKind::Spaces) {
            self.spaces_actions()
        } else {
            Vec::new()
        };
        // Marks stand before the words only in a menu that has any.
        let marked = !space_actions.is_empty()
            || matches!(pop.kind, PopKind::InAll)
            || items.iter().any(|(_, _, on)| *on);
        let indent = if marked { 38.0 } else { 14.0 } * s;
        let width = items
            .iter()
            .map(|(a, b, _)| {
                p.measure(a, &p.f.body)
                    + if b.is_empty() {
                        0.0
                    } else {
                        p.measure(b, &p.f.small) + 24.0 * s
                    }
            })
            .fold(180.0 * s, f64::max)
            + indent
            + 28.0 * s;
        let width = width.min(w - 16.0 * s);
        let item_h = blocks::ROW * s;
        let named = if title.is_some() { 32.0 * s } else { 0.0 };
        let whole = items.len() as f64 * item_h;
        // Longer than the window, its items scroll.
        // Never over the window's own buttons, which stay on top.
        let top = CAPTION * s;
        let height = (whole + named + 16.0 * s).min(h - top - 8.0 * s);
        let shown = height - named - 16.0 * s;
        let most = (whole - shown).max(0.0);
        self.most_pop.set(most);
        let mut x = (pop.under[0] + pop.under[2] - width).max(8.0 * s);
        // Under the pointer, or a value at the left: from its left on.
        if (pop.under[2] == 0.0
            || matches!(
                pop.kind,
                PopKind::Filter | PopKind::Groups | PopKind::Sort | PopKind::Period | PopKind::List
            ))
            && pop.under[0] + width < w - 8.0 * s
        {
            x = pop.under[0];
        }
        let mut y = pop.under[1] + pop.under[3] + 4.0 * s;
        if y + height > h - 8.0 * s {
            let above = pop.under[1] - height - 4.0 * s;
            y = if above < top {
                h - height - 8.0 * s
            } else {
                above
            };
        }
        // The rail's menus open beside it, leaving the names visible.
        let over = self.menu_over && self.narrow();
        let rail = self.rail_width(over);
        let sidebar = match pop.kind {
            PopKind::Spaces | PopKind::Workspace(_) | PopKind::Hidden => true,
            // A list's opens from its page too.
            PopKind::ListMenu(_) => pop.under[0] < rail,
            _ => false,
        };
        if sidebar && rail + width + 16.0 * s <= w {
            x = rail + 8.0 * s;
            y = (pop.under[1] - 8.0 * s).clamp(top, (h - height - 8.0 * s).max(top));
        }
        let box_ = [x, y, width, height];
        p.ink().raised(box_, blocks::MENU_RADIUS);
        p.hit(box_, Hit::Scrim.not_scrim());
        let mut iy = y + 8.0 * s;
        if let Some(title) = title {
            let line = [x, iy, width, named];
            let from = x + 20.0 * s;
            p.text_mid(
                title,
                &p.f.nav.label,
                from,
                line,
                ui.muted,
                width - 40.0 * s,
            );
            iy += named;
        }
        let mut scroll = self.pop_scroll.min(most);
        // By keyboard, the one with the focus is in sight.
        if let Some(Hit::Pop(i)) = p.focus {
            let at = i as f64 * item_h;
            scroll = scroll.min(at).max(at + item_h - shown);
        }
        self.pop_at.set(scroll);
        p.clip([x, iy, width, shown]);
        iy -= scroll;
        let groups: Vec<u8> = match pop.kind {
            PopKind::Row(id) => self.row_actions(id).iter().map(|a| a.1.group()).collect(),
            PopKind::PickMove => {
                let places = self.pick_places().into_iter();
                let list = |to| u8::from(matches!(to, pick_view::To::List(_)));
                places.map(list).collect()
            }
            _ => Vec::new(),
        };
        let deletes = [
            "Delete",
            "Delete column\u{2026}",
            "Delete list\u{2026}",
            "Delete workspace",
        ]
        .map(tr);
        for (i, (name, detail, on)) in items.iter().enumerate() {
            let r = [x + 6.0 * s, iy, width - 12.0 * s, item_h];
            let hit = Hit::Pop(i);
            let radius = 10.0 * s;
            if i > 0 && groups.get(i - 1) != groups.get(i) {
                let y = (iy - s / 2.0).round();
                let thick = s.max(1.0).round();
                let line = [r[0] + 14.0 * s, y, r[2] - 28.0 * s, thick];
                p.fill(line, 0.0, ui.line);
            }
            let mut state = p.state(hit);
            state.hover |= state.focus;
            p.ink().tint(r, radius, state);
            let icon = match space_actions.get(i).map(|(_, action)| action) {
                Some(Hit::NewWorkspace) => "isle-plus-symbolic",
                Some(Hit::RefreshInvites) => "isle-invite",
                Some(Hit::FoldAll) => "isle-chevron-right-symbolic",
                // A tick once it is on, as the other menus have it.
                Some(Hit::KeepOpen) | None if *on => "isle-check-symbolic",
                Some(Hit::KeepOpen) | None => "",
                Some(_) => "isle-mail",
            };
            if !icon.is_empty() {
                let ink = if *on { ui.accent } else { ui.muted };
                let at = r[1] + (item_h - 16.0 * s) / 2.0;
                p.icon(icon, r[0] + 12.0 * s, at, 16.0 * s, ink);
            }
            let ink = if deletes.contains(name) {
                ui.danger
            } else {
                ui.text
            };
            let from = r[0] + indent;
            let right = r[0] + r[2] - 14.0 * s;
            let after = if detail.is_empty() {
                0.0
            } else {
                p.measure(detail, &p.f.small) + 12.0 * s
            };
            p.text_mid(name, &p.f.body, from, r, ink, right - from - after);
            if !detail.is_empty() {
                p.text_right(detail, &p.f.small, right, r, ui.muted);
            }
            p.hit(r, hit);
            p.ring_if(hit, r, radius);
            iy += item_h;
        }
        p.unclip();
    }

    /// A box in the middle of the window, over a dimmed window; its rect.
    fn modal(&self, p: &Painter, width: f64, height: f64, at_top: bool) -> [f64; 4] {
        let s = p.s;
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        self.scrim(p);
        let width = width.min(w - 24.0 * s);
        let height = height.min(h - 24.0 * s);
        let y = if at_top {
            (BAR + 10.0) * s
        } else {
            (h - height) / 2.0
        };
        let y = y.min(h - height - 12.0 * s);
        let r = [(w - width) / 2.0, y, width, height];
        p.ink().raised(r, blocks::BLOCK_RADIUS);
        p.hit(r, Hit::Scrim.not_scrim());
        r
    }

    fn open_team(&mut self, anchor: u32, board_only: bool, adding: bool) {
        if let Some(list) = self.board.list(anchor)
            && list.kind == Kind::Board
        {
            let space = list.space.clone();
            self.finish_edit(true);
            self.board_only = board_only;
            self.inviting = Some(space);
            self.recipient = None;
            self.team_page = 0;
            self.team_adding = adding;
            self.read_only = board_only;
            self.over = Some(Over::Team(anchor));
            self.focus = Some(Hit::TeamTab(adding));
            self.team_reset();
        }
    }

    /// How tall the window of a space's or board's people is, whichever of its two tabs is open: they stay in place.
    fn team_height(&self, anchor: u32) -> f64 {
        let Some(space) = &self.inviting else {
            return 140.0;
        };
        let members = self.line_count(anchor);
        let list = 172.0 + 42.0 * members.max(1) as f64;
        let contacts = candidates(&self.board, space).len();
        let invite = if self.board.role(space) == "owner" && self.board.teams() {
            372.0 + 24.0 * f64::from(contacts > 0) + 42.0 * contacts as f64
        } else {
            0.0
        };
        let page = self.person_height().unwrap_or(0.0);
        list.max(invite).max(page).min(538.0)
    }

    fn draw_team(&self, p: &Painter, anchor: u32) {
        let s = p.s;
        let ui = p.ui;
        let r = self.modal(p, 490. * s, self.team_height(anchor) * s, false);
        let x = r[0] + 20. * s;
        let w = r[2] - 40. * s;
        let mut y = r[1] + 16. * s;
        let bottom = r[1] + r[3] - 16. * s;
        p.button_icon(
            [x + w - 32. * s, y, 32. * s, 32. * s],
            "isle-close-symbolic",
            Hit::TeamClose,
        );
        let Some(space) = self
            .inviting
            .as_deref()
            .filter(|id| self.board.list(anchor).is_some_and(|l| l.space == *id))
        else {
            p.text(
                "Workspace unavailable",
                &p.f.body,
                x,
                y,
                ui.muted,
                w - 40. * s,
            );
            return;
        };
        if self.team_open.is_some() {
            self.draw_person(p, [x, y, w, bottom]);
            return;
        }
        let workspace_name = self.board.space_name(space);
        p.text_mid(
            if self.board_only {
                &self.board.list(anchor).unwrap().name
            } else {
                &workspace_name
            },
            &p.f.title,
            x,
            [x, y, w, 32. * s],
            ui.text,
            w - 40. * s,
        );
        y += 38. * s;
        y += p.wrapped(
            if let Some(words) = self.own_rights(space) {
                words
            } else if !self.board_only {
                "Members have access to every list and board in this workspace."
            } else if self.board_capable() {
                "Only this board. The person must already have an account on this hub."
            } else {
                "Update the hub to invite people to this board."
            },
            &p.f.small,
            x,
            y,
            w,
            ui.muted,
        ) + 14. * s;
        let owner = self.board.role(space) == "owner" && self.board.teams();
        let owner = owner && (!self.board_only || self.board_capable());
        let adding = owner && self.team_adding;
        let half = (w - 8. * s) / 2.;
        let members = if self.board_only {
            self.people(anchor).len()
        } else {
            let of = |m: &&planner::Member| m.space == space;
            self.board.members.iter().filter(of).count()
        };
        let count = format!("{} · {members}", tr("Members"));
        p.pill_button(
            [x, y, if owner { half } else { w }, 34. * s],
            "isle-people",
            &count,
            Hit::TeamTab(false),
            !adding,
        );
        if owner {
            p.pill_button(
                [x + half + 8. * s, y, half, 34. * s],
                "isle-invite",
                "Add people",
                Hit::TeamTab(true),
                adding,
            );
        }
        y += 46. * s;
        let mut end = bottom;
        let contacts = candidates(&self.board, space);
        if adding {
            if self.team_request.is_some() {
                p.wrapped("Waiting for the hub…", &p.f.body, x, y, w, ui.muted);
                return;
            }
            if !self.can_address() && contacts.is_empty() {
                y += p.wrapped(
                    "No contacts from other spaces. Email invitations are disabled on this hub.",
                    &p.f.body,
                    x,
                    y,
                    w,
                    ui.muted,
                ) + 16. * s;
                p.pill_button(
                    [x, y, w, 36. * s],
                    "isle-devices",
                    "Devices",
                    Hit::ConnectHub,
                    false,
                );
                return;
            }
            for (i, label) in ["Can edit", "View only"].iter().enumerate() {
                p.pill_button(
                    [x + i as f64 * (half + 8. * s), y, half, 32. * s],
                    "",
                    label,
                    Hit::InviteRole(i == 1),
                    self.read_only == (i == 1),
                );
            }
            y += 36. * s;
            p.text(
                if self.read_only {
                    "Can only look, not change anything"
                } else {
                    "Can add, change and complete tasks"
                },
                &p.f.small,
                x,
                y,
                ui.muted,
                w,
            );
            y += 26. * s;
            if self.can_address() {
                let active = self.edit == Some(Edit::InviteEmail(anchor));
                let field = [x, y, w, 38. * s];
                p.field(
                    field,
                    if active { &self.text } else { "" },
                    "Email address",
                    active,
                );
                p.hit(field, Hit::InviteEmail(anchor));
                p.ring_if(Hit::InviteEmail(anchor), field, 8. * s);
                y += 46. * s;
                if let Some((Edit::InviteEmail(_), err)) = self.error {
                    y += p.wrapped(err, &p.f.small, x, y, w, ui.danger) + 4. * s;
                }
            }
            let recipient = self
                .recipient
                .as_ref()
                .and_then(|id| {
                    contacts
                        .iter()
                        .find(|m| &m.person == id)
                        .map(|m| m.name.as_str())
                })
                .or_else(|| {
                    self.edit
                        .filter(|e| *e == Edit::InviteEmail(anchor) && !self.text.trim().is_empty())
                        .map(|_| self.text.trim())
                });
            // Always in sight: without anyone to send it to, it says what is missing.
            end -= 68. * s;
            let line = match recipient {
                Some(name) => format!("{} {name}", tr("Invitation for:")),
                None if !self.can_address() => tr("Choose a person above to send the invitation"),
                None if contacts.is_empty() => tr("Type an email address to send the invitation"),
                None => tr("Type an email address or choose a person to send the invitation"),
            };
            p.text(&line, &p.f.small, x, end + 4. * s, ui.muted, w);
            let send = [x, end + 26. * s, w, 40. * s];
            if recipient.is_some() {
                p.main_button(
                    send,
                    "isle-send-symbolic",
                    "Send invitation",
                    Hit::SendInvite,
                );
            } else {
                p.stroke(send, send[3] / 2., ui.line);
                p.text_center("Send invitation", &p.f.body, send, ui.muted);
            }
            if contacts.is_empty()
                || (self.edit == Some(Edit::InviteEmail(anchor)) && !self.text.is_empty())
            {
                return;
            }
            if end - y < 102. * s {
                // Keep contact paging above the confirmation button on a short window.
                let count = contacts.len();
                let index = self.team_page.min(count - 1);
                let contact = contacts[index];
                let line = [x + 38. * s, y, w - 76. * s, 36. * s];
                if index > 0 {
                    p.button_icon(
                        [x, y, 34. * s, 36. * s],
                        "isle-chevron-left-symbolic",
                        Hit::TeamPage(index - 1),
                    );
                }
                if index + 1 < count {
                    p.button_icon(
                        [x + w - 34. * s, y, 34. * s, 36. * s],
                        "isle-chevron-right-symbolic",
                        Hit::TeamPage(index + 1),
                    );
                }
                p.pill_button(
                    line,
                    "isle-people",
                    &contact.name,
                    Hit::PickPerson(index),
                    self.recipient.as_ref() == Some(&contact.person),
                );
                return;
            }
            p.text("From other spaces", &p.f.small, x, y, ui.muted, w);
            y += 24. * s;
        }
        if !adding {
            let (page, pages) = self.draw_members(p, anchor, [x, y, w, end]);
            self.draw_pager(p, [x, end - 32. * s, w], page, pages);
            return;
        }
        let (page, pages, per) = team_pages(contacts.len(), (end - y) / s, self.team_page);
        for (i, m) in contacts.iter().enumerate().skip(page * per).take(per) {
            let line = [x, y, w, 40. * s];
            let chosen = self.recipient.as_ref() == Some(&m.person);
            let hit = Hit::PickPerson(i);
            let wide = [x - 8. * s, y, w + 16. * s, 40. * s];
            if chosen {
                p.chosen(wide, RADIUS * s);
            }
            p.ink().tint(wide, RADIUS * s, p.state(hit));
            p.hit(wide, hit);
            p.ring_if(hit, wide, RADIUS * s);
            let label = self.board.space_name(&m.space);
            let right = (p.measure(&label, &p.f.small) + 8. * s).min(w * 0.44);
            if chosen {
                let at = 18. * s;
                p.icon(
                    "isle-check-symbolic",
                    x + 2. * s,
                    y + 11. * s,
                    at,
                    ui.accent,
                );
            } else {
                p.avatar(&m.name, [x, y + 9. * s, 22. * s, 22. * s]);
            }
            let room = w - 44. * s - right;
            p.text_mid(&m.name, &p.f.body, x + 34. * s, line, ui.text, room);
            p.text_right(&label, &p.f.small, x + w, line, ui.muted);
            y += 42. * s;
        }
        self.draw_pager(p, [x, end - 32. * s, w], page, pages);
    }

    fn draw_picker(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let Some(pick) = self.picker else {
            return;
        };
        let tall = if pick.until { 372.0 } else { 410.0 };
        let r = self.modal(p, 380.0 * s, tall * s, false);
        let x = r[0] + 20.0 * s;
        let inner = r[2] - 40.0 * s;
        let mut y = r[1] + 14.0 * s;
        p.text(
            match (pick.remind, pick.until) {
                (true, _) => "Remind me",
                (_, true) => "Last day",
                _ => "Due",
            },
            &p.f.title,
            x,
            y,
            ui.text,
            inner,
        );
        y += 34.0 * s;
        // The month's grid.
        let month = [x, y, inner, 30.0 * s];
        p.text_mid(
            &planner::month_title(pick.month, p.lang),
            &p.f.head,
            x + 4.0 * s,
            month,
            ui.text,
            inner - 80.0 * s,
        );
        p.button_icon(
            [x + inner - 72.0 * s, y, 34.0 * s, 30.0 * s],
            "isle-chevron-left-symbolic",
            Hit::PickMonth(false),
        );
        p.button_icon(
            [x + inner - 36.0 * s, y, 34.0 * s, 30.0 * s],
            "isle-chevron-right-symbolic",
            Hit::PickMonth(true),
        );
        y += 32.0 * s;
        let grid = planner::month_grid(pick.month, self.board.prefs.week_start);
        let (cell, line) = (inner / 7.0, 28.0 * s);
        for (i, day) in grid.iter().take(7).enumerate() {
            let at = [x + i as f64 * cell, y, cell, 18.0 * s];
            p.text_center(
                planner::weekday_short(*day, p.lang),
                &p.f.small,
                at,
                ui.muted,
            );
        }
        y += 20.0 * s;
        for (i, day) in grid.iter().enumerate() {
            let at = [
                x + (i % 7) as f64 * cell + 2.0 * s,
                y + (i / 7) as f64 * line + s,
                cell - 4.0 * s,
                line - 2.0 * s,
            ];
            let d = at[3];
            let round = [at[0] + (at[2] - d) / 2.0, at[1], d, d];
            let hit = Hit::PickDate(day.number());
            let chosen = *day == pick.day;
            if chosen {
                p.fill(round, d / 2.0, ui.solid);
            } else {
                p.ink().tint(round, d / 2.0, p.state(hit));
            }
            if *day == p.now.day && !chosen {
                p.stroke_width(round, d / 2.0, ui.accent, 1.5 * s);
            }
            p.text_center(
                &day.day.to_string(),
                &p.f.body,
                at,
                if chosen {
                    ui.on_solid
                } else if day.month == pick.month.month {
                    ui.text
                } else {
                    ui.muted
                },
            );
            p.hit(at, hit);
            p.ring_if(hit, round, d / 2.0);
        }
        y += 6.0 * line + 8.0 * s;
        if !pick.until {
            // The time: typed, or by quarters of an hour.
            p.text("Time", &p.f.small, x, y + 8.0 * s, ui.muted, 54.0 * s);
            p.button_icon(
                [x + 56.0 * s, y, 30.0 * s, 32.0 * s],
                "isle-chevron-left-symbolic",
                Hit::PickMinute(-15),
            );
            let typing = self.edit == Some(Edit::PickTime);
            let field = [x + 88.0 * s, y, 104.0 * s, 32.0 * s];
            if typing {
                p.field(field, &self.text, "9:30", true);
            } else {
                let state = (false, false, p.lit(Hit::PickTime));
                nav::field_box(p.c, field, state, &ui, s);
                let time = pick
                    .minute
                    .map(|m| planner::time_words(m, p.twelve))
                    .unwrap_or_else(|| tr("All day"));
                p.text_center(&time, &p.f.body, field, ui.text);
            }
            p.hit(field, Hit::PickTime);
            p.ring_if(Hit::PickTime, field, RADIUS * s);
            p.button_icon(
                [x + 194.0 * s, y, 30.0 * s, 32.0 * s],
                "isle-chevron-right-symbolic",
                Hit::PickMinute(15),
            );
            if !pick.remind {
                let label = if pick.minute.is_some() {
                    "All day"
                } else {
                    "Set a time"
                };
                p.pill_button(
                    [x + 228.0 * s, y, inner - 228.0 * s, 32.0 * s],
                    "",
                    label,
                    Hit::PickAllDay,
                    false,
                );
            }
            y += 38.0 * s;
        }
        if let Some((Edit::PickTime, words)) = self.error {
            p.text(words, &p.f.head, x, y, ui.danger, inner);
        } else {
            self.draw_picked(p, pick, [x, y, inner]);
        }
        let foot = r[1] + r[3] - 46.0 * s;
        let bw = 110.0 * s;
        p.pill_button(
            [x + inner - 2.0 * bw - 8.0 * s, foot, bw, 34.0 * s],
            "",
            "Cancel",
            Hit::PickCancel,
            false,
        );
        p.main_button(
            [x + inner - bw, foot, bw, 34.0 * s],
            "",
            "Save",
            Hit::PickSave,
        );
    }

    /// Exactly when, before it is saved.
    fn draw_picked(&self, p: &Painter, pick: Picker, [x, y, inner]: [f64; 3]) {
        let words = match (pick.remind, pick.minute) {
            _ if pick.until => {
                format!(
                    "{}: {}",
                    tr("Last day"),
                    planner::long_date(pick.day, p.lang)
                )
            }
            (true, Some(m)) => format!(
                "{} {}",
                tr("Remind me on"),
                planner::exact(
                    At {
                        day: pick.day,
                        minute: m
                    },
                    p.lang,
                    p.twelve
                )
            ),
            (false, Some(m)) => format!(
                "{} {}",
                tr("Due on"),
                planner::exact(
                    At {
                        day: pick.day,
                        minute: m
                    },
                    p.lang,
                    p.twelve
                )
            ),
            (_, None) => format!(
                "{} {}, {}",
                tr("Due on"),
                planner::long_date(pick.day, p.lang),
                pick.day.year
            ),
        };
        p.text(&words, &p.f.head, x, y, p.ui.accent, inner);
    }

    fn draw_dialog(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let Some(dialog) = self.dialog else {
            return;
        };
        let (title, line, yes): (String, String, &str) = match dialog {
            Dialog::ManageSpace => (tr("Manage workspace"), tr("Workspace name"), "Save"),
            Dialog::EmptyList => (tr("New list"), tr("List name"), "Add"),
            Dialog::HandOver => {
                let (words, yes, _) = self.hand_over_words(p.lang);
                (tr("Hand over ownership"), words, yes)
            }
            Dialog::LeaveSpace => {
                let id = self.managed_space["space_id"].as_str().unwrap_or_default();
                let (title, who, what) = leave_words(id);
                let who = tr(who).replace("{place}", &self.board.space_name(id));
                (tr(title), format!("{who}\n{}", tr(what)), "Leave")
            }
            Dialog::DeleteSpace => {
                let v = &self.managed_space;
                (
                    tr("Delete workspace"),
                    format!(
                        "\u{201C}{}\u{201D}\n{} {} · {} {}\n{}",
                        v["name"].as_str().unwrap_or_default(),
                        tr("Lists"),
                        v["lists"],
                        tr("Tasks"),
                        v["tasks"],
                        tr(
                            "Everyone loses the lists, tasks, comments and files. This cannot be undone."
                        ),
                    ),
                    "Delete",
                )
            }
            Dialog::DeleteList(id) => {
                let name = self
                    .board
                    .list(id)
                    .map(|l| l.name.clone())
                    .unwrap_or_default();
                let n = self.board.tasks_of(id);
                let tasks = match n {
                    0 => tr("It has no tasks."),
                    n => format!("{} {n}.", tr("Tasks deleted with it:")),
                };
                let shared = self.board.list(id).is_some_and(|l| l.kind == Kind::Board);
                (
                    format!("{} \u{201C}{name}\u{201D}?", tr("Delete the list")),
                    format!(
                        "{tasks}\n{}",
                        tr(if shared {
                            "Everyone in this workspace loses this list. It can't be brought back."
                        } else {
                            "The list can't be brought back."
                        })
                    ),
                    "Delete list",
                )
            }
            Dialog::DeleteFile(..) => (
                tr("Delete the file?"),
                format!(
                    "\u{201C}{}\u{201D}. {}",
                    self.deleting.as_ref().map_or("", |(_, name)| name),
                    tr("Everyone who sees this task loses it. This can't be undone.")
                ),
                "Delete",
            ),
            Dialog::DeleteComment(_) => (
                tr("Delete the comment?"),
                format!(
                    "\u{201C}{}\u{201D}. {}",
                    self.deleting.as_ref().map_or("", |(_, words)| words),
                    tr("It disappears for everyone who sees this task. This can't be undone.")
                ),
                "Delete",
            ),
            Dialog::ClearDone(view) => (
                tr("Clear completed tasks?"),
                format!(
                    "\u{201C}{}\u{201D}. {} {}.\n{}",
                    match view {
                        View::List(id) => {
                            self.board
                                .list(id)
                                .map(|l| super::ru::list_name(&l.name))
                                .unwrap_or_default()
                        }
                        _ => self.view_name(),
                    },
                    tr("Completed tasks that will be deleted:"),
                    self.done_shown(view).len(),
                    tr(
                        "They are deleted for everyone who sees them. You can undo it for a few seconds."
                    )
                ),
                "Delete",
            ),
            Dialog::DeleteColumn(list, column) => {
                let name = self
                    .board
                    .list(list)
                    .and_then(|l| l.columns.get(column))
                    .map(|c| c.name.clone())
                    .unwrap_or_default();
                let heir = self
                    .board
                    .column_heir(list, column)
                    .map(|c| c.name.clone())
                    .unwrap_or_default();
                let moved = match self.board.tasks_in_column(list, column) {
                    1 => tr("Its 1 task moves to"),
                    n => tr("Its {n} tasks move to").replace("{n}", &n.to_string()),
                };
                (
                    tr("Delete this column?"),
                    format!("\u{201C}{name}\u{201D} \u{2014} {moved} \u{201C}{heir}\u{201D}."),
                    "Delete",
                )
            }
            Dialog::NewColumn(_) => (
                tr("Add column"),
                tr("This board's tasks go to its first column."),
                "Add",
            ),
            Dialog::CreateView => (
                tr("Save as a view"),
                format!(
                    "{} {}. {}",
                    tr("It will show:"),
                    self.choice_words(&self.choice()),
                    tr(if self.board.keeps_views() {
                        "You will find it in the menu, under Views, on all of your devices."
                    } else {
                        "You will find it in the menu, under Views, on this computer."
                    })
                ),
                "Save",
            ),
            Dialog::RenameView(_) => (tr("Rename view"), String::new(), "Save"),
            Dialog::WorkedTime(_) => (
                self.worked_words(),
                tr("How long did you really work? Hours:minutes, such as 1:30"),
                "Save",
            ),
            Dialog::Give(id) => (
                tr("Give this task to an agent"),
                self.board
                    .task(id)
                    .map(|t| {
                        let line = t.title.lines().next().unwrap_or_default().trim();
                        let mut short: String = line.chars().take(90).collect();
                        if short.len() < line.len() {
                            short.push('\u{2026}');
                        }
                        super::ru::own(&short)
                    })
                    .unwrap_or_default(),
                "Start",
            ),
            Dialog::NewTask(due) => (
                tr("New task"),
                format!(
                    "{}: {}",
                    tr("Due"),
                    planner::due_words(due, p.now.day, p.lang, p.twelve)
                ),
                "Add",
            ),
        };
        let wide = if matches!(dialog, Dialog::Give(_)) {
            540.0
        } else {
            440.0
        } * s;
        // As tall as its words (a translation's take more lines), what it asks for and its buttons.
        let inner = wide.min(f64::from(self.size.0) - 24.0 * s) - 44.0 * s;
        let lines = |words: &str, font: &Format| p.wrapped_height(words, font, inner);
        let wrong = match self.error {
            Some((Edit::Dialog, words)) => Some(words),
            _ => None,
        };
        // Its line is kept free while nothing is wrong, so that the dialog stays where it is.
        let wrong_h = wrong
            .map_or(0.0, |words| lines(words, &p.f.small) + 4.0 * s)
            .max(WRONG * s);
        let title_h = lines(&title, &p.f.title);
        let line_h = lines(&line, &p.f.body);
        let hand_room =
            (f64::from(self.size.1) - dialog_height(title_h, line_h, wrong_h, s)) / s - 24.0;
        let content = match dialog {
            Dialog::HandOver => {
                let people = self.hand_over_height(hand_room) * s;
                if people > 0.0 { people + wrong_h } else { 0.0 }
            }
            Dialog::DeleteSpace => 42.0 * s + wrong_h,
            Dialog::LeaveSpace => wrong.map_or(0.0, |_| wrong_h),
            Dialog::ManageSpace => 118.0 * s + wrong_h,
            Dialog::EmptyList => 80.0 * s + wrong_h,
            Dialog::CreateView | Dialog::RenameView(_) | Dialog::WorkedTime(_) => {
                40.0 * s + wrong_h
            }
            Dialog::NewTask(_) => 60.0 * s + wrong_h,
            Dialog::NewColumn(_) => 76.0 * s + wrong_h,
            Dialog::Give(_) => 370.0 * s,
            Dialog::DeleteList(_)
            | Dialog::ClearDone(_)
            | Dialog::DeleteFile(..)
            | Dialog::DeleteComment(_)
            | Dialog::DeleteColumn(..) => 0.0,
        };
        let height = dialog_height(title_h, line_h, content, s);
        let r = self.modal(p, wide, height, false);
        let x = r[0] + 22.0 * s;
        let mut y = r[1] + 20.0 * s;
        y += p.wrapped(&title, &p.f.title, x, y, inner, ui.text) + 8.0 * s;
        y += p.wrapped(&line, &p.f.body, x, y, inner, ui.muted) + 12.0 * s;
        let say = |y: f64| {
            if let Some(words) = wrong {
                p.wrapped(words, &p.f.small, x, y, inner, ui.danger);
            }
        };
        match dialog {
            Dialog::NewTask(_) => {
                let f = [x, y, inner, 36.0 * s];
                p.field(f, &self.text, "Task title", self.edit == Some(Edit::Dialog));
                p.hit(f, Hit::DialogField);
                say(y + 40.0 * s);
                let list = self
                    .board
                    .first_list()
                    .and_then(|l| self.board.list(l))
                    .map(|l| super::ru::list_name(&l.name))
                    .unwrap_or_default();
                p.text(
                    &format!("{} \u{ab}{}\u{bb}", tr("Goes to"), list),
                    &p.f.small,
                    x,
                    y + 40.0 * s + wrong_h,
                    ui.muted,
                    inner,
                );
            }
            Dialog::Give(id) => {
                self.draw_give(p, id, x, y, inner, r[1] + r[3] - FOOT * s);
            }
            Dialog::DeleteSpace => {
                self.draw_tick(p, [x, y, inner], "I understand, delete it for everyone");
                say(y + 42. * s);
            }
            Dialog::LeaveSpace => say(y),
            Dialog::HandOver => {
                self.draw_hand_over(p, [x, y, inner], hand_room);
                say(y + self.hand_over_height(hand_room) * s);
            }
            Dialog::ManageSpace | Dialog::EmptyList => {
                let f = [x, y, inner, 36. * s];
                p.field(f, &self.text, "", self.edit == Some(Edit::Dialog));
                p.hit(f, Hit::DialogField);
                y += 40. * s;
                p.symbols([x, y, inner, 36. * s]);
                y += 38. * s;
                if dialog == Dialog::ManageSpace {
                    p.pill_button(
                        [x, y, inner, 34. * s],
                        "isle-trash",
                        "Delete workspace",
                        Hit::PreviewSpace,
                        false,
                    );
                    y += 38. * s;
                }
                say(y);
            }
            Dialog::CreateView | Dialog::RenameView(_) => {
                let f = [x, y, inner, 36.0 * s];
                let on = self.edit == Some(Edit::Dialog);
                p.field(f, &self.text, "View name", on);
                p.hit(f, Hit::DialogField);
                say(y + 40.0 * s);
            }
            Dialog::WorkedTime(_) => {
                let f = [x, y, 120.0 * s, 36.0 * s];
                let on = self.edit == Some(Edit::Dialog);
                p.field(f, &self.text, "1:30", on);
                p.hit(f, Hit::DialogField);
                say(y + 40.0 * s);
            }
            Dialog::NewColumn(_) => {
                let f = [x, y, inner, 36.0 * s];
                p.field(
                    f,
                    &self.text,
                    "Column name",
                    self.edit == Some(Edit::Dialog),
                );
                p.symbols([x, y + 40. * s + wrong_h, inner, 34. * s]);
                p.hit(f, Hit::DialogField);
                say(y + 40.0 * s);
            }
            _ => {}
        }
        let foot = r[1] + r[3] - FOOT * s;
        let bw = (p.measure(&tr(yes), &p.f.body) + 32.0 * s).max(110.0 * s);
        let no = 110.0 * s;
        let cancel = match dialog {
            Dialog::HandOver => self.hand_over_words(p.lang).2,
            _ => "Cancel",
        };
        p.pill_button(
            [x + inner - bw - no - 8.0 * s, foot, no, 34.0 * s],
            "",
            cancel,
            Hit::DialogNo,
            false,
        );
        let b = [x + inner - bw, foot, bw, 34.0 * s];
        match dialog {
            // Not sure yet: the button is there, and says what is to be ticked first.
            Dialog::DeleteSpace | Dialog::HandOver if !self.dialog_sure => {
                p.pill_button(b, "", yes, Hit::DialogYes, false);
            }
            Dialog::DeleteSpace
            | Dialog::LeaveSpace
            | Dialog::DeleteList(_)
            | Dialog::DeleteColumn(..)
            | Dialog::DeleteFile(..)
            | Dialog::DeleteComment(_)
            | Dialog::ClearDone(_) => p.grave_button(b, yes, Hit::DialogYes),
            _ => p.main_button(b, "", yes, Hit::DialogYes),
        }
    }

    /// What must be ticked before a dialog's main button does anything.
    fn draw_tick(&self, p: &Painter, [x, y, inner]: [f64; 3], words: &str) {
        let (s, ui) = (p.s, p.ui);
        let r = [x, y, inner, 36. * s];
        if p.lit(Hit::DialogSure) {
            p.fill(r, RADIUS * s, ui.card_hover);
        }
        self.small_check(p, [x + 8. * s, y + 10. * s], self.dialog_sure);
        let left = x + 34. * s;
        p.text_mid(
            &tr(words),
            &p.f.body,
            left,
            r,
            ui.text,
            x + inner - left - 8. * s,
        );
        p.hit(r, Hit::DialogSure);
        p.ring_if(Hit::DialogSure, r, RADIUS * s);
    }

    fn draw_hub_chat(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let r = self.modal(p, 640.0 * s, 520.0 * s, false);
        let x = r[0] + 16.0 * s;
        let inner = r[2] - 32.0 * s;
        let foot = r[1] + r[3] - 52.0 * s;
        p.text(
            "Hub chat",
            &p.f.title,
            x,
            r[1] + 12.0 * s,
            ui.text,
            inner - 40.0 * s,
        );
        p.button_icon(
            [x + inner - 34.0 * s, r[1] + 9.0 * s, 34.0 * s, 32.0 * s],
            "isle-close-symbolic",
            Hit::Close,
        );
        let status = self
            .hub_chat
            .status
            .unwrap_or(if self.hub_chat.timed_out() {
                "No reply from the hub. Reopen chat to check history before sending again."
            } else if self.hub_chat.waiting() {
                "Waiting for the hub…"
            } else if self.hub_chat.configured {
                "Only the text you type is sent to Hub chat. Local files are not attached."
            } else {
                "Hub chat is unavailable on this hub"
            });
        let text_top =
            r[1] + 50.0 * s + p.heeded(status, &p.f.small, x, r[1] + 43.0 * s, inner, ui.muted);
        let area = [x, text_top, inner, (foot - 50.0 * s - text_top).max(0.0)];
        // Oldest first, the last ones in sight until the wheel goes back: the person's own at the right.
        let most = inner * 0.8;
        let pad = 14.0 * s;
        let laid: Vec<(bool, Text)> = self
            .hub_chat
            .messages
            .iter()
            .filter_map(|(user, words)| {
                let width = if *user { most - 2.0 * pad } else { inner };
                Some((
                    *user,
                    Text::wrapped(p.g, words, &p.f.body, 0.0, width).ok()?,
                ))
            })
            .collect();
        let taken = |(user, text): &(bool, Text)| text.height + if *user { 32.0 } else { 34.0 } * s;
        let whole: f64 = laid.iter().map(taken).sum();
        let limit = (whole - area[3]).max(0.0);
        self.hub_chat_limit.set(limit);
        let mut y = text_top - limit + self.hub_chat_scroll.min(limit);
        p.clip(area);
        for part in &laid {
            let (user, text) = part;
            if *user {
                let width = text.width + 2.0 * pad;
                let r = [x + inner - width, y, width, text.height + 18.0 * s];
                p.chosen(r, blocks::MENU_RADIUS * s);
                let _ = text.draw(p.c, r[0] + pad, y + 9.0 * s, ui.text);
            } else {
                p.text("Hub assistant", &p.f.small, x, y, ui.muted, inner);
                let _ = text.draw(p.c, x, y + 18.0 * s, ui.text);
            }
            y += taken(part);
        }
        p.unclip();
        if self.hub_chat.messages.iter().any(|(user, _)| !*user) {
            p.pill_button(
                [
                    x,
                    foot - 42.0 * s,
                    p.ink().capsule_width(false, "Copy answer"),
                    32.0 * s,
                ],
                "",
                "Copy answer",
                Hit::HubChatCopy,
                false,
            );
        }
        if self.hub_chat.configured && !self.hub_chat.waiting() && !self.hub_chat.timed_out() {
            let bw = (p.measure(&tr("Send"), &p.f.body) + 32.0 * s).max(80.0 * s);
            let f = [x, foot, inner - bw - 6.0 * s, 36.0 * s];
            p.field(
                f,
                &self.text,
                "Write to Hub chat",
                self.edit == Some(Edit::HubChat),
            );
            p.hit(f, Hit::HubChatField);
            p.main_button(
                [x + inner - bw, foot, bw, 36.0 * s],
                "",
                "Send",
                Hit::HubChatSend,
            );
        }
    }

    fn request_hub_chat(&mut self, op: hosted_chat::Op, text: Option<&str>) -> bool {
        if self.board.hub_chat()
            && let Some(message) = self.hub_chat.request(super::tasks_hub::new_id(), op, text)
        {
            self.board.outbox.push(message);
            return true;
        }
        false
    }

    fn submit_hub_chat(&mut self) {
        if self.over != Some(Over::HubChat) {
            return;
        }
        let text = self.text.clone();
        if text.len() > 4000 {
            self.hub_chat.status = Some("Hub chat messages are limited to 4,000 bytes.");
        } else if self.request_hub_chat(hosted_chat::Op::Send, Some(&text)) {
            self.text.clear();
        }
    }

    pub(super) fn hub_chat_message(&mut self, message: &serde_json::Value) {
        match message["t"].as_str() {
            Some("offline") => self.hub_chat.disconnect(),
            Some("welcome") if self.over == Some(Over::HubChat) => {
                self.hub_chat.disconnect();
                self.request_hub_chat(hosted_chat::Op::Capabilities, None);
            }
            Some("assistant_chat_result") => {
                self.hub_chat_scroll = 0.0;
                if self.hub_chat.reply(message) && self.over == Some(Over::HubChat) {
                    self.request_hub_chat(hosted_chat::Op::History, None);
                }
            }
            _ => {}
        }
    }

    /// What waits for the person and what happened, under the bell.
    pub(super) fn show_feed(&mut self) {
        self.over = Some(Over::Feed);
        self.focus = Some(if !self.board.approvals.waiting.is_empty() {
            Hit::Approval(approvals_view::Press::Open)
        } else if self.board.invites.items.is_empty() {
            Hit::FeedClear
        } else {
            Hit::AcceptInvite(0)
        });
        for note in &mut self.board.feed {
            note.seen = true;
        }
    }

    /// How the person's answer to an invitation went.
    pub(super) fn invite_said(&mut self, said: &crate::invites::Said) {
        use crate::invites::Said;
        let words = match said {
            Said::Joined(one) if one.owner => {
                tr("You are now the owner of \u{201C}{name}\u{201D}").replace("{name}", &one.place)
            }
            Said::Declined(one) if one.owner => {
                tr("You did not take the space. Its owner is told.")
            }
            Said::Gone => tr("It is no longer there: taken back or run out."),
            Said::Joined(one) => tr(if one.board {
                "The board \u{201C}{name}\u{201D} is open to you now"
            } else {
                "You are in \u{201C}{name}\u{201D} now. It is in the menu on the left."
            })
            .replace("{name}", &one.place),
            Said::Declined(_) => tr("The invitation is declined"),
            Said::Failed => {
                self.board.query_invites(super::tasks_hub::new_id());
                tr("The hub did not take the answer. Try again.")
            }
        };
        if *said == Said::Failed {
            self.fail(words);
        } else {
            self.toast = Some(words);
        }
        // The one answered is gone, and the focus was on it.
        if self.over == Some(Over::Feed) {
            self.show_feed();
        }
    }

    fn draw_feed(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        p.hit([0.0, 0.0, w, h], Hit::Scrim);
        let width = (380.0 * s).min(w - 16.0 * s);
        let (line, card) = (52.0 * s, 126.0 * s);
        // Invitations first: they wait for an answer. As many of both as the window has room for.
        let waits = self.board.approvals.waiting.len();
        let first = if waits > 0 { 92.0 * s } else { 0.0 };
        let room = h - BAR * s - 86.0 * s - first;
        let invites = &self.board.invites.items;
        let asked = invites.len().min((room / card).floor().max(1.0) as usize);
        let left = room - asked as f64 * card;
        let notes = self
            .board
            .feed
            .len()
            .min(8)
            .min((left / line).max(0.0) as usize);
        let empty = asked + notes + waits == 0;
        let body =
            first + asked as f64 * card + notes as f64 * line + if empty { 44.0 * s } else { 0.0 };
        // Under its bell in the island.
        let bell = self.rect_of(Hit::Bell);
        let x = (bell[0] + bell[2] / 2.0 - width / 2.0).clamp(8.0 * s, w - width - 8.0 * s);
        let r = [x, BAR * s, width, 70.0 * s + body];
        p.ink().raised(r, blocks::BLOCK_RADIUS);
        p.hit(r, Hit::Scrim.not_scrim());
        let x = r[0] + 16.0 * s;
        let inner = r[2] - 32.0 * s;
        let mut y = r[1] + 16.0 * s;
        p.text("Notifications", &p.f.head, x, y, ui.text, inner * 0.6);
        if !self.board.feed.is_empty() {
            let bw = p.ink().capsule_width(false, &tr("Clear all"));
            let c = [x + inner - bw, y - 6.0 * s, bw, 32.0 * s];
            p.pill_button(c, "", "Clear all", Hit::FeedClear, false);
        }
        y += 40.0 * s;
        if empty {
            p.text("Nothing new", &p.f.body, x, y + 6.0 * s, ui.muted, inner);
            return;
        }
        if waits > 0 {
            let sheet = [x - 6.0 * s, y, inner + 12.0 * s, first - 8.0 * s];
            p.fill(sheet, RADIUS * s, ui.surface);
            let at = x + 6.0 * s;
            p.icon("isle-bot", at, y + 13.0 * s, 16.0 * s, ui.accent);
            let (words, wide) = (at + 26.0 * s, inner - 32.0 * s);
            let count = tr("Assistants wait for your decision: {count}")
                .replace("{count}", &waits.to_string());
            p.text(&count, &p.f.nav.strong, words, y + 10.0 * s, ui.text, wide);
            let hit = Hit::Approval(approvals_view::Press::Open);
            let show = p.ink().capsule_width(false, &tr("Show"));
            let c = [words, y + 41.0 * s, show, 32.0 * s];
            p.pill_button(c, "", "Show", hit, true);
            y += first;
        }
        for (i, invite) in invites.iter().take(asked).enumerate() {
            let sheet = [x - 6.0 * s, y, inner + 12.0 * s, card - 8.0 * s];
            p.fill(sheet, RADIUS * s, ui.surface);
            let at = x + 6.0 * s;
            p.icon("isle-invite", at, y + 13.0 * s, 16.0 * s, ui.accent);
            let (words, wide) = (at + 26.0 * s, inner - 32.0 * s);
            p.text(
                &invite.place,
                &p.f.nav.strong,
                words,
                y + 10.0 * s,
                ui.text,
                wide,
            );
            let from = if invite.owner {
                tr("{name} offers to make you the owner").replace("{name}", &invite.inviter)
            } else if invite.inviter.is_empty() {
                tr("You are invited")
            } else {
                tr("{name} invites you").replace("{name}", &invite.inviter)
            };
            let what = tr(if invite.board { "Board" } else { "Space" });
            // Who asks on a line, what they give on the next: a long name hides neither.
            let more = if invite.owner {
                what
            } else {
                format!("{what} \u{b7} {}", tr(member_role(&invite.role)))
            };
            let accept = if invite.owner {
                "Become the owner"
            } else {
                "Accept"
            };
            p.text(&from, &p.f.small, words, y + 33.0 * s, ui.muted, wide);
            p.text(&more, &p.f.small, words, y + 51.0 * s, ui.muted, wide);
            let yes = p.ink().capsule_width(false, &tr(accept));
            let c = [words, y + 75.0 * s, yes, 32.0 * s];
            p.pill_button(c, "", accept, Hit::AcceptInvite(i), true);
            if invite.owner || self.board.invites.may_decline {
                let no = p.ink().capsule_width(false, &tr("Decline"));
                let c = [words + yes + 8.0 * s, y + 75.0 * s, no, 32.0 * s];
                p.pill_button(c, "", "Decline", Hit::DeclineInvite(i), false);
            }
            y += card;
        }
        for (i, note) in self.board.feed.iter().take(notes).enumerate() {
            let row = [x - 6.0 * s, y, inner + 12.0 * s, 48.0 * s];
            let hit = Hit::FeedItem(i);
            p.ink().tint(row, RADIUS * s, p.state(hit));
            p.wrapped(&note.text, &p.f.small, x, y + 6.0 * s, inner, ui.text);
            p.hit(row, hit);
            p.ring_if(hit, row, RADIUS * s);
            y += line;
        }
    }

    // Input.

    fn hit_at(&self, x: f64, y: f64) -> Option<Hit> {
        self.targets
            .borrow()
            .iter()
            .rev()
            .find(|(r, _)| inside(*r, x, y))
            .map(|(_, h)| *h)
            .filter(|h| *h != Hit::Scrim.not_scrim())
    }

    /// Whether (`x`, `y`) is the frame's: at the window's top, with nothing to press there.
    pub(super) fn free_at(&self, x: f64, y: f64) -> bool {
        y < BAR * self.scale() && self.over.is_none() && self.hit_at(x, y).is_none()
    }

    fn column_at(&self, x: f64, y: f64) -> Option<usize> {
        let strip = self.strip.get();
        if strip.pitch <= 0. || self.over.is_some() || self.menu_over || self.covered() {
            return None;
        }
        let (left, right) = self.middle();
        let start = left;
        let top = self.strip_top.get();
        if x < start || x >= right || y < top || y >= f64::from(self.size.1) {
            return None;
        }
        let index = ((x - start + self.pan.get()) / strip.pitch).floor() as usize;
        let l = self.board.list(self.board_shown()?)?;
        (index < l.columns.len()).then_some(index)
    }

    pub fn column_tick(&mut self) -> bool {
        if self.dragging.is_some() {
            return self.drag_tick();
        }
        if !self.column_drag.as_ref().is_some_and(|d| d.active) {
            return false;
        }
        let (x, y) = self.pointer;
        if y < 0. || y > f64::from(self.size.1) {
            return false;
        }
        let toward = self.pan_toward(x);
        toward != 0. && self.pan_to(self.pan.get() + toward * 12. * self.scale())
    }

    /// Which way something held at `x` pans a board: from its first and last 48 px and the page's margin beyond them.
    fn pan_toward(&self, x: f64) -> f64 {
        let s = self.scale();
        let (left, right) = self.middle();
        let margin = 12. * s;
        let after = if self.side_open() {
            margin
        } else {
            self.edge()
        };
        if x < left - margin || x > right + after {
            0.
        } else if x < left + 48. * s {
            -1.
        } else if x > right - 48. * s {
            1.
        } else {
            0.
        }
    }

    fn end_column_drag(&mut self) -> Option<ColumnDrag> {
        let drag = self.column_drag.take()?;
        if drag.active {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(
                    Some(self.hwnd),
                    COLUMN_TIMER,
                );
            }
        }
        Some(drag)
    }

    pub fn cancel_drag(&mut self) -> bool {
        let column = self.end_column_drag().is_some();
        let task = self.put_down().is_some();
        // An edge let go by Esc is back where it was.
        let column = match self.widening.take() {
            Some(was) => {
                self.panels = was.kept;
                true
            }
            None => column,
        };
        if column || task {
            self.pressed = None;
            self.row_click = None;
        }
        column || task
    }

    pub fn column_cursor(&self) -> bool {
        self.column_drag.is_some()
            || self.widening.is_some()
            || matches!(self.hover, Some(Hit::ColumnHead(_) | Hit::Edge(_)))
    }

    /// The pointer moved; whether to draw again.
    pub fn pointer(&mut self, x: i32, y: i32, held: bool) -> bool {
        let (x, y) = (f64::from(x), f64::from(y));
        self.pointer = (x, y);
        let distance = (x - self.press_at.0).hypot(y - self.press_at.1);
        let threshold = 6. * self.scale();
        if held && let Some(drag) = self.column_drag.as_mut() {
            if !drag.active && distance > threshold {
                drag.active = true;
                self.row_click = None;
                self.hover = None;
                unsafe {
                    windows::Win32::UI::WindowsAndMessaging::SetTimer(
                        Some(self.hwnd),
                        COLUMN_TIMER,
                        20,
                        None,
                    );
                }
            }
            return drag.active;
        }
        if held && let Some(was) = self.widening {
            let by = (x - self.press_at.0) / self.scale();
            let out = if was.edge == Wide::Menu { by } else { -by };
            if by.abs() < 1.0 {
                return false;
            }
            self.widen(was.edge, was.from + out);
            return true;
        }
        if held && self.pressed == Some(Hit::Thumb) {
            let strip = self.strip.get();
            return self
                .pan_to(self.pan_start + (x - self.press_at.0) * strip.limit / strip.travel());
        }
        if held && self.selecting {
            self.note_dragged(x, y);
            return true;
        }
        if held && self.pressed == Some(Hit::Viewer(note_view::Viewing::Picture)) {
            self.view_drag(false, x, y);
            return true;
        }
        if held && self.dragging.is_none() && self.over.is_none() && distance > threshold {
            self.pick_up();
        }
        if self.dragging.is_some() {
            return true;
        }
        let hover = self.hit_at(x, y);
        let changed = hover != self.hover;
        self.hover = hover;
        if changed {
            self.rested = false;
            use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
            // Safety: this window's own timer.
            unsafe {
                let _ = KillTimer(Some(self.hwnd), REST_TIMER);
                if hover.is_some_and(|hit| self.explain(hit).is_some()) {
                    SetTimer(Some(self.hwnd), REST_TIMER, REST, None);
                }
            }
        }
        changed
    }

    /// `REST_TIMER` came: whether there is something to say of what the pointer is on.
    pub fn rest(&mut self) -> bool {
        let _ = unsafe {
            windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(self.hwnd), REST_TIMER)
        };
        self.rested = self.hover.is_some_and(|hit| self.explain(hit).is_some());
        self.rested
    }

    pub fn leave(&mut self) -> bool {
        self.rested = false;
        self.pointer = (-1.0, -1.0);
        self.hover.take().is_some()
    }

    pub fn press(&mut self, x: i32, y: i32) {
        let (x, y) = (f64::from(x), f64::from(y));
        self.cancel_drag();
        self.pressed = self.hit_at(x, y);
        if let Some(Hit::ColumnHead(from)) = self.pressed
            && let Some(list) = self.board_shown()
            && let Some(board) = self.board.list(list)
            && from < board.columns.len()
            && self.edit.is_none()
            && !self.covered()
        {
            self.column_drag = Some(ColumnDrag {
                list,
                from,
                original: board.columns.clone(),
                active: false,
            });
        }
        if let Some(Hit::Edge(edge)) = self.pressed {
            self.widening = Some(Widening {
                edge,
                from: self.wide_now(edge),
                kept: self.panels,
            });
        }
        self.press_at = (x, y);
        // Pressed, so known: nothing over what it opens.
        self.rested = false;
        self.pan_start = self.pan.get();
        self.ringed = false;
        // The note is typed in where it is pressed, and selected by going on with the button held.
        self.selecting = false;
        if self.pressed == Some(Hit::Note)
            && let Side::Task(id) = self.side
            && self.board.task_writable(id)
            && self.over.is_none()
        {
            self.note_pressed(x, y);
        }
        if self.pressed == Some(Hit::Viewer(note_view::Viewing::Picture)) {
            self.view_drag(true, x, y);
        }
    }

    /// The note kept as it is so far, while it is typed.
    pub fn keep_note(&mut self) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(self.hwnd), NOTE_TIMER);
        }
        if self.edit == Some(Edit::Note) {
            self.save_pad();
        }
    }

    /// The board goes sideways until a column is in sight.
    fn show_column(&mut self, column: usize) {
        let pitch = self.strip.get().pitch;
        let (left, right) = self.middle();
        let start = column as f64 * pitch;
        let last = start + pitch - page_view::GAP * self.scale() - (right - left);
        self.pan_to(self.pan.get().max(last).min(start));
    }

    /// The button let go: what was pressed and let go on, done.
    pub fn release(&mut self, x: i32, y: i32) {
        let (x, y) = (f64::from(x), f64::from(y));
        if let Some(drag) = self.end_column_drag()
            && drag.active
        {
            self.pressed = None;
            self.row_click = None;
            self.head_click = None;
            if self.board_shown() == Some(drag.list)
                && self
                    .board
                    .list(drag.list)
                    .is_some_and(|l| l.columns == drag.original)
                && let Some(to) = self.column_at(x, y)
                && self.board.move_column(drag.list, drag.from, to)
            {
                self.focus = Some(Hit::ColumnMenu(to));
                self.show_column(to);
            }
            return;
        }
        if let Some(was) = self.widening.take() {
            self.pressed = None;
            self.focus = Some(Hit::Edge(was.edge));
            let still = self.panels == was.kept;
            let twice = self.edge_click.take().is_some_and(|(at, edge)| {
                let most =
                    unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() };
                still && edge == was.edge && at.elapsed().as_millis() <= u128::from(most)
            });
            if twice {
                self.widen(was.edge, 0.0);
            } else if still {
                self.edge_click = Some((Instant::now(), was.edge));
            } else {
                self.widen(was.edge, self.wide_now(was.edge));
            }
            return;
        }
        if std::mem::take(&mut self.selecting) {
            self.noted.reveal.set(true);
            self.pressed = None;
            return;
        }
        if self.dragging.is_some() {
            self.row_click = None;
            self.pressed = None;
            self.land();
            return;
        }
        // Opening the side panel can reflow the board under the second click.
        if let Some((at, id, px, py)) = self.row_click.take()
            && (self.side == Side::Task(id) || self.side == Side::Nothing)
            && self.board.task(id).is_some()
            && self.over.is_none()
            && self.pop.is_none()
            && at.elapsed().as_millis()
                <= unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() }
                    as u128
            && (x - px).abs().max((y - py).abs()) <= 4. * self.scale()
        {
            self.pressed = None;
            // The first click of the two closed it, if it was open.
            if self.side == Side::Nothing {
                self.open_task(id, Some(Hit::Row(id)));
            }
            self.expanded = true;
            self.panel_scroll = 0.;
            self.talk_scroll = 0.;
            self.focus = Some(Hit::Note);
            return;
        }
        let hit = self.hit_at(x, y);
        let head = self.head_click.take();
        if hit.is_some() && hit == self.pressed.take() {
            let hit = hit.unwrap_or(Hit::Scrim);
            if let Hit::Column(i) | Hit::ColumnHead(i) = hit
                && y < self.rect_of(Hit::Column(i))[1] + 44. * self.scale()
                && self.edit.is_none()
                && let Some(list) = self.board_shown()
                && self.board.columns_editable(list)
                && let Some(name) = self
                    .board
                    .list(list)
                    .and_then(|l| l.columns.get(i))
                    .map(|c| c.name.clone())
            {
                let twice = head.is_some_and(|(at, column, px, py)| {
                    column == i
                        && at.elapsed().as_millis()
                            <= unsafe {
                                windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime()
                            } as u128
                        && (x - px).abs().max((y - py).abs()) <= 4. * self.scale()
                });
                if twice {
                    self.start_edit(Edit::RenameColumn(i), name);
                    return;
                }
                self.head_click = Some((Instant::now(), i, x, y));
            }
            if let Hit::Row(id) | Hit::Check(id) = hit
                && super::field::key_down(VK_CONTROL)
                && self.over.is_none()
                && self.toggle_pick(id)
            {
                return;
            }
            if let Hit::Row(id) = hit
                && !self.picking()
            {
                self.row_click = Some((Instant::now(), id, x, y));
            }
            self.focus = Some(hit);
            self.activate(hit, false);
        } else if hit.is_none() && self.pressed.take().is_none() {
            self.finish_edit(true);
        }
    }

    /// A right click: a task's quick actions, without opening it.
    pub fn context(&mut self, x: i32, y: i32) -> bool {
        let (x, y) = (f64::from(x), f64::from(y));
        if self.over.is_some() {
            return false;
        }
        match self.hit_at(x, y) {
            Some(hit) => self.context_on(hit, x, y),
            None => false,
        }
    }

    /// The menu of what `hit` is (a task, a list), opened at (`x`, `y`); whether there was one.
    fn context_on(&mut self, hit: Hit, x: f64, y: f64) -> bool {
        match hit {
            Hit::Row(id) | Hit::Check(id) | Hit::RowMenu(id) | Hit::RowDelete(id) => {
                self.open_pop(PopKind::Row(id), [x, y, 0.0, 0.0], Some(Hit::Row(id)));
                true
            }
            Hit::SpacesMenu if self.board.teams() => {
                self.open_pop(PopKind::Spaces, [x, y, 0.0, 0.0], Some(hit));
                true
            }
            Hit::Workspace(i) | Hit::WorkspaceMenu(i) => {
                if let Some(space) = self.board.shared_spaces().get(i) {
                    self.open_pop(
                        PopKind::Workspace(space.id.clone()),
                        [x, y, 0.0, 0.0],
                        Some(hit),
                    );
                    true
                } else {
                    false
                }
            }
            Hit::Nav(View::List(id)) | Hit::ListMenu(id) if !self.list_actions(id).is_empty() => {
                self.open_pop(
                    PopKind::ListMenu(id),
                    [x, y, 0.0, 0.0],
                    Some(Hit::Nav(View::List(id))),
                );
                true
            }
            Hit::Column(i) | Hit::ColumnHead(i) | Hit::ColumnMenu(i)
                if i != usize::MAX
                    && self
                        .board_shown()
                        .is_some_and(|list| self.board.columns_editable(list)) =>
            {
                self.open_pop(
                    PopKind::ColumnMenu(i),
                    [x, y, 0.0, 0.0],
                    Some(Hit::ColumnMenu(i)),
                );
                true
            }
            _ => false,
        }
    }

    fn pan_to(&mut self, offset: f64) -> bool {
        let prev = self.pan.replace(offset.clamp(0., self.strip.get().limit));
        if prev == self.pan.get() {
            return false;
        }
        self.row_click = None;
        self.hover = None;
        if matches!(
            self.focus,
            Some(Hit::Row(_) | Hit::Check(_) | Hit::QuickColumn(_) | Hit::ColumnMenu(_))
        ) && self.edit.is_none()
            && self.side == Side::Nothing
        {
            self.focus = None;
        }
        true
    }

    fn pan_column(&mut self, right: bool) -> bool {
        let step = self.strip.get().pitch;
        self.pan_to(self.pan.get() + if right { step } else { -step })
    }

    pub fn wheel(&mut self, delta: i32, sideways: bool, shift: bool) -> bool {
        let step = f64::from(delta) / 120.0 * 48.0 * self.scale();
        self.scroll_by(step, sideways, shift || self.most_scroll.get() <= 0.0)
    }

    /// Whether a finger dragged from here moves the page: what is there to be dragged goes with it itself.
    pub fn finger_pans(&self, x: i32, y: i32) -> bool {
        self.over != Some(Over::Viewer)
            && !matches!(
                self.hit_at(f64::from(x), f64::from(y)),
                Some(Hit::Edge(_) | Hit::Track | Hit::Thumb)
            )
    }

    /// A page dragged by a finger: what is under where it came down goes with it.
    pub fn finger(&mut self, pan: super::touch::Pan) -> bool {
        if pan.begins {
            self.pointer = (f64::from(pan.at.0), f64::from(pan.at.1));
            self.hover = None;
        }
        let (x, y) = (f64::from(pan.by.0), f64::from(pan.by.1));
        let down = y != 0.0 && self.scroll_by(y, false, false);
        // To the left shows what is on the right.
        (x != 0.0 && self.over.is_none() && self.scroll_by(-x, true, false)) || down
    }

    /// What is under the pointer moved by `step` pixels; `across`: a board goes sideways by it.
    fn scroll_by(&mut self, step: f64, sideways: bool, across: bool) -> bool {
        if self.over == Some(Over::HubChat) {
            let before = self.hub_chat_scroll;
            self.hub_chat_scroll = (before + step).clamp(0.0, self.hub_chat_limit.get());
            return before != self.hub_chat_scroll;
        }
        if self.over == Some(Over::Files) {
            return self.files_wheel(step);
        }
        if self.over == Some(Over::Approvals) {
            return self.approvals_wheel(step);
        }
        if self.over == Some(Over::Time) {
            return self.time_wheel(step);
        }
        if self.over == Some(Over::Search) {
            return self.search_wheel(step);
        }
        if self.over == Some(Over::Past) {
            return self.past_wheel(step);
        }
        if self.over == Some(Over::Auto) {
            return self.auto_wheel(step);
        }
        if self.over == Some(Over::Repeat) {
            return self.repeat_wheel(step);
        }
        if self.over == Some(Over::Routine) {
            return self.routine_wheel(step);
        }
        if self.over == Some(Over::Dialog) && matches!(self.dialog, Some(Dialog::Give(_))) {
            return self.give_wheel(step);
        }
        if self.over == Some(Over::Pop) {
            let before = self.pop_at.get();
            self.pop_scroll = (before - step).clamp(0.0, self.most_pop.get());
            // The keys' ring would bring it back.
            self.ringed = false;
            return before != self.pop_scroll;
        }
        if self.over == Some(Over::Viewer) {
            return self.view_wheel(step);
        }
        if self.over.is_some() {
            return false;
        }
        let over = self.menu_over && self.narrow();
        let (x, y) = self.pointer;
        if !self.full_task() && x < self.rail_width(over) && y > BAR * self.scale() {
            let before = self.menu_scroll;
            self.menu_scroll = (self.menu_scroll - step).clamp(0.0, self.most_menu.get());
            return before != self.menu_scroll;
        }
        // The second column of an open task goes by on its own.
        if self.side_open() && inside(self.talk_rect.get(), x, y) {
            let before = self.talk_scroll;
            self.talk_scroll = (before - step).clamp(0.0, self.most_talk.get());
            return before != self.talk_scroll;
        }
        if self.side_open() && (self.covered() || inside(self.side_rect(), x, y)) {
            let before = self.panel_scroll;
            self.panel_scroll = (self.panel_scroll - step).clamp(0.0, self.most_panel.get());
            return before != self.panel_scroll;
        }
        if self.strip.get().limit > 0.
            && !self.menu_over
            && (sideways
                || across
                || matches!(
                    self.hit_at(self.pointer.0, self.pointer.1),
                    Some(Hit::Track | Hit::Thumb | Hit::Pan(_))
                ))
        {
            return self.pan_to(self.pan.get() + if sideways { step } else { -step * 2. });
        }
        if sideways {
            return false;
        }
        let before = self.scroll;
        self.scroll = (self.scroll - step).clamp(0.0, self.most_scroll.get());
        before != self.scroll
    }

    /// A new task, typed where this page takes one; else in a window of its own.
    fn new_task(&mut self, keyboard: bool) {
        if self.menu_over {
            self.menu_over = false;
        }
        if self.covered() {
            self.close_side(false);
        }
        if self.waiting() {
            self.toast = Some(tr("Your tasks show here once this computer reaches it."));
            return;
        }
        if !self.may_add_here() {
            self.go(View::All);
        }
        let hit = match self.view {
            View::Next7 => Hit::QuickDay(now().day.number()),
            View::Calendar => Hit::CalAdd,
            View::List(id) if !self.board.writable(id) => Hit::CalAdd,
            View::List(id) => match self.look(id) {
                BoardLook::Columns => Hit::QuickColumn(0),
                BoardLook::Calendar => Hit::CalAdd,
                BoardLook::Rows => Hit::Quick,
            },
            _ => Hit::Quick,
        };
        self.scroll = 0.0;
        self.activate(hit, keyboard);
    }

    fn go(&mut self, view: View) {
        if (view, false) != self.page() {
            self.keep_spot();
        }
        self.show(view);
    }

    /// The page in sight: its view, and whether it is "Assigned to me".
    fn page(&self) -> (View, bool) {
        (self.view, self.mine())
    }

    /// The page in sight, for Back.
    fn spot(&self) -> Spot {
        Spot {
            page: self.page(),
            scroll: self.scroll,
            pan: self.pan.get(),
        }
    }

    /// Another page is asked for: Back comes to this one, and Forward has nowhere to go.
    fn keep_spot(&mut self) {
        self.ahead.clear();
        self.behind.push(self.spot());
        if self.behind.len() > SPOTS {
            self.behind.remove(0);
        }
    }

    /// Back (Alt+Left, the mouse's side button), or Forward: what is open over the page closes first, then the page
    /// before it comes as it was left. Words typed in a dialog are kept: it stays.
    pub(super) fn travel(&mut self, ahead: bool, keyboard: bool) {
        if self.cancel_drag() {
            return;
        }
        if self.over.is_some() {
            if !ahead && self.typed_over().is_none() {
                self.close_over(keyboard);
            }
            return;
        }
        if !ahead && self.menu_over && self.narrow() {
            self.menu_over = false;
            return;
        }
        if !ahead && self.side_open() {
            self.close_side(keyboard);
            return;
        }
        let here = self.spot();
        let to = loop {
            let way = if ahead {
                &mut self.ahead
            } else {
                &mut self.behind
            };
            let Some(spot) = way.pop() else {
                return;
            };
            let there = match spot.page.0 {
                View::List(id) => self.board.list(id).is_some(),
                View::Custom(id) => self.saved_view(id).is_some(),
                _ => true,
            };
            if there && spot.page != here.page {
                break spot;
            }
        };
        if ahead {
            self.behind.push(here);
        } else {
            self.ahead.push(here);
        }
        let (view, mine) = to.page;
        if mine {
            self.show_mine();
        } else {
            self.show(view);
        }
        self.scroll = to.scroll;
        self.pan.set(to.pan);
        self.focus = Some(if mine { Hit::Mine } else { Hit::Nav(view) });
        self.ringed = keyboard;
    }

    fn go_mine(&mut self) {
        if !self.mine() {
            self.keep_spot();
        }
        self.show_mine();
    }

    fn show_mine(&mut self) {
        self.show(View::All);
        if !self.mine() {
            // As All tasks was left, for when it is opened again.
            let left = Sift {
                filter: std::mem::take(&mut self.filter),
                tag: self.tag.take(),
                assignee: self.assignee.take(),
                scope: self.scope.take(),
                more: std::mem::take(&mut self.more),
            };
            self.sifts.insert(View::All, left);
        }
        self.assignee = Some(self.board.me.0.clone());
    }

    fn sift(&mut self, sift: Sift) {
        (self.filter, self.tag, self.more) = (sift.filter, sift.tag, sift.more);
        (self.assignee, self.scope) = (sift.assignee, sift.scope);
    }

    fn show(&mut self, view: View) {
        self.cancel_drag();
        self.picked = None;
        // A change of list must not leave the previous space's editor on screen.
        if let Side::Task(id) = self.side
            && (self.view != view
                || matches!(view, View::List(list) if self.board.task(id).is_none_or(|t| t.list != list)))
        {
            self.close_side(false);
            self.focus = Some(Hit::Nav(view));
        } else {
            self.finish_edit(true);
        }
        if self.view != view {
            self.fresh.clear();
        }
        self.pages = [0; 2];
        // "Assigned to me" is All tasks as the menu asks for it, not as the person left it.
        if !self.mine() {
            let sift = Sift {
                filter: std::mem::take(&mut self.filter),
                tag: self.tag.take(),
                assignee: self.assignee.take(),
                scope: self.scope.take(),
                more: std::mem::take(&mut self.more),
            };
            self.sifts.insert(self.view, sift);
        }
        let sift = self.sifts.remove(&view).unwrap_or_default();
        let sift = match view {
            View::Custom(id) => self.saved_view(id).map_or(sift, Sift::of),
            _ => sift,
        };
        self.sift(sift);
        self.destination = None;
        self.view = view;
        self.note_place();
        self.show_page_done();
        self.pan.set(0.);
        self.scroll = 0.0;
        if self.side == Side::Suggestions && view != View::MyDay {
            self.side = Side::Nothing;
        }
        if view == View::Calendar {
            self.cal_start = self.period_start(now().day);
        }
        if self.narrow() {
            self.menu_over = false;
        }
    }

    /// The page's name in the file of pages.
    fn page_name(&self) -> String {
        match self.view {
            View::MyDay => "my_day".into(),
            View::Next7 => "next7".into(),
            View::All => "all".into(),
            View::Hot => "hot".into(),
            View::Calendar => "calendar".into(),
            View::Custom(id) => format!("view-{id}"),
            View::List(id) => match self.board.list(id).map(|l| l.hub.as_str()) {
                Some(hub) if !hub.is_empty() => hub.to_owned(),
                _ => format!("list-{id}"),
            },
        }
    }

    fn show_page_done(&mut self) {
        self.board.page_done = self.pages_done.get(&self.page_name()).copied();
    }

    /// Done tasks shown or not on the page in sight alone, also at the next start.
    fn set_page_done(&mut self, on: bool) {
        self.pages_done.insert(self.page_name(), on);
        self.keep_pages();
    }

    fn keep_pages(&mut self) {
        self.show_page_done();
        if let Some(person) = &self.pages_of
            && let Some(dir) = super::sync::dir()
        {
            let mark =
                |(page, on): (&String, &bool)| format!("{}{page}", if *on { '+' } else { '-' });
            let pages = self.pages_done.iter().map(mark).collect();
            crate::own_menu::save(&dir, crate::own_menu::PAGES, person, pages);
        }
    }

    /// How pages were left and come back to, with `all` the one in sight too.
    fn forget_pages(&mut self, all: bool) {
        self.sifts.clear();
        self.behind.clear();
        self.ahead.clear();
        if all {
            self.sift(Sift::default());
        }
    }

    /// Signed out: nothing of that person is left for whoever is here next.
    pub(super) fn signed_out(&mut self) {
        self.forget_pages(true);
        (self.toast, self.lost) = (None, None);
    }

    /// What this person chose for their pages; the filters of whoever was here before go.
    fn pages_came(&mut self) {
        let whose = Some(self.board.me.0.clone());
        if self.pages_of == whose {
            return;
        }
        let another = std::mem::replace(&mut self.pages_of, whose).is_some();
        if matches!(self.view, View::Custom(id) if self.saved_view(id).is_none()) {
            self.go(View::MyDay);
        }
        self.forget_pages(another);
        if let Some(dir) = super::sync::dir() {
            self.pages_done = crate::own_menu::load(&dir, crate::own_menu::PAGES, &self.board.me.0)
                .iter()
                .filter_map(|page| {
                    let on = page.starts_with('+');
                    Some((page.get(1..)?.to_owned(), on))
                })
                .collect();
        }
        self.show_page_done();
    }

    fn grouping_options(&self) -> Vec<GroupBy> {
        match self.view {
            View::List(id) => self.board.groupings(id),
            _ => Vec::new(),
        }
    }

    /// What the rows of the list in sight are grouped by: as chosen, while the list still has that.
    fn grouping(&self) -> GroupBy {
        let View::List(id) = self.view else {
            return GroupBy::Due;
        };
        let by = self.groupings.get(&self.board.list_key(id)).copied();
        by.filter(|by| self.look(id) == BoardLook::Rows && self.board.groupings(id).contains(by))
            .unwrap_or_default()
    }

    /// Every task of the page in sight again.
    fn clear_filters(&mut self) {
        if self.scoped() {
            self.scope = None;
            self.destination = None;
        }
        self.assignee = None;
        self.filter = Filter::Everything;
        self.tag = None;
        self.more = Default::default();
        self.pages = [0; 2];
    }

    /// A name asked for: of a new view, or another one for `old`.
    fn ask_view(&mut self, old: Option<u32>) {
        self.finish_edit(true);
        let name = match old {
            Some(id) => self
                .saved_view(id)
                .map(|view| view.name.clone())
                .unwrap_or_default(),
            None => self.choice_words(&self.choice()),
        };
        let name = super::ru::bare(&name);
        self.dialog = Some(old.map_or(Dialog::CreateView, Dialog::RenameView));
        self.show_dialog();
        self.start_edit(Edit::Dialog, name);
        self.focus = Some(Hit::DialogField);
    }

    /// What was just written is seen: a filter that leaves it out goes.
    fn show_added(&mut self, id: u32) {
        let seen = |t: &planner::Task| self.visible_task(t, now().day);
        if !self.mine()
            && !matches!(self.view, View::Custom(_))
            && self.board.task(id).is_some_and(|t| !seen(t))
        {
            self.clear_filters();
        }
    }

    /// Settings' Theme and Tasks page as they are now: the window light or dark, its week, its morning hour.
    pub fn set_prefs(&mut self, prefs: planner::Prefs) {
        if prefs == self.board.prefs {
            return;
        }
        // Changed for every page at once: no page keeps its own.
        if prefs.show_done != self.board.prefs.show_done && !self.pages_done.is_empty() {
            self.pages_done.clear();
            self.keep_pages();
        }
        self.board.prefs = prefs;
        self.cal_start = self.period_start(now().day);
        self.theme();
    }

    fn period_start(&self, day: Day) -> Day {
        match self.period {
            7 => planner::week_of(day, self.board.prefs.week_start),
            MONTH => planner::month_grid(day, self.board.prefs.week_start)[0],
            _ => day,
        }
    }

    /// The first day of the month the calendar shows: its page begins at most six days before it.
    pub(super) fn cal_month(&self) -> Day {
        Day {
            day: 1,
            ..self.cal_start.add(10)
        }
    }

    pub fn period(&self) -> u8 {
        self.period
    }

    /// As many days as the calendar showed the last time.
    pub fn set_period(&mut self, days: u8) {
        if PERIODS.iter().any(|(n, _)| *n == days) {
            self.period = days;
            self.cal_start = self.period_start(now().day);
        }
    }

    fn open_task(&mut self, id: u32, from: Option<Hit>) {
        self.picked = None;
        self.finish_edit(true);
        if self.side != Side::Task(id) {
            self.panel_scroll = 0.0;
            self.talk_scroll = 0.0;
            self.noted.pictures.clear();
            // Its comments, asked of the hub (they are not sent with the tasks).
            if let Some(task) = self.board.task(id).filter(|t| !t.hub.is_empty()) {
                let ask = serde_json::json!({"t": "comments", "task_id": task.hub});
                self.board.outbox.push(ask);
            }
        }
        self.expanded = false;
        self.side = Side::Task(id);
        self.opened_from = from;
        self.ask_work();
    }

    /// The right closed; the focus back where the task was opened from.
    fn close_side(&mut self, keyboard: bool) {
        self.finish_edit(true);
        self.expanded = false;
        self.side = Side::Nothing;
        self.focus = self.opened_from.take().or(Some(Hit::Quick));
        self.ringed = keyboard;
    }

    fn open_pop(&mut self, kind: PopKind, under: [f64; 4], from: Option<Hit>) {
        self.finish_edit(true);
        self.pop = Some(Pop { kind, under, from });
        self.pop_typed = None;
        self.over = Some(Over::Pop);
        // One of several that is chosen is where it opens, a few others in sight above it.
        let at = self.chosen_item().unwrap_or(0);
        self.focus = Some(Hit::Pop(at));
        self.pop_scroll = at.saturating_sub(3) as f64 * blocks::ROW * self.scale();
    }

    fn chosen_item(&self) -> Option<usize> {
        let kind = &self.pop.as_ref()?.kind;
        let one = matches!(
            kind,
            PopKind::List
                | PopKind::Stage
                | PopKind::Repeat
                | PopKind::Filter
                | PopKind::Groups
                | PopKind::Sort
                | PopKind::Period
                | PopKind::Priority(_)
        );
        let items = one.then(|| self.pop_items(kind, lang(), true))?;
        items.iter().position(|(_, _, on)| *on)
    }

    /// Several are ticked one after another: the menu stays, where it was.
    fn keep_pop(&mut self, pop: Pop, scrolled: f64, index: usize) {
        self.open_pop(pop.kind, pop.under, pop.from);
        self.pop_scroll = scrolled;
        self.focus = Some(Hit::Pop(index));
    }

    /// A letter while a menu is open: to the item that starts with what was typed just before it too, as in Windows'
    /// own lists; the same letter again goes to the next one. Whether it was taken.
    pub fn menu_letter(&mut self, c: char) -> bool {
        if self.over != Some(Over::Pop) || self.edit.is_some() || !c.is_alphanumeric() {
            return false;
        }
        let Some(pop) = &self.pop else {
            return false;
        };
        let plain = |words: &str| words.trim().to_lowercase().replace('ё', "е");
        let names: Vec<String> = self
            .pop_items(&pop.kind, lang(), true)
            .iter()
            .map(|(name, _, _)| {
                plain(name)
                    .trim_start_matches(['\u{2060}', '#', '«', '"', ' '])
                    .to_owned()
            })
            .collect();
        let before = self
            .pop_typed
            .take()
            .filter(|(_, at)| at.elapsed() < MENU_TYPING)
            .map_or(String::new(), |(typed, _)| typed);
        let c = plain(&c.to_string());
        let again = before == c;
        let typed = if again { before } else { before + &c };
        let here = match self.focus {
            Some(Hit::Pop(i)) => i,
            _ => 0,
        };
        // A new first letter looks past the one it is on; a longer word may be that one still.
        let from = here + usize::from(typed.chars().count() == 1);
        let found = (0..names.len())
            .map(|i| (from + i) % names.len())
            .find(|i| names[*i].starts_with(&typed));
        self.pop_typed = Some((typed, Instant::now()));
        if let Some(i) = found {
            self.focus = Some(Hit::Pop(i));
            self.ringed = true;
        }
        true
    }

    /// The dialog said in `dialog`, over what has the focus now; its own focus is set after.
    fn show_dialog(&mut self) {
        if self.over != Some(Over::Dialog) {
            self.over_from = self.focus;
        }
        // What is typed under it is kept, and nothing more goes there.
        if self.edit != Some(Edit::Dialog) {
            self.finish_edit(true);
        }
        self.over = Some(Over::Dialog);
    }

    /// Words typed in a dialog, for the assistant or as an address: a stray click beside them does not throw them
    /// away, as on the web. Esc and Cancel do.
    fn typed_over(&self) -> Option<Hit> {
        let field = match (self.over?, self.edit) {
            (Over::Dialog, None | Some(Edit::Dialog)) => Hit::DialogField,
            (Over::HubChat, _) => Hit::HubChatField,
            (Over::Team(_), Some(Edit::InviteEmail(id))) => Hit::InviteEmail(id),
            _ => return None,
        };
        let text = self.text.trim();
        (!text.is_empty() && text != self.edit_from.trim()).then_some(field)
    }

    fn close_over(&mut self, keyboard: bool) {
        let from = self.pop.take().and_then(|p| p.from);
        let remind = self.picker.is_some_and(|p| p.remind);
        let until = self.picker.is_some_and(|p| p.until);
        let was = self.over.take();
        if matches!(was, Some(Over::Team(_))) {
            self.inviting = None;
            self.recipient = None;
            self.team_open = None;
            self.team_out = false;
            if matches!(self.edit, Some(Edit::InviteEmail(_))) {
                self.finish_edit(false);
            }
        }
        self.picker = None;
        self.dialog = None;
        if matches!(
            self.edit,
            Some(Edit::Search | Edit::Dialog | Edit::HubChat | Edit::PickTime)
        ) || self.edit.is_none()
        {
            self.edit = None;
            self.text.clear();
            self.high_surrogate = None;
        }
        self.error = None;
        self.focus = match was {
            Some(Over::Team(id)) => {
                if self.board_only && self.view == View::List(id) {
                    Some(Hit::BoardTeam(id))
                } else {
                    self.board
                        .list(id)
                        .and_then(|list| {
                            self.board
                                .shared_spaces()
                                .iter()
                                .position(|space| space.id == list.space)
                        })
                        .map(Hit::WorkspaceMenu)
                }
            }
            Some(Over::Pop) => from,
            // Back to the window it was opened from.
            Some(Over::Picker) if until => {
                self.over = Some(Over::Repeat);
                Some(Hit::Repeat(repeat_view::Press::Until))
            }
            Some(Over::Repeat) => Some(Hit::Repeat(repeat_view::Press::Open)),
            Some(Over::Routine) => Some(Hit::Routine(routine_view::Press::Open)),
            Some(Over::Picker) => Some(if remind {
                Hit::RemindButton
            } else {
                Hit::DueButton
            }),
            Some(Over::Search) => Some(Hit::Search),
            Some(Over::HubChat) => Some(Hit::HubChat),
            // From the rail's line while something waits, else from the person's menu.
            Some(Over::Files) if self.rect_of(Hit::Files)[2] > 0.0 => Some(Hit::Files),
            Some(Over::Files) => Some(Hit::Person),
            Some(Over::Feed | Over::Approvals) => Some(Hit::Bell),
            Some(Over::Time) => Some(Hit::Time(time_view::Press::Open)),
            Some(Over::Auto) => Some(self.auto_closed()),
            Some(Over::Past) => {
                let bin = self.board.past.of == Some(crate::past::Of::Bin);
                self.board.past.close();
                Some(Hit::Past(if bin {
                    past_view::Press::Bin
                } else {
                    past_view::Press::Task
                }))
            }
            Some(Over::Dialog | Over::Viewer) => self.over_from.take(),
            None => self.focus,
        };
        self.ringed = keyboard;
    }

    fn rect_of(&self, hit: Hit) -> [f64; 4] {
        self.targets
            .borrow()
            .iter()
            .filter(|(_, h)| *h == hit)
            // A pinned list is in the menu twice: the one under the pointer, else the last.
            .max_by_key(|(r, _)| nav::hit(&[*r], self.pointer.0, self.pointer.1).is_some())
            .map(|(r, _)| *r)
            .unwrap_or([self.pointer.0, self.pointer.1, 0.0, 0.0])
    }

    pub(super) fn picked(&mut self, pick: Pick, path: std::path::PathBuf) {
        match pick {
            Pick::Attach(id, note) => {
                self.attach(id, vec![path.to_string_lossy().into_owned()], note);
            }
            Pick::Send(to, name) => self.board.offer_file(to, name, path, false),
            Pick::Folder => self.folder_picked(path),
        }
    }

    fn start_edit(&mut self, edit: Edit, text: String) {
        self.finish_edit(true);
        self.edit = Some(edit);
        if edit == Edit::Note {
            self.open_pad(&text);
            self.error = None;
            return;
        }
        self.edit_from.clone_from(&text);
        self.text = text;
        self.edit_column = match edit {
            Edit::QuickColumn(i) | Edit::RenameColumn(i) => self
                .board_shown()
                .and_then(|list| self.board.list(list)?.columns.get(i))
                .map(|column| column.hub.clone())
                .unwrap_or_default(),
            _ => String::new(),
        };
        // A new task left unfinished here goes on.
        if self.text.is_empty()
            && let Some(draft) = self
                .draft_place(edit)
                .and_then(|place| self.board.quick_drafts.remove(&place))
        {
            self.text = draft;
        }
        self.error = None;
    }

    /// The board's columns came: what is typed in one goes on in it, wherever it is now.
    fn follow_column(&mut self) {
        let (Some(edit), Some(list)) = (self.edit, self.board_shown()) else {
            return;
        };
        if self.edit_column.is_empty() {
            return;
        }
        let at = self.board.column_by_hub(list, &self.edit_column);
        let now = in_column(edit, at);
        if now == Some(edit) {
            return;
        }
        self.edit = now;
        self.error = None;
        match now {
            Some(Edit::QuickColumn(i)) => {
                self.edit_column = self
                    .board
                    .list(list)
                    .and_then(|l| l.columns.get(i))
                    .map(|column| column.hub.clone())
                    .unwrap_or_default();
                self.focus = Some(Hit::QuickColumn(i));
            }
            Some(_) => {}
            None => self.text.clear(),
        }
    }

    /// Where a new task or step is being typed, as its draft is kept by; none for any other field.
    fn draft_place(&self, edit: Edit) -> Option<DraftPlace> {
        let place = |what: String, list, task| Some(DraftPlace { what, list, task });
        let page = match self.view {
            View::List(id) => (String::new(), Some(id)),
            view => (format!("{view:?}"), None),
        };
        match edit {
            Edit::Quick => place(format!("new {}", page.0), page.1, None),
            Edit::QuickDay(day) => place(format!("new {} day {day}", page.0), page.1, None),
            Edit::QuickColumn(i) => {
                let list = self.board.list(self.board_shown()?)?;
                let column = list.columns.get(i).map_or("", |c| c.hub.as_str());
                let what = if column.is_empty() {
                    format!("column {i}")
                } else {
                    format!("column {column}")
                };
                place(what, Some(list.id), None)
            }
            Edit::Subtask | Edit::Tag => match self.side {
                Side::Task(id) if edit == Edit::Tag => place("tag".into(), None, Some(id)),
                Side::Task(id) => place("step".into(), None, Some(id)),
                _ => None,
            },
            Edit::Column => place("new column".into(), Some(self.board_shown()?), None),
            Edit::NewList => place("new list".into(), None, None),
            Edit::NewTeamList(list) => place("new list".into(), Some(list), None),
            Edit::NewWorkspace => place("new space".into(), None, None),
            _ => None,
        }
    }

    /// A new task or step typed there and not added yet.
    fn draft(&self, edit: Edit) -> &str {
        self.draft_place(edit)
            .and_then(|place| self.board.quick_drafts.get(&place))
            .map_or("", String::as_str)
    }

    /// The text typed so far, kept (or let go with `cancel`... kept only where it means something on its own).
    fn finish_edit(&mut self, keep: bool) {
        let Some(edit) = self.edit.take() else {
            return;
        };
        let text = std::mem::take(&mut self.text);
        self.error = None;
        self.note_link = false;
        if edit == Edit::Note {
            if keep {
                self.save_pad();
            }
            self.pad = None;
            return;
        }
        if !keep {
            return;
        }
        let task = match self.side {
            Side::Task(id) => Some(id),
            _ => None,
        };
        // Nothing typed: what came from the hub meanwhile stays.
        if matches!(
            edit,
            Edit::Title
                | Edit::RowTitle(_)
                | Edit::HeadName(_)
                | Edit::RenameList(_)
                | Edit::RenameColumn(_)
                | Edit::RenameStep(_)
        ) && text == self.edit_from
        {
            return;
        }
        if edit == Edit::Title && !task.is_some_and(|id| self.board.task_writable(id)) {
            return;
        }
        match edit {
            // A click elsewhere keeps a name typed in the title, the menu or a column's head, as one in a task's does.
            Edit::RenameColumn(column) => {
                if let Some(list) = self.board_shown() {
                    self.board.rename_column(list, column, &text);
                }
            }
            Edit::HeadName(id) | Edit::RenameList(id) => {
                if self.board.list_renamable(id)
                    && !text.trim().is_empty()
                    && let Some(list) = self.board.lists.iter_mut().find(|l| l.id == id)
                {
                    list.name = text.trim().to_owned();
                }
            }
            Edit::Title => {
                if let (Some(id), false) = (task, text.trim().is_empty())
                    && let Some(t) = self.board.task_mut(id)
                {
                    t.title = text.trim().to_owned();
                }
            }
            Edit::RowTitle(id) => {
                if self.board.task_writable(id)
                    && !text.trim().is_empty()
                    && let Some(t) = self.board.task_mut(id)
                {
                    t.title = text.trim().to_owned();
                }
            }
            Edit::RenameStep(index) => {
                if let Some(id) = task
                    && self.board.task_writable(id)
                    && !text.trim().is_empty()
                    && let Some(t) = self.board.task_mut(id)
                {
                    let step = if self.step_id.is_empty() {
                        t.subtasks.get_mut(index).filter(|s| s.id.is_empty())
                    } else {
                        t.subtasks.iter_mut().find(|s| s.id == self.step_id)
                    };
                    if let Some(step) = step {
                        step.title = text.trim().into();
                    }
                }
            }
            // Only Enter or Add adds a task, a step, a tag, a column or a list. A click elsewhere keeps its words in
            // the field.
            Edit::Quick
            | Edit::QuickDay(_)
            | Edit::QuickColumn(_)
            | Edit::Subtask
            | Edit::Tag
            | Edit::Column
            | Edit::NewList
            | Edit::NewTeamList(_)
            | Edit::NewWorkspace => {
                if let Some(place) = self.draft_place(edit)
                    && !text.trim().is_empty()
                {
                    self.board.quick_drafts.insert(place, text);
                }
            }
            Edit::Comment => {
                // Only Enter publishes a comment. A click elsewhere, or the window closed, keeps its words.
                if let Some(id) = task
                    && !text.trim().is_empty()
                {
                    self.board.comment_drafts.insert(id, text);
                }
            }
            _ => {}
        }
    }

    fn board_capable(&self) -> bool {
        self.board.team.is_some_and(|t| t.board_invites)
    }
    fn can_address(&self) -> bool {
        if self.board_only {
            self.board_capable()
        } else {
            self.board.email_invites
        }
    }
    fn send_team_invite(&mut self, mut args: serde_json::Value) -> bool {
        let Some(Over::Team(anchor)) = self.over else {
            return false;
        };
        let Some(list) = self.board.list(anchor) else {
            return false;
        };
        if self.inviting.as_ref() != Some(&list.space) || self.board.role(&list.space) != "owner" {
            return false;
        }
        args["role"] = serde_json::json!(if self.read_only { "viewer" } else { "editor" });
        if self.board_only {
            if !self.board_capable() || list.hub.is_empty() {
                return false;
            }
            args["list_id"] = serde_json::json!(list.hub);
            self.request_team("board_invite_create", args)
        } else {
            args["space_id"] = serde_json::json!(list.space);
            self.request_team(
                if args["email"].is_string() {
                    "invite_email"
                } else {
                    "invite_create"
                },
                args,
            )
        }
    }
    fn request_team(&mut self, op: &'static str, mut fields: serde_json::Value) -> bool {
        if !self.board.teams() || self.team_request.is_some() {
            return false;
        }
        let id = super::tasks_hub::new_id();
        fields["t"] = serde_json::json!("team");
        fields["op"] = serde_json::json!(op);
        fields["request_id"] = serde_json::json!(id);
        self.board.outbox.push(fields);
        self.team_request = Some((id, op, Instant::now()));
        self.arm_team_timer(TEAM_WAIT);
        true
    }

    fn arm_team_timer(&self, wait: Duration) {
        let ms = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX).max(1);
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::SetTimer(
                Some(self.hwnd),
                TEAM_TIMER,
                ms,
                None,
            );
        }
    }

    /// `TEAM_TIMER` came: a workspace request the hub never answered is given up, and said so; whether anything
    /// changed. The timer is set again for one still waiting.
    pub(super) fn team_expired(&mut self) -> bool {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(self.hwnd), TEAM_TIMER);
        }
        let mut changed = false;
        if self
            .team_request
            .as_ref()
            .is_some_and(|(_, _, since)| since.elapsed() >= TEAM_WAIT)
        {
            let op = self.team_request.take().map(|(_, op, _)| op);
            self.team_said = None;
            let note = match op {
                Some("invite_email" | "invite_create" | "board_invite_create") => {
                    "No reply from the hub. Check the invitation before sending it again."
                }
                _ => "No reply from the hub. Try again later.",
            };
            self.fail(tr(note));
            changed = true;
        }
        if self
            .creating_workspace
            .as_ref()
            .is_some_and(|(_, since)| since.elapsed() >= TEAM_WAIT)
        {
            self.creating_workspace = None;
            self.fail(tr(
                "No reply from the hub. Check your workspaces before trying again.",
            ));
            changed = true;
        }
        let left = [
            self.team_request.as_ref().map(|(_, _, since)| *since),
            self.creating_workspace.as_ref().map(|(_, since)| *since),
        ]
        .into_iter()
        .flatten()
        .map(|since| TEAM_WAIT.saturating_sub(since.elapsed()))
        .min();
        if let Some(left) = left {
            self.arm_team_timer(left);
        }
        changed
    }

    pub(super) fn team_result(&mut self, message: &serde_json::Value) {
        if message["t"] == "offline" {
            self.team_request = None;
            self.team_said = None;
            self.team_open = None;
            self.team_out = false;
            self.inviting = None;
            self.recipient = None;
            if matches!(self.edit, Some(Edit::InviteEmail(_))) {
                self.finish_edit(false);
            }
        }
        self.mailed_heard(message);
        if let Some((id, op, _)) = &self.team_request
            && message["request_id"].as_str() == Some(id)
            && message["op"].as_str() == Some(*op)
        {
            let op = *op;
            self.team_request = None;
            let said = self.team_said.take();
            if said.is_some() && message["ok"] == true {
                self.toast = said;
                self.ask_mailed();
                return;
            }
            let note = if message["ok"] != true {
                match (op, message["error"].as_str()) {
                    // Somebody else is taken out, not this person leaving.
                    ("member_remove", _) if said.is_some() => {
                        Some("Nothing has changed: the hub refused. Try again.")
                    }
                    ("member_remove", _) => Some("Couldn\u{2019}t leave. Try again."),
                    ("space_delete", _) => {
                        Some("Deletion failed. Check the workspace and try again.")
                    }
                    ("invite_email", Some("mail_unavailable")) => {
                        Some("Email invites are not available on this hub")
                    }
                    ("invite_email", Some("mail_rate_limit")) => {
                        Some("Too many invitations. Try again later.")
                    }
                    ("invite_email", Some("mail_failed")) => {
                        Some("The email invitation could not be queued.")
                    }
                    ("owner_cancel", Some("not_found")) => {
                        Some("It is no longer there: taken back or run out.")
                    }
                    ("invite_email_claim", _) => {
                        Some("This invitation code could not be accepted.")
                    }
                    _ => Some("The hub did not accept this workspace action."),
                }
            } else {
                match op {
                    "space_preview" => {
                        let v = &message["result"];
                        if self.dialog == Some(Dialog::ManageSpace)
                            && v["space_id"] == self.managed_space["space_id"]
                            && v["revision"].is_string()
                        {
                            self.managed_space = v.clone();
                            self.dialog = Some(Dialog::DeleteSpace);
                            self.dialog_sure = false;
                            self.text.clear();
                            self.error = None;
                            self.edit = None;
                            self.focus = Some(Hit::DialogSure);
                        }
                        None
                    }
                    "space_delete" => Some("Workspace deleted"),
                    "member_remove" => Some(
                        if message["result"]["space_id"]
                            .as_str()
                            .is_some_and(|id| id.starts_with("board:"))
                        {
                            "You left the board"
                        } else {
                            "You left the workspace"
                        },
                    ),
                    "space_rename" => Some("Workspace renamed"),
                    "owner_offer" => Some("Offered. You stay the owner until they agree."),
                    "owner_cancel" => Some("The offer is taken back. You stay the owner."),
                    "invite_create"
                        if message["result"]["id"]
                            .as_str()
                            .is_some_and(|id| !id.is_empty()) =>
                    {
                        Some("Invitation sent.")
                    }
                    "board_invite_create" if message["result"]["status"] == "processed" => {
                        Some("If the account exists, the invitation appears in the app.")
                    }
                    "board_invite_create" | "invite_create" => {
                        Some("The hub did not confirm the invitation.")
                    }
                    "invite_email" if message["result"]["status"] == "queued" => {
                        Some("Email invitation queued for delivery.")
                    }
                    "invite_email" => Some("The hub did not confirm the email invitation."),
                    "invite_email_claim"
                        if message["result"]["space_id"]
                            .as_str()
                            .is_some_and(|id| !id.is_empty()) =>
                    {
                        Some("Email invitation accepted.")
                    }
                    "invite_email_claim" => Some("The hub did not confirm the email invitation."),
                    _ => None,
                }
            };
            if let Some(note) = note {
                // A yes without what was asked for is no better than a no.
                if message["ok"] != true || note.starts_with("The hub did not") {
                    self.fail(tr(note));
                } else {
                    self.toast = Some(tr(note));
                }
            }
        }
        let offline = message["t"] == "offline";
        if self.creating_workspace.is_some()
            && (offline
                || (message["op"] == "space_create"
                    && self.creating_workspace.as_ref().map(|(id, _)| id.as_str())
                        == message["request_id"].as_str()))
        {
            self.creating_workspace = None;
            if message["ok"] != true {
                let note = if offline {
                    "Connection lost. Check your workspaces before trying again."
                } else {
                    "The hub did not create the workspace."
                };
                self.fail(tr(note));
            } else {
                self.toast = Some(tr("Workspace created"));
            }
        }
    }

    fn post_comment(&mut self, task: u32) {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64);
        let id = format!(
            "c{now_ms:x}{:x}",
            std::process::id() ^ (self.text.len() as u32)
        );
        if let Some(message) = self.board.comment(task, &self.text, now_ms, id) {
            self.board.outbox.push(message);
            self.text.clear();
        }
    }

    /// Enter in a field.
    fn commit(&mut self) {
        let Some(edit) = self.edit else {
            return;
        };
        let today = now().day;
        let task = match self.side {
            Side::Task(id) => Some(id),
            _ => None,
        };
        let need_title = "Type a title first";
        if matches!(edit, Edit::Quick | Edit::QuickDay(_)) && self.capture_list().is_none() {
            self.error = Some((
                edit,
                if self.destinations().is_empty() {
                    "No writable boards"
                } else {
                    "Choose a board"
                },
            ));
            return;
        }
        match edit {
            Edit::Quick => {
                let (list, my_day) = match self.view {
                    View::List(id) => (id, false),
                    View::MyDay => (self.capture_list().unwrap_or(0), true),
                    _ => (self.capture_list().unwrap_or(0), false),
                };
                match self
                    .board
                    .quick_add(&self.text, list, 0, None, my_day, now().day)
                {
                    Some(id) => {
                        self.text.clear();
                        self.error = None;
                        if self.view == View::Hot || self.more.hot {
                            self.board.name_task(id, super::tasks_hub::new_id());
                            self.board.heat(id, true);
                        }
                        // A view by a tag takes what is added in it.
                        if matches!(self.view, View::Custom(_))
                            && let Some(tag) = self.tag.clone()
                            && let Some(task) = self.board.task_mut(id)
                            && !task.tags.contains(&tag)
                        {
                            task.tags.push(tag);
                        }
                        self.show_added(id);
                        let name = self
                            .board
                            .list(list)
                            .map(|l| super::ru::list_name(&l.name))
                            .unwrap_or_default();
                        let mut said = format!("{} {name}", tr("Added to"));
                        let task = self.board.task(id);
                        if matches!(self.view, View::Custom(_))
                            && task.is_some_and(|t| !self.visible_task(t, now().day))
                        {
                            said = format!("{said}. {}", tr("This view does not show it"));
                        }
                        self.toast = Some(said);
                        // Its card beside the page: everything else about it can be said at once.
                        if self.side != Side::Suggestions && !self.panel_over() {
                            self.open_task(id, Some(Hit::Row(id)));
                            self.start_edit(Edit::Quick, String::new());
                            self.focus = Some(Hit::Quick);
                        }
                    }
                    None => self.error = Some((Edit::Quick, need_title)),
                }
            }
            Edit::QuickDay(number) => {
                let day = Day::from_number(number);
                match self.board.quick_add(
                    &self.text,
                    self.capture_list().unwrap_or(0),
                    0,
                    Some(day),
                    false,
                    now().day,
                ) {
                    Some(_) => {
                        self.text.clear();
                        self.error = None;
                    }
                    None => self.error = Some((edit, need_title)),
                }
            }
            Edit::QuickColumn(column) => {
                if let Some(list) = self.board_shown() {
                    let added =
                        self.board
                            .quick_add(&self.text, list, column, None, false, now().day);
                    match added {
                        Some(id) => {
                            self.fresh.push(id);
                            self.show_added(id);
                            // The new card is the column's first.
                            self.scroll = 0.0;
                            self.text.clear();
                            self.error = None;
                        }
                        None => self.error = Some((edit, need_title)),
                    }
                }
            }
            Edit::Column => {
                if let Some(list) = self.board_shown()
                    && self.board.add_column(list, &self.text)
                {
                    self.pan.set(f64::MAX);
                    self.scroll = 0.;
                    self.edit = None;
                    self.text.clear();
                } else {
                    self.error = Some((edit, "Type a name first"));
                }
            }
            Edit::RenameColumn(column) => {
                if let Some(list) = self.board_shown()
                    && self.board.rename_column(list, column, &self.text)
                {
                    self.edit = None;
                    self.text.clear();
                    self.focus = Some(Hit::ColumnMenu(column));
                } else {
                    self.error = Some((edit, "Type a name first"));
                }
            }
            Edit::ClaimEmailInvite => {
                let code = self.text.trim().to_owned();
                if code.is_empty()
                    || code.len() > 400
                    || code.chars().any(|ch| ch.is_whitespace() || ch.is_control())
                {
                    self.error = Some((edit, "Enter the code from your email"));
                } else if self.board.email_invites
                    && self.request_team("invite_email_claim", serde_json::json!({"code":code}))
                {
                    self.edit = None;
                    self.text.clear();
                } else {
                    self.error = Some((edit, "Email invites are not available on this hub"));
                }
            }
            Edit::InviteEmail(anchor) => {
                let address = self.text.trim().to_owned();
                let space = self.board.list(anchor).map(|l| l.space.clone());
                if !self.can_address() {
                    self.error = Some((edit, "Email invites are not available on this hub"));
                } else if !email_looks_valid(&address) {
                    self.error = Some((edit, "Enter your teammate's email address"));
                } else if let Some(space) = space
                    && self.inviting.as_ref() == Some(&space)
                    && self.over == Some(Over::Team(anchor))
                    && self.board.role(&space) == "owner"
                    && self.send_team_invite(serde_json::json!({"email":address}))
                {
                    self.edit = None;
                    self.text.clear();
                    self.close_over(false);
                } else {
                    self.error = Some((edit, "An invitation cannot be sent right now"));
                }
            }
            Edit::NewWorkspace => {
                if self.creating_workspace.is_none() {
                    let name = self.text.trim();
                    if !self.board.teams() {
                        self.error = Some((Edit::NewWorkspace, "Connect to your hub first"));
                    } else if name.is_empty() {
                        self.error = Some((Edit::NewWorkspace, "Type a name first"));
                    } else {
                        let id = super::tasks_hub::new_id();
                        self.board.outbox.push(serde_json::json!({"t":"team","op":"space_create","request_id":id,"name":name}));
                        self.creating_workspace = Some((id, Instant::now()));
                        self.arm_team_timer(TEAM_WAIT);
                        self.edit = None;
                        self.text.clear();
                    }
                }
            }
            Edit::NewTeamList(anchor) => {
                if self.text.trim().is_empty() {
                    self.error = Some((edit, "Type a name first"));
                } else if let Some(id) = self.board.add_team_list(anchor, &self.text) {
                    self.edit = None;
                    self.text.clear();
                    self.go(View::List(id));
                    self.focus = Some(Hit::Quick);
                } else {
                    self.error = Some((edit, "This list cannot be added to this workspace"));
                }
            }
            Edit::RenameList(id) | Edit::HeadName(id) => {
                let name = self.text.trim().to_owned();
                if name.is_empty() {
                    self.error = Some((edit, "Type a name first"));
                } else {
                    if self.text != self.edit_from
                        && let Some(list) = self.board.lists.iter_mut().find(|l| l.id == id)
                    {
                        list.name = name;
                    }
                    self.edit = None;
                    self.text.clear();
                    self.focus = Some(if edit == Edit::HeadName(id) {
                        Hit::HeadName(id)
                    } else {
                        Hit::Nav(View::List(id))
                    });
                }
            }
            Edit::NewList => match self.board.add_list(&self.text) {
                Some(id) => {
                    self.edit = None;
                    self.text.clear();
                    self.go(View::List(id));
                    self.focus = Some(Hit::Quick);
                }
                None => self.error = Some((Edit::NewList, "Type a name first")),
            },
            Edit::Title => {
                if self.text.trim().is_empty() {
                    self.error = Some((Edit::Title, "A task needs a title"));
                } else {
                    self.finish_edit(true);
                    self.focus = Some(Hit::Title);
                }
            }
            Edit::RowTitle(id) => {
                // Nothing typed: the title it has stays.
                self.finish_edit(true);
                self.focus = Some(Hit::Row(id));
            }
            Edit::Note => self.finish_edit(true),
            Edit::RenameStep(i) => {
                self.finish_edit(true);
                self.focus = Some(Hit::SubTitle(i));
            }
            Edit::Subtask => {
                if !task.is_some_and(|id| self.board.task_writable(id)) {
                    self.finish_edit(false);
                    return;
                }
                // Filled up meanwhile, on another device: what is typed stays.
                if task
                    .and_then(|id| self.board.task(id))
                    .is_some_and(|t| t.subtasks.len() >= planner::MOST_STEPS)
                {
                    self.toast = Some(tr("A task takes 100 subtasks at most"));
                    return;
                }
                let title = self.text.trim().to_owned();
                if !title.is_empty()
                    && let Some(t) = task.and_then(|id| self.board.task_mut(id))
                {
                    t.subtasks.push(Subtask {
                        id: String::new(),
                        title,
                        done: false,
                    });
                    self.text.clear();
                }
            }
            Edit::Tag => {
                let tag = self.text.clone();
                if let Some(t) = task.and_then(|id| self.board.task_mut(id))
                    && t.add_tag(&tag) == planner::Tagged::Full
                {
                    self.toast = Some(tr("A task takes 20 tags at most"));
                    return;
                }
                self.edit = None;
                self.text.clear();
                self.focus = Some(Hit::TagAdd);
            }
            Edit::HubChat => self.submit_hub_chat(),
            Edit::Search => self.search_open_first(),
            Edit::Dialog => self.dialog_yes(),
            Edit::PickTime => self.activate(Hit::PickSave, true),
            Edit::Comment => {
                if let Some(id) = task
                    && self.board.task_writable(id)
                {
                    self.post_comment(id);
                }
            }
        }
        let _ = today;
    }

    fn dialog_yes(&mut self) {
        let Some(dialog) = self.dialog else {
            return;
        };
        match dialog {
            Dialog::EmptyList | Dialog::ManageSpace | Dialog::DeleteSpace => {
                let space = self.managed_space["space_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let deleting = dialog == Dialog::DeleteSpace;
                // The hub checks the name and the revision: a workspace changed since it was shown is not deleted.
                let name = if deleting {
                    self.managed_space["name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned()
                } else {
                    self.text.trim().to_owned()
                };
                if name.is_empty() {
                    self.error = Some((Edit::Dialog, "Type a name first"));
                    return;
                }
                if dialog == Dialog::EmptyList {
                    if let Some(id) = self.board.add_to_space(&space, &name) {
                        self.close_over(false);
                        self.go(View::List(id));
                    } else {
                        self.error =
                            Some((Edit::Dialog, "This list cannot be added to this workspace"));
                    }
                    return;
                }
                if self.board.role(&space) != "owner" || !self.board.teams() {
                    self.error = Some((Edit::Dialog, "Connect to your hub first"));
                    return;
                }
                if deleting && !self.dialog_sure {
                    self.error = Some((Edit::Dialog, "Tick the box above first"));
                    return;
                }
                if self.request_team(if deleting{"space_delete"}else{"space_rename"},serde_json::json!({"space_id":space,"name":name,"revision":self.managed_space["revision"]})){
                    if deleting {
                        self.leaving = self.managed_space["space_id"].as_str().map(str::to_owned);
                    }
                    self.close_over(false);
                }else{self.error=Some((Edit::Dialog,"Try again later"));}
            }
            Dialog::HandOver => self.hand_over(),
            Dialog::LeaveSpace => {
                let id = self.managed_space["space_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let me = self.board.me.0.clone();
                // Changed since it was asked: the last owner now, or out already.
                if self.board.may_leave(&id)
                    && self.request_team(
                        "member_remove",
                        serde_json::json!({"space_id": id, "person_id": me}),
                    )
                {
                    self.leaving = Some(id);
                    self.close_over(false);
                } else {
                    self.error = Some((Edit::Dialog, "Try again later"));
                }
            }
            Dialog::DeleteFile(..) => {
                self.close_over(false);
                if let Some((id, name)) = self.deleting.take() {
                    self.board.asks.push(Ask::Remove { id, name });
                }
            }
            Dialog::DeleteComment(task) => {
                self.close_over(false);
                if let Some((comment, _)) = self.deleting.take()
                    && let Some(message) = self.board.uncomment(task, &comment)
                {
                    self.board.outbox.push(message);
                }
            }
            Dialog::ClearDone(view) => {
                self.close_over(false);
                self.clear_done(view);
            }
            Dialog::DeleteList(id) => {
                let name = self
                    .board
                    .list(id)
                    .map(|l| l.name.clone())
                    .unwrap_or_default();
                let deleted = self.board.delete_list(id, super::sync::hub_now_ms());
                self.close_over(false);
                if let Side::Task(task) = self.side
                    && self.board.task(task).is_none()
                {
                    self.side = Side::Nothing;
                }
                self.lists_heard(None);
                self.focus = Some(Hit::Nav(View::MyDay));
                self.toast = Some(match deleted {
                    Some(_) => format!("{} \u{201C}{name}\u{201D}", tr("List deleted:")),
                    None => tr("This list can't be deleted"),
                });
                self.failed = self.toast.clone().filter(|_| deleted.is_none());
            }
            Dialog::CreateView | Dialog::RenameView(_) => {
                let name: String = self.text.trim().chars().take(60).collect();
                if name.is_empty() {
                    self.error = Some((Edit::Dialog, "Type a name first"));
                    return;
                }
                let id = if let Dialog::RenameView(id) = dialog {
                    let who = &self.board.me.0;
                    let mut all = self.saved.iter_mut();
                    if let Some(view) = all.find(|view| view.id == id && view.who == *who) {
                        view.name = name;
                        view.unsent = true;
                    }
                    id
                } else {
                    let id = self.saved.iter().map(|view| view.id).max().unwrap_or(0) + 1;
                    self.saved.push(planner::SavedView {
                        id,
                        name,
                        unsent: true,
                        ..self.choice()
                    });
                    self.toast = Some(tr("Saved. It is in the menu, under Views."));
                    id
                };
                self.close_over(false);
                // All tasks itself is whole again: what it was narrowed to has a page now.
                if self.view == View::All {
                    self.clear_filters();
                }
                self.go(View::Custom(id));
                self.focus = Some(Hit::Nav(View::Custom(id)));
            }
            Dialog::DeleteColumn(list, column) => {
                if let Some(id) = self.deleting_column.take()
                    && self
                        .board
                        .list(list)
                        .and_then(|l| l.columns.get(column))
                        .is_some_and(|c| c.hub == id)
                {
                    self.delete_column(list, column);
                } else {
                    self.close_over(false);
                    self.toast = Some(tr("Deletion failed. Check the workspace and try again."));
                }
            }
            Dialog::NewColumn(list) => {
                if self.board.add_column(list, &self.text) {
                    self.close_over(false);
                    self.focus = Some(Hit::ColumnMenu(0));
                } else {
                    self.error = Some((Edit::Dialog, "Type a name first"));
                }
            }
            Dialog::Give(id) => self.give_yes(id),
            Dialog::WorkedTime(stop) => self.worked_yes(stop),
            Dialog::NewTask(due) => match self.board.add(
                &self.text,
                self.board.first_list().unwrap_or(0),
                0,
                Some(due),
                false,
            ) {
                Some(id) => {
                    self.close_over(false);
                    self.open_task(id, None);
                }
                None => self.error = Some((Edit::Dialog, "Type a title first")),
            },
        }
    }

    /// A board's column deleted (asked first when it has tasks): its tasks go to the first other column.
    fn delete_column(&mut self, list: u32, column: usize) {
        let name = self
            .board
            .list(list)
            .and_then(|l| l.columns.get(column))
            .map(|c| c.name.clone())
            .unwrap_or_default();
        let deleted = self.board.delete_column(list, column);
        self.close_over(false);
        self.focus = Some(Hit::ColumnMenu(0));
        self.toast = Some(match deleted {
            Some(_) => format!("{} \u{201C}{name}\u{201D}", tr("Column deleted:")),
            None => tr("This column can't be deleted"),
        });
        self.failed = self.toast.clone().filter(|_| deleted.is_none());
    }

    fn set_remind(&mut self, at: At) {
        if let Side::Task(id) = self.side
            && let Some(task) = self.board.task_mut(id)
        {
            let repeat = task.remind.map(|r| r.repeat).unwrap_or_default();
            task.remind = Some(Remind {
                at,
                repeat,
                before: None,
            });
            self.say_reminder(id, at);
        }
    }

    /// So long before the due time, and from then on with it.
    fn set_remind_before(&mut self, minutes: u32) {
        if let Side::Task(id) = self.side
            && let Some(task) = self.board.task_mut(id)
        {
            task.remind_before(minutes);
            if let Some(at) = task.remind.map(|r| r.at) {
                self.say_reminder(id, at);
            }
        }
    }

    fn say_reminder(&mut self, id: u32, at: At) {
        if let Some((title, list)) = self.board.task(id).map(|t| (t.title.clone(), t.list)) {
            let when = planner::exact(at, lang(), self.twelve.get());
            let who = if self.board.local_lists().contains(&list) {
                "This computer reminds you, while Ondaero is running."
            } else {
                "The hub reminds you on your devices."
            };
            self.board.note(
                format!(
                    "{} \u{201C}{}\u{201D}: {when}. {}",
                    tr("Reminder set for"),
                    title,
                    tr(who)
                ),
                Some(id),
            );
        }
    }

    fn set_due(&mut self, due: Option<Due>) {
        if let Side::Task(id) = self.side
            && let Some(task) = self.board.task_mut(id)
        {
            task.set_due(due);
        }
    }

    fn list_action(&mut self, id: u32, action: ListAction, keyboard: bool) {
        match action {
            ListAction::Rename => {
                let name = self
                    .board
                    .list(id)
                    .map(|l| l.name.clone())
                    .unwrap_or_default();
                // Typed where the name is looked at: the open list's in its title.
                let edit = if self.view == View::List(id) {
                    Edit::HeadName(id)
                } else {
                    Edit::RenameList(id)
                };
                self.start_edit(edit, name);
            }
            ListAction::RenameSpace => self.activate(Hit::HeadSpace(id), keyboard),
            ListAction::ClearDone => self.ask_clear_done(View::List(id)),
            ListAction::Pin | ListAction::Unpin => self.board.pin_list(id),
            ListAction::Up | ListAction::Down => {
                let up = action == ListAction::Up;
                if self.board.pinned_lists().iter().any(|l| l.id == id) {
                    self.board.move_pinned_list(id, up);
                } else if let Some(to) = self.board.list_beside(id, up) {
                    self.board.place_list(id, to);
                }
            }
            ListAction::Automations => self.auto_of_list(id),
            ListAction::Hide
            | ListAction::BringBack
            | ListAction::LeaveOut
            | ListAction::ShowInAll => {
                use crate::visibility::{Kind as What, Switch};
                let Some((hub, space, name)) = self.board.list(id).map(|l| {
                    let name = super::ru::list_name(&l.name);
                    (l.hub.clone(), l.space.clone(), name)
                }) else {
                    return;
                };
                match action {
                    ListAction::Hide => self.hide(What::List, &hub, &name),
                    ListAction::BringBack => {
                        // Hidden with its space, it comes back with it.
                        if self.board.space_hidden(&space) {
                            self.board
                                .turn_seen(What::Space, &space, Switch::Hidden, false);
                        }
                        self.board
                            .turn_seen(What::List, &hub, Switch::Hidden, false);
                    }
                    _ => {
                        let on = action == ListAction::ShowInAll;
                        self.board.turn_seen(What::List, &hub, Switch::InAll, on);
                    }
                }
            }
            ListAction::Delete => {
                self.dialog = Some(Dialog::DeleteList(id));
                self.show_dialog();
                self.focus = Some(Hit::DialogNo);
            }
        }
    }

    fn pick(&mut self, index: usize) {
        let Some(pop) = self.pop.clone() else {
            return;
        };
        let now = now();
        let today = now.day;
        let task = match self.side {
            Side::Task(id) => self.board.task(id).cloned(),
            _ => None,
        };
        let items = self.pop_items(&pop.kind, lang(), true).len();
        let keyboard = self.ringed;
        let scrolled = self.pop_at.get();
        let again = pop.clone();
        self.close_over(false);
        self.focus = pop.from;
        match pop.kind {
            PopKind::Remind => {
                let befores = task.as_ref().map(|t| self.befores(t)).unwrap_or_default();
                if let Some((before, _)) = befores.get(index) {
                    self.set_remind_before(*before);
                    return;
                }
                let evening = planner::this_evening(now);
                let mut i = index - befores.len();
                if evening.is_none() {
                    i += 1;
                }
                match i {
                    0 => self.set_remind(evening.unwrap_or(now)),
                    1 => self.set_remind(planner::tomorrow_morning(now, planner::MORNING)),
                    2 => {
                        let at = task
                            .as_ref()
                            .and_then(|t| t.remind.map(|r| r.at))
                            .unwrap_or(planner::tomorrow_morning(now, planner::MORNING));
                        self.picker = Some(Picker::new(true, at.day, Some(at.minute)));
                        self.over = Some(Over::Picker);
                        self.focus = Some(Hit::PickSave);
                    }
                    _ => self.remind_off(),
                }
            }
            PopKind::Due => {
                let keep = task.as_ref().and_then(|t| t.due).and_then(|d| d.minute);
                match index {
                    0 => self.set_due(Some(Due {
                        day: today,
                        minute: keep,
                    })),
                    1 => self.set_due(Some(Due {
                        day: today.add(1),
                        minute: keep,
                    })),
                    2 => self.set_due(Some(Due {
                        day: planner::next_weekday(today, 1),
                        minute: keep,
                    })),
                    3 => {
                        let due = task.as_ref().and_then(|t| t.due).unwrap_or(Due {
                            day: today,
                            minute: None,
                        });
                        self.picker = Some(Picker::new(false, due.day, due.minute));
                        self.over = Some(Over::Picker);
                        self.focus = Some(Hit::PickSave);
                    }
                    _ => self.set_due(None),
                }
            }
            PopKind::List => {
                if let (Some(task), Some(list)) = (task, self.places().get(index).map(|l| l.id))
                    && list != task.list
                    && self.board.move_to(task.id, list)
                {
                    let name = self
                        .board
                        .list(list)
                        .map(|l| super::ru::list_name(&l.name))
                        .unwrap_or_default();
                    self.toast = Some(format!("{} {name}", tr("Moved to")));
                }
            }
            PopKind::Repeat => {
                if let Side::Task(id) = self.side
                    && let Some(r) = self.board.task_mut(id).and_then(|t| t.remind.as_mut())
                {
                    // One that repeats is at a moment of its own.
                    r.before = None;
                    r.repeat = REPEATS[index.min(REPEATS.len() - 1)];
                }
            }
            PopKind::Tag => {
                if index + 1 == items {
                    self.start_edit(Edit::Tag, String::new());
                } else if let Some(tag) = self.board.tags().get(index).cloned()
                    && let Side::Task(id) = self.side
                    && let Some(t) = self.board.task_mut(id)
                {
                    if let Some(at) = t.tags.iter().position(|x| *x == tag) {
                        t.tags.remove(at);
                    } else {
                        t.tags.push(tag);
                    }
                    self.keep_pop(again, scrolled, index);
                }
            }
            PopKind::Filter => {
                // One state, one priority and one tag at once; pressed again, either is off.
                match self.filter_options().into_iter().nth(index) {
                    Some(Narrow::Priority(one)) => {
                        self.more.priority = (self.more.priority != Some(one)).then_some(one);
                    }
                    Some(Narrow::Hot) => self.more.hot = !self.more.hot,
                    Some(Narrow::Tag(tag)) => {
                        self.tag = (self.tag.as_ref() != Some(&tag)).then_some(tag);
                    }
                    Some(Narrow::State(Filter::Everything)) | None => {
                        self.filter = Filter::Everything;
                        self.tag = None;
                        self.more = Default::default();
                    }
                    Some(Narrow::State(filter)) => {
                        self.filter = if self.filter == filter {
                            Filter::Everything
                        } else {
                            filter
                        };
                    }
                }
                self.scroll = 0.0;
            }
            PopKind::Sort => {
                if let Some(sort) = planner::Sort::ALL.get(index) {
                    self.sort_by(*sort);
                }
            }
            PopKind::Groups => {
                if let View::List(id) = self.view
                    && let Some(by) = self.grouping_options().get(index)
                {
                    let key = self.board.list_key(id);
                    if *by == GroupBy::Due {
                        self.groupings.remove(&key);
                    } else {
                        self.groupings.insert(key, *by);
                    }
                    self.scroll = 0.0;
                }
            }
            PopKind::Period => {
                if let Some((n, _)) = PERIODS.get(index) {
                    self.activate(Hit::CalPeriod(*n), true);
                }
            }
            PopKind::PickDue => self.pick_due(index),
            PopKind::PickMove => self.pick_move(index),
            PopKind::PickPriority => self.pick_priority(index),
            PopKind::Priority(id) => {
                if let Some((priority, _)) = PRIORITIES.get(index) {
                    self.board.prioritize(id, *priority);
                }
            }
            PopKind::Row(id) => {
                if let Some((_, action, _)) = self.row_actions(id).get(index).copied() {
                    self.row_action(id, action);
                }
            }
            PopKind::ColumnMenu(column) => {
                let action = self.column_actions(column).get(index).map(|a| a.1);
                let (Some(list), Some(action)) = (self.board_shown(), action) else {
                    return;
                };
                let here = self.board.list(list).and_then(|l| l.columns.get(column));
                let (name, hub) = here
                    .map(|c| (c.name.clone(), c.hub.clone()))
                    .unwrap_or_default();
                match action {
                    ColumnAction::To(to) => {
                        if self.board.move_column(list, column, to) {
                            self.focus = Some(Hit::ColumnMenu(to));
                        }
                    }
                    ColumnAction::Rename => self.start_edit(Edit::RenameColumn(column), name),
                    ColumnAction::Delete => {
                        self.deleting_column = Some(hub);
                        self.dialog = Some(Dialog::DeleteColumn(list, column));
                        self.show_dialog();
                        self.focus = Some(Hit::DialogNo);
                    }
                }
            }
            PopKind::Spaces | PopKind::Workspace(_) => {
                let actions = if let PopKind::Workspace(id) = &pop.kind {
                    self.workspace_actions(id)
                } else {
                    self.spaces_actions()
                };
                if let Some((_, hit)) = actions.get(index) {
                    self.activate(*hit, keyboard);
                }
            }
            PopKind::ListMenu(id) => {
                if let Some(action) = self.list_actions(id).get(index) {
                    self.list_action(id, *action, keyboard);
                }
            }
            PopKind::Hidden => {
                use crate::visibility::{Kind as What, Switch};
                let (spaces, lists) = self.board.hidden_ones();
                let all: Vec<(What, String)> = spaces
                    .iter()
                    .map(|s| (What::Space, s.id.clone()))
                    .chain(lists.iter().map(|l| (What::List, l.hub.clone())))
                    .collect();
                if let Some((kind, id)) = all.get(index) {
                    self.board.turn_seen(*kind, id, Switch::Hidden, false);
                }
            }
            PopKind::InAll => {
                if let Some((kind, id, _, on)) = self.in_all_rows().into_iter().nth(index) {
                    self.board
                        .turn_seen(kind, &id, crate::visibility::Switch::InAll, !on);
                    self.keep_pop(again, scrolled, index);
                }
            }
            PopKind::Person => self.own_action(index, keyboard),
            PopKind::Page => match self.page_actions().get(index).map(|(_, action, _)| *action) {
                Some(PageAction::ShowDone) => self.set_page_done(!self.board.shows_done()),
                Some(PageAction::Start) => self.wants_start = Some(self.view),
                Some(PageAction::Suggestions) => self.activate(Hit::Suggest, keyboard),
                Some(PageAction::Period(n)) => self.activate(Hit::CalPeriod(n), keyboard),
                Some(PageAction::RenameView(id)) => self.ask_view(Some(id)),
                Some(PageAction::DeleteView(id)) => {
                    let me = &self.board.me.0;
                    // One the hub knows is told to it first.
                    self.saved.retain_mut(|view| {
                        let it = view.id == id && view.who == *me;
                        view.gone |= it;
                        !it || !view.hub.is_empty()
                    });
                    self.go(View::All);
                    self.focus = Some(Hit::Nav(View::All));
                    self.toast = Some(tr("View deleted. Its tasks are where they were."));
                }
                Some(PageAction::Filter) => self.open_pop(PopKind::Filter, pop.under, pop.from),
                Some(PageAction::InAll) => self.open_pop(PopKind::InAll, pop.under, pop.from),
                Some(PageAction::ClearDone) => self.ask_clear_done(self.view),
                Some(PageAction::List(action)) => {
                    if let View::List(id) = self.view {
                        self.list_action(id, action, keyboard);
                    }
                }
                None => {}
            },
            PopKind::Stage => {
                if let Some(task) = task
                    && self.board.writable(task.list)
                    && self
                        .board
                        .list(task.list)
                        .is_some_and(|l| index < l.columns.len())
                    && let Some(done) = self.board.put_in_column(task.id, index)
                {
                    let next = task.next_due(today);
                    self.toast = Some(finished_words(done, &task.title, next));
                }
            }
            PopKind::Assign => {
                if let Some(task) = task {
                    let person = self
                        .board
                        .assignable(task.list)
                        .get(index)
                        .map(|m| m.person.clone());
                    if let Some(person) = person
                        && let Some(t) = self.board.task_mut(task.id)
                    {
                        if let Some(at) = t.assignees.iter().position(|p| *p == person) {
                            t.assignees.remove(at);
                        } else {
                            t.assignees.push(person);
                        }
                        self.keep_pop(again, scrolled, index);
                    }
                }
            }
        }
    }

    fn change_my_day(&mut self, id: u32, value: Option<bool>) {
        if !self.board.may_plan_my_day(id) {
            self.toast = Some(tr("Private My day is not available for this workspace yet"));
            return;
        }
        if let Some(task) = self.board.task_mut(id) {
            task.my_day = value.unwrap_or(!task.my_day);
        }
    }

    /// What a column's menu offers, in the order of the web's.
    fn column_actions(&self, column: usize) -> Vec<(&'static str, ColumnAction)> {
        let mut actions = Vec::new();
        let Some(list) = self.board_shown() else {
            return actions;
        };
        if !self.board.columns_editable(list) {
            return actions;
        }
        let count = self.board.list(list).map_or(0, |l| l.columns.len());
        // As `Board::move_column` has it.
        if self.board.online && self.board.board_columns() {
            if column > 0 {
                actions.push(("Move the column left", ColumnAction::To(column - 1)));
            }
            if column + 1 < count {
                actions.push(("Move the column right", ColumnAction::To(column + 1)));
            }
        }
        actions.push(("Rename column", ColumnAction::Rename));
        if self.board.column_deletable(list, column) {
            actions.push(("Delete column\u{2026}", ColumnAction::Delete));
        }
        actions
    }

    /// What a task's own menu offers: whoever may only look plans their own day, no more.
    fn row_actions(&self, id: u32) -> Vec<(&'static str, RowAction, bool)> {
        let Some(task) = self.board.task(id) else {
            return Vec::new();
        };
        // In the order of the web's own menu.
        let mut actions = vec![("Open", RowAction::Open, false)];
        let writable = self.board.writable(task.list);
        if writable {
            let words = if task.done {
                "Mark as not done"
            } else {
                "Mark as done"
            };
            if self.pickable() {
                actions.push(("Rename", RowAction::Rename, false));
            }
            actions.push((words, RowAction::Done, false));
        }
        let words = if task.my_day {
            "Remove from My day"
        } else {
            "Add to My day"
        };
        actions.push((words, RowAction::MyDay, false));
        let link = self.board.link_of(task).is_some();
        let link = link.then_some(("Copy link", RowAction::Link, false));
        let several = self.may_pick();
        let several = several.then_some(("Select several", RowAction::Several, false));
        if !writable {
            actions.extend(several);
            actions.extend(link);
            return actions;
        }
        let words = if task.pinned { "Unpin" } else { "Pin" };
        actions.push((words, RowAction::Pin, false));
        let today = now().day;
        let due = task.due.map(|d| d.day);
        for (words, day) in [
            ("Due today", today),
            ("Due tomorrow", today.add(1)),
            ("Due in a week", today.add(7)),
        ] {
            if due != Some(day) {
                actions.push((words, RowAction::Due(day), false));
            }
        }
        if due.is_some() {
            actions.push(("No due date", RowAction::NoDue, false));
        }
        actions.push(("Remind me this evening", RowAction::Evening, false));
        for (words, tag) in [
            ("On PC unlock", "ondaero-pc"),
            ("On phone unlock", "ondaero-phone"),
        ] {
            let on = task.tags.iter().any(|x| x == tag);
            actions.push((words, RowAction::Device(tag), on));
        }
        let columns = self.board.list(task.list).map_or(0, |l| l.columns.len());
        if task.column + 1 < columns {
            actions.push(("Move to the next column", RowAction::Shift(true), false));
        }
        if task.column > 0 && columns > 0 {
            actions.push((
                "Move to the previous column",
                RowAction::Shift(false),
                false,
            ));
        }
        if self.board.may_prioritize(task) {
            actions.push(("Task priority", RowAction::Priority, false));
        }
        if self.board.may_heat(task) {
            let words = if self.board.is_hot(task) {
                "Not hot any more"
            } else {
                "Mark as hot"
            };
            actions.push((words, RowAction::Hot, false));
        }
        actions.extend(several);
        actions.extend(link);
        actions.push(("Delete", RowAction::Delete, false));
        actions
    }

    /// The page's tasks in another order.
    fn sort_by(&mut self, sort: planner::Sort) {
        if sort == self.board.sort_of(self.view) {
            return;
        }
        self.board
            .set_sort(self.view, sort, super::tasks_hub::new_id());
        self.scroll = 0.0;
        self.toast = Some(tr(match sort {
            planner::Sort::Hand => "Your own order: drag the tasks to where you want them",
            planner::Sort::Priority => "Sorted by priority",
            planner::Sort::Due => "Sorted by date again",
        }));
    }

    /// Its title, written over where it stands.
    fn rename_row(&mut self, id: u32) {
        if self.picking() || !self.pickable() || !self.board.task_writable(id) {
            return;
        }
        if let Some(title) = self.board.task(id).map(|task| task.title.clone()) {
            self.start_edit(Edit::RowTitle(id), title);
            self.focus = None;
        }
    }

    fn row_action(&mut self, id: u32, action: RowAction) {
        match action {
            RowAction::Open => return self.open_task(id, Some(Hit::Row(id))),
            RowAction::Rename => return self.rename_row(id),
            RowAction::MyDay => return self.change_my_day(id, None),
            RowAction::Shift(right) => return self.shift_card(id, right),
            RowAction::Several => return self.start_picking(id),
            RowAction::Delete => return self.delete_tasks(&[id], "Task deleted"),
            RowAction::Hot => {
                let hot = self.board.task(id).is_some_and(|t| self.board.is_hot(t));
                return self.board.heat(id, !hot);
            }
            RowAction::Priority => {
                let under = self.rect_of(Hit::RowMenu(id));
                return self.open_pop(PopKind::Priority(id), under, Some(Hit::Row(id)));
            }
            RowAction::Link => {
                let link = self.board.task(id).and_then(|t| self.board.link_of(t));
                let put = link.is_some_and(|l| super::field::set_clipboard(self.hwnd, &l));
                if put {
                    self.toast = Some(tr("Link copied"));
                } else {
                    self.fail(tr("The link could not be copied. Try again."));
                }
                return;
            }
            _ => {}
        }
        let Some(task) = self.board.task_mut(id) else {
            return;
        };
        match action {
            RowAction::Done => {
                task.done = !task.done;
                let (done, title) = (task.done, task.title.clone());
                let next = task.next_due(now().day);
                self.toast = Some(finished_words(done, &title, next));
            }
            RowAction::Pin => task.pinned = !task.pinned,
            RowAction::Due(day) => {
                let minute = task.due.and_then(|d| d.minute);
                task.set_due(Some(Due { day, minute }));
            }
            RowAction::NoDue => task.set_due(None),
            RowAction::Evening => {
                let at = planner::this_evening(now())
                    .unwrap_or(planner::tomorrow_morning(now(), 9 * 60));
                let repeat = task.remind.map(|r| r.repeat).unwrap_or_default();
                task.remind = Some(Remind {
                    at,
                    repeat,
                    before: None,
                });
                let words = planner::exact(at, lang(), self.twelve.get());
                self.toast = Some(format!("{} {words}", tr("Reminder saved:")));
            }
            RowAction::Device(tag) => {
                if !task.toggle_device(tag) {
                    self.toast = Some(tr("Remove a tag first"));
                }
            }
            _ => {}
        }
    }

    /// Where the open task may go, a space's lists together, this person's own first: only where they may change
    /// tasks, and never between this computer's lists and a hub's (`Board::move_to`). Its own is there in any case.
    fn places(&self) -> Vec<&planner::List> {
        let Side::Task(id) = self.side else {
            return Vec::new();
        };
        let Some(list) = self.board.task(id).map(|t| t.list) else {
            return Vec::new();
        };
        let here = self.board.local_lists().contains(&list);
        self.lists_where(|l| l.id == list || self.takes(l, here))
    }

    /// The lists this person may change, this computer's own or a hub's.
    fn lists_to(&self, local: bool) -> Vec<&planner::List> {
        self.lists_where(|l| self.takes(l, local))
    }

    fn takes(&self, list: &planner::List, local: bool) -> bool {
        self.board.writable(list.id) && self.board.local_lists().contains(&list.id) == local
    }

    fn lists_where(&self, fits: impl Fn(&planner::List) -> bool) -> Vec<&planner::List> {
        let of = |l: &planner::List| {
            let space = self.board.spaces.iter().position(|s| s.id == l.space);
            (l.kind == Kind::Board, space)
        };
        let lists = self.board.lists.iter();
        let mut places: Vec<_> = lists.filter(|l| fits(l)).collect();
        places.sort_by_key(|l| of(l));
        places
    }

    /// A card one column over; what that did to its being done is said.
    fn shift_card(&mut self, id: u32, right: bool) {
        let was = self.board.task(id).map(|t| t.done);
        self.board.shift(id, right);
        if let Some(task) = self.board.task(id).filter(|t| Some(t.done) != was) {
            let next = task.next_due(now().day);
            self.toast = Some(finished_words(task.done, &task.title, next));
        }
    }

    fn remind_off(&mut self) {
        if let Side::Task(id) = self.side
            && let Some(task) = self.board.task_mut(id)
        {
            task.remind = None;
            self.toast = Some(tr("Reminder turned off"));
        }
    }

    fn activate(&mut self, hit: Hit, keyboard: bool) {
        let today = now().day;
        if let Side::Task(id) = self.side
            && !self.board.task_writable(id)
            && matches!(
                hit,
                Hit::SubTitle(_)
                    | Hit::SubCheck(_)
                    | Hit::SubAdd
                    | Hit::SubRemove(_)
                    | Hit::Title
                    | Hit::Note
                    | Hit::Done
                    | Hit::Delete
                    | Hit::TagAdd
                    | Hit::TagRemove(_)
                    | Hit::StageButton
                    | Hit::AssignButton
                    | Hit::ListButton
                    | Hit::DueButton
                    | Hit::DueClear
                    | Hit::RemindButton
                    | Hit::RemindOff
                    | Hit::RepeatButton
                    | Hit::Repeat(_)
                    | Hit::PinButton
                    | Hit::PriorityButton
                    | Hit::HotButton
            )
        {
            self.toast = Some(tr(
                "This list is view only: its tasks can't be ticked or changed. Ask its owner for the right to edit.",
            ));
            return;
        }
        if !matches!(hit, Hit::ToastUndo | Hit::ToastCopy | Hit::ToastClose) {
            self.toast = None;
        }
        match hit {
            // The note's own.
            _ if self.note_press(hit) => {}
            // Dragged, or moved by the arrows.
            Hit::Edge(_) => {}
            Hit::Scrim => {
                if let Some(field) = self.typed_over() {
                    self.focus = Some(field);
                } else if self.over.is_some() {
                    self.close_over(keyboard);
                } else if self.menu_over {
                    self.menu_over = false;
                } else if self.side_open() {
                    self.close_side(keyboard);
                }
            }
            Hit::Collapse => {
                if self.narrow() {
                    self.menu_over = !self.menu_over;
                } else {
                    self.collapsed = !self.collapsed;
                }
            }
            Hit::Nav(view) => self.go(view),
            Hit::Mine => self.go_mine(),
            Hit::NewTask => self.new_task(keyboard),
            Hit::Person => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::Person, under, Some(hit));
            }
            Hit::TaskMenu => {
                if let Side::Task(id) = self.side {
                    self.open_pop(PopKind::Row(id), self.rect_of(hit), Some(hit));
                }
            }
            Hit::AgendaTask(id) => self.open_task(id, Some(hit)),
            Hit::CalDay(number) => {
                self.close_side(keyboard);
                self.cal_day = Some(Day::from_number(number));
                self.focus = Some(hit);
            }
            Hit::SpacesMenu => {
                if self.board.teams() {
                    self.open_pop(PopKind::Spaces, self.rect_of(hit), Some(hit));
                }
            }
            Hit::WorkspaceMenu(i) => {
                if let Some(space) = self.board.shared_spaces().get(i) {
                    self.open_pop(
                        PopKind::Workspace(space.id.clone()),
                        self.rect_of(hit),
                        Some(hit),
                    );
                }
            }
            Hit::HeadName(id) if self.edit == Some(Edit::HeadName(id)) => {}
            Hit::HeadName(id) => {
                if let Some(list) = self.board.list(id)
                    && self.board.list_renamable(id)
                {
                    let name = list.name.clone();
                    self.start_edit(Edit::HeadName(id), name);
                }
            }
            Hit::HeadSpace(id) => {
                if let Some(i) = self.space_renamable(id) {
                    self.activate(Hit::ManageSpace(i), keyboard);
                }
            }
            Hit::ListMenu(id) => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::ListMenu(id), under, Some(hit));
            }
            Hit::HiddenMenu | Hit::InAllMenu => {
                let under = self.rect_of(hit);
                let kind = if hit == Hit::HiddenMenu {
                    PopKind::Hidden
                } else {
                    PopKind::InAll
                };
                self.open_pop(kind, under, Some(hit));
            }
            Hit::HideSpace(i) | Hit::SpaceInAll(i) => {
                use crate::visibility::{Kind as What, Switch};
                let space = self.board.shared_spaces().get(i).copied().cloned();
                if let Some(space) = space {
                    if matches!(hit, Hit::HideSpace(_)) {
                        self.hide(What::Space, &space.id, &space.name);
                        self.focus = Some(Hit::HiddenMenu);
                    } else {
                        let on = !self.board.space_in_all(&space.id);
                        self.board
                            .turn_seen(What::Space, &space.id, Switch::InAll, on);
                    }
                }
            }
            Hit::CreateView => {
                if self.view != View::All || self.mine() {
                    self.go(View::All);
                    self.assignee = None;
                }
                if self.may_save_view() {
                    self.ask_view(None);
                } else {
                    self.focus = Some(Hit::FilterButton);
                    self.toast = Some(tr(
                        "Choose what to show with Filter, then press \u{201C}Save as a view\u{201D}",
                    ));
                }
            }
            Hit::ListsHead => self.lists_open = !self.lists_open,
            Hit::PinSpace(i) | Hit::MoveSpace(i, _) => {
                if let Some(id) = self.board.shared_spaces().get(i).map(|s| s.id.clone()) {
                    match hit {
                        Hit::MoveSpace(_, up) => self.board.move_space(&id, up),
                        _ => self.board.pin_space(&id),
                    }
                    // The space is elsewhere now: the focus goes with it.
                    let spaces = self.board.shared_spaces();
                    self.focus = spaces
                        .iter()
                        .position(|s| s.id == id)
                        .map(Hit::WorkspaceMenu);
                }
            }
            Hit::FoldAll => {
                self.turned.clear();
                self.keep_open();
            }
            Hit::KeepOpen => {
                if let Some(on) = self.board.menu.as_ref().map(|m| m.remember_open) {
                    self.board
                        .change_menu(crate::own_menu::Part::RememberOpen(!on));
                    self.keep_open();
                }
            }
            Hit::ConnectHub => {
                if matches!(self.over, Some(Over::Team(_))) {
                    self.close_over(false);
                }
                self.wants_settings = true;
                self.wants_devices = true;
            }
            Hit::Symbol(i) => {
                if let Some(prefix) = SYMBOLS.get(i) {
                    let old = SYMBOLS.iter().find(|s| self.text.starts_with(**s)).copied();
                    if let Some(s) = old {
                        self.text.drain(..s.len());
                    }
                    if old != Some(*prefix) {
                        self.text.insert_str(0, prefix);
                    }
                    self.error = None;
                    self.focus = None;
                }
            }
            Hit::ManageSpace(i) | Hit::EmptyList(i) => {
                if let Some(space) = self.board.shared_spaces().get(i) {
                    let empty = matches!(hit, Hit::EmptyList(_));
                    self.managed_space = serde_json::json!({"space_id":space.id});
                    let name = if empty {
                        String::new()
                    } else {
                        space.name.clone()
                    };
                    self.start_edit(Edit::Dialog, name);
                    self.dialog = Some(if empty {
                        Dialog::EmptyList
                    } else {
                        Dialog::ManageSpace
                    });
                    self.show_dialog();
                    self.focus = Some(Hit::DialogField);
                }
            }
            // What it holds is asked of the hub first; its answer opens the question.
            Hit::DeleteSpace(i) => {
                self.activate(Hit::ManageSpace(i), keyboard);
                self.activate(Hit::PreviewSpace, keyboard);
            }
            Hit::HandOver(i) => {
                if let Some(id) = self.board.shared_spaces().get(i).map(|s| s.id.clone()) {
                    self.open_hand_over(&id);
                }
            }
            Hit::LeaveSpace(i) => {
                if let Some(id) = self.board.shared_spaces().get(i).map(|s| s.id.clone())
                    && self.board.may_leave(&id)
                {
                    self.finish_edit(true);
                    self.managed_space = serde_json::json!({"space_id": id});
                    self.dialog = Some(Dialog::LeaveSpace);
                    self.show_dialog();
                    self.focus = Some(Hit::DialogNo);
                }
            }
            Hit::DialogSure => {
                self.dialog_sure = !self.dialog_sure;
                self.error = None;
            }
            Hit::PreviewSpace => {
                if self.dialog == Some(Dialog::ManageSpace)
                    && !self.request_team("space_preview", self.managed_space.clone())
                {
                    self.error = Some((Edit::Dialog, "Try again later"));
                }
            }
            Hit::Workspace(i) | Hit::People(i) => {
                if let Some(space) = self.board.shared_spaces().get(i) {
                    let id = space.id.clone();
                    if matches!(hit, Hit::People(_)) {
                        if let Some(list) = self
                            .board
                            .lists
                            .iter()
                            .find(|l| l.space == id && l.kind == Kind::Board)
                        {
                            self.open_team(list.id, id.starts_with("board:"), false);
                        } else {
                            self.open_space(&id, true);
                            self.people = (self.people.as_ref() != Some(&id)).then_some(id);
                        }
                    } else {
                        self.open_space(&id, !self.space_open_now(&id));
                    }
                    self.collapsed = false;
                }
            }
            Hit::AddPeople(anchor) | Hit::BoardTeam(anchor) => {
                self.open_team(
                    anchor,
                    matches!(hit, Hit::BoardTeam(_)),
                    matches!(hit, Hit::AddPeople(_)),
                );
            }
            Hit::TeamClose => self.close_over(keyboard),
            Hit::TeamPage(page) if self.team_out => self.heir_page = page,
            Hit::TeamPage(page) => self.team_page = page,
            Hit::TeamLine(at) => self.open_line(at),
            Hit::TeamBack | Hit::MemberStay => {
                self.team_back();
            }
            Hit::NextHands(at) => self.pick_hands(at),
            Hit::MemberRole(_) | Hit::MemberOut | Hit::MemberOutYes => self.member_press(hit),
            Hit::TeamTab(add) => {
                if self.team_adding != add {
                    self.finish_edit(false);
                    self.recipient = None;
                    self.team_page = 0;
                    self.team_adding = add;
                }
            }
            Hit::InviteRole(view) => self.read_only = view,
            Hit::PickPerson(i) => {
                if let Some(space) = &self.inviting {
                    let person = candidates(&self.board, space)
                        .get(i)
                        .map(|m| m.person.clone());
                    self.finish_edit(true);
                    self.recipient = person.filter(|id| self.recipient.as_ref() != Some(id));
                }
            }
            Hit::SendInvite => {
                if matches!(self.edit, Some(Edit::InviteEmail(_))) {
                    self.commit();
                    return;
                }
                if let (Some(space), Some(person)) = (&self.inviting, &self.recipient)
                    && self.board.role(space) == "owner"
                    && candidates(&self.board, space)
                        .iter()
                        .any(|m| &m.person == person)
                    && self.send_team_invite(serde_json::json!({"person_id":person}))
                {
                    self.close_over(keyboard);
                } else {
                    self.close_over(keyboard);
                    self.toast = Some(tr("An invitation cannot be sent right now"));
                }
            }
            Hit::ClaimEmailInvite => {
                if self.board.teams() && self.board.email_invites && self.team_request.is_none() {
                    if self.collapsed && !self.narrow() {
                        self.collapsed = false;
                    }
                    if self.narrow() {
                        self.menu_over = true;
                    }
                    self.start_edit(Edit::ClaimEmailInvite, String::new());
                }
            }
            Hit::InviteEmail(anchor) => {
                if self.over == Some(Over::Team(anchor))
                    && self.board.teams()
                    && self.can_address()
                    && self.team_request.is_none()
                    && self.edit != Some(Edit::InviteEmail(anchor))
                {
                    self.recipient = None;
                    self.start_edit(Edit::InviteEmail(anchor), String::new());
                }
            }
            Hit::RefreshInvites => {
                self.board.query_invites(super::tasks_hub::new_id());
                self.show_feed();
            }
            Hit::AcceptInvite(at) | Hit::DeclineInvite(at) => {
                let yes = matches!(hit, Hit::AcceptInvite(_));
                let id = super::tasks_hub::new_id();
                if let Some(say) = self.board.invites.answer(at, yes, id) {
                    self.board.outbox.push(say);
                }
            }
            Hit::NewWorkspace => {
                if self.creating_workspace.is_none() && self.board.teams() {
                    if self.collapsed && !self.narrow() {
                        self.collapsed = false;
                    }
                    if self.narrow() {
                        self.menu_over = true;
                    }
                    self.start_edit(Edit::NewWorkspace, String::new());
                }
            }
            Hit::NewTeamList(anchor) => {
                if let Some(space) = self.board.list(anchor).map(|l| l.space.clone()) {
                    self.open_space(&space, true);
                }
                if self.collapsed && !self.narrow() {
                    self.collapsed = false;
                }
                if self.narrow() {
                    self.menu_over = true;
                }
                self.start_edit(Edit::NewTeamList(anchor), String::new());
            }
            Hit::NewList => {
                self.lists_open = true;
                if self.collapsed && !self.narrow() {
                    self.collapsed = false;
                }
                if self.narrow() {
                    self.menu_over = true;
                }
                self.start_edit(Edit::NewList, String::new());
            }
            Hit::HubChat => {
                self.finish_edit(true);
                self.over = Some(Over::HubChat);
                self.start_edit(Edit::HubChat, String::new());
                self.focus = Some(Hit::HubChatField);
                self.hub_chat_scroll = 0.0;
                self.request_hub_chat(hosted_chat::Op::Capabilities, None);
            }
            Hit::HubChatField => self.edit = Some(Edit::HubChat),
            Hit::HubChatSend => self.submit_hub_chat(),
            Hit::HubChatCopy => {
                if let Some((_, text)) =
                    self.hub_chat.messages.iter().rev().find(|(user, _)| !*user)
                {
                    super::field::set_clipboard(self.hwnd, text);
                }
            }
            Hit::Search => {
                self.finish_edit(true);
                self.over = Some(Over::Search);
                self.edit = Some(Edit::Search);
                self.text.clear();
                self.search_opened();
                self.focus = Some(Hit::SearchField);
            }
            Hit::Files => self.open_files(),
            Hit::FilesPress(press) => self.files_press(press, keyboard),
            Hit::Approval(press) => self.approval_press(press, keyboard),
            Hit::Time(press) => self.time_press(press, keyboard),
            Hit::Past(press) => self.past_press(press, keyboard),
            Hit::Auto(press) => self.auto_press(press, keyboard),
            Hit::Repeat(press) => self.repeat_press(press, keyboard),
            Hit::Routine(press) => self.routine_press(press, keyboard),
            Hit::Bell => self.show_feed(),
            Hit::AppSettings => self.wants_settings = true,
            // What can be set of the page in sight; the app's own settings are at the menu's foot.
            Hit::Gear => self.open_pop(PopKind::Page, self.rect_of(hit), Some(hit)),
            Hit::EditSave => self.commit(),
            Hit::EditCancel => {
                self.key(VK_ESCAPE.0, false, false);
                self.ringed = keyboard;
            }
            // A click in the field already typed in leaves its words.
            Hit::Quick if self.edit == Some(Edit::Quick) => {}
            Hit::QuickDay(n) if self.edit == Some(Edit::QuickDay(n)) => {}
            Hit::QuickColumn(i) if self.edit == Some(Edit::QuickColumn(i)) => {}
            Hit::Quick => self.start_edit(Edit::Quick, String::new()),
            Hit::QuickDay(n) => self.start_edit(Edit::QuickDay(n), String::new()),
            Hit::QuickColumn(i) => {
                self.start_edit(Edit::QuickColumn(i), String::new());
            }
            Hit::Pan(right) => {
                self.pan_column(right);
            }
            Hit::Track => {
                let r = self.rect_of(hit);
                let strip = self.strip.get();
                self.pan_to(
                    (self.press_at.0 - r[0] - strip.thumb * 0.5) * strip.limit / strip.travel(),
                );
            }
            Hit::Thumb
            | Hit::NoteLink(_)
            | Hit::NoteBar
            | Hit::NoteTool(_)
            | Hit::NoteTable(_)
            | Hit::NoteAddress
            | Hit::NoteAddressSave
            | Hit::NoteAddressClose
            | Hit::NoteCheck(_)
            | Hit::NoteOpen(_)
            | Hit::NoteTake(_)
            | Hit::NoteSize(..)
            | Hit::Viewer(_) => {}
            Hit::AddColumn => match self.view {
                View::List(_) if self.board_shown().is_some() => {
                    self.start_edit(Edit::Column, String::new());
                }
                View::List(id) if self.board.columns_editable(id) => {
                    self.finish_edit(true);
                    self.dialog = Some(Dialog::NewColumn(id));
                    self.show_dialog();
                    self.start_edit(Edit::Dialog, String::new());
                    self.focus = Some(Hit::DialogField);
                }
                _ => {}
            },
            Hit::ColumnMenu(i) => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::ColumnMenu(i), under, Some(hit));
            }

            Hit::Column(_) | Hit::ColumnHead(_) => {}
            Hit::Row(id) | Hit::Check(id) if self.picking() => {
                self.toggle_pick(id);
            }
            Hit::Pick(act) => self.pick_act(act),
            Hit::Check(id) => {
                if !self.board.task_writable(id) {
                    self.toast = Some(tr(
                        "This list is view only: its tasks can't be ticked or changed. Ask its owner for the right to edit.",
                    ));
                    return;
                }
                if let Some(task) = self.board.task_mut(id) {
                    task.done = !task.done;
                    if task.done {
                        let title = task.title.clone();
                        let next = task.next_due(today);
                        self.toast = Some(finished_words(true, &title, next));
                    }
                }
            }
            // Pressed while it is typed in: it goes on.
            Hit::RowTitle(_) => {}
            Hit::Row(id) => {
                if self.side == Side::Task(id) && !self.expanded {
                    self.close_side(keyboard);
                    self.focus = Some(hit);
                    return;
                }
                self.open_task(id, Some(hit));
            }
            Hit::CardDay(id) => self.change_my_day(id, None),
            Hit::CardDue(id) | Hit::CardAssign(id) => {
                if !self.board.task_writable(id) {
                    return;
                }
                let under = self.rect_of(hit);
                let kind = if hit == Hit::CardDue(id) {
                    PopKind::Due
                } else {
                    PopKind::Assign
                };
                self.open_task(id, Some(Hit::Row(id)));
                self.open_pop(kind, under, Some(Hit::Row(id)));
            }
            Hit::RowMenu(id) => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::Row(id), under, Some(Hit::Row(id)));
            }
            Hit::Suggest => {
                if self.side == Side::Suggestions {
                    self.close_side(keyboard);
                } else {
                    self.finish_edit(true);
                    self.side = Side::Suggestions;
                    self.opened_from = Some(Hit::Suggest);
                }
            }
            Hit::SuggestAdd(id) => self.change_my_day(id, Some(true)),
            Hit::MakeBoard => {
                if let View::List(list) = self.view
                    && self.board.list(list).is_some_and(|l| l.columns.is_empty())
                    && self.board.columns_editable(list)
                {
                    for label in ["To do", "In progress", "Done"] {
                        self.board.add_column(list, &tr(label));
                    }
                }
            }
            Hit::Look(look) => {
                self.picked = None;
                // Before the page it is typed on changes.
                self.finish_edit(true);
                if let View::List(list) = self.view {
                    self.board.choose_layout(list, look);
                    self.pan.set(0.);
                    self.cancel_drag();
                    self.scroll = 0.0;
                    if look == BoardLook::Calendar {
                        self.cal_start = self.period_start(today);
                    }
                }
            }
            Hit::Browse(dest, page) => self.pages[dest as usize] = page,
            Hit::InviteBoard(id) => self.open_team(id, true, true),
            Hit::Destination(id) => {
                if self.destinations().iter().any(|l| l.id == id) {
                    self.destination = Some(id);
                    self.error = None;
                }
            }
            Hit::ResetFilters | Hit::Scope(_) | Hit::PersonFilter(_) => {
                if matches!(self.side, Side::Task(_)) {
                    self.close_side(false);
                }
                match hit {
                    Hit::Scope(n) => {
                        self.scope = match n {
                            0 => None,
                            1 => Some(String::new()),
                            _ => {
                                let Some(space) =
                                    self.board.shared_spaces().get(n - 2).map(|t| t.id.clone())
                                else {
                                    return;
                                };
                                Some(space)
                            }
                        };
                        self.destination = None;
                        self.pages[1] = 0;
                    }
                    Hit::PersonFilter(n) => {
                        let View::List(id) = self.view else {
                            return;
                        };
                        let who = if n == usize::MAX {
                            String::new()
                        } else {
                            let Some(person) = self.people(id).get(n).map(|m| m.person.clone())
                            else {
                                return;
                            };
                            person
                        };
                        self.assignee = (self.assignee.as_ref() != Some(&who)).then_some(who);
                    }
                    _ => self.clear_filters(),
                }
                self.scroll = 0.;
            }
            Hit::DeviceFilter(pc) => {
                let tag = if pc { "ondaero-pc" } else { "ondaero-phone" };
                self.finish_edit(true);
                self.tag = (self.tag.as_deref() != Some(tag)).then(|| tag.to_owned());
                self.scroll = 0.;
            }
            Hit::Device(pc) => {
                self.finish_edit(true);
                if let Side::Task(id) = self.side
                    && self.board.task_writable(id)
                    && let Some(task) = self.board.task_mut(id)
                    && !task.toggle_device(if pc { "ondaero-pc" } else { "ondaero-phone" })
                {
                    self.toast = Some(tr("Remove a tag first"));
                }
            }
            Hit::ExpandTask => {
                self.finish_edit(true);
                self.expanded = !self.expanded;
                self.panel_scroll = 0.;
            }
            Hit::FilterButton => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::Filter, under, Some(hit));
            }
            Hit::GroupButton => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::Groups, under, Some(hit));
            }
            Hit::PeriodButton => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::Period, under, Some(hit));
            }
            Hit::CalToday => {
                self.cal_day = None;
                self.cal_start = self.period_start(today);
            }
            Hit::CalStep(forward) => {
                self.cal_start = if self.period == MONTH {
                    self.cal_day = None;
                    let first = self.cal_month();
                    self.period_start(first.add(if forward { 31 } else { -1 }))
                } else {
                    let step = i64::from(self.period);
                    self.cal_start.add(if forward { step } else { -step })
                };
            }
            Hit::CalMore(number) => {
                let day = crate::calendar::Day::from_number(number);
                if self.period > 1 {
                    self.period = 1;
                    self.cal_start = day;
                    self.scroll = 0.0;
                } else {
                    // More than a day's page holds: the lists have them all.
                    self.go(if day >= today && day < today.add(7) {
                        View::Next7
                    } else {
                        View::All
                    });
                }
            }
            Hit::CalPeriod(n) => {
                // Around the day that was looked at.
                let day = self.agenda_day(today);
                self.period = n;
                self.cal_start = self.period_start(day);
                self.scroll = 0.0;
            }
            Hit::CalAdd if self.waiting() => {
                self.toast = Some(tr("Your tasks show here once this computer reaches it."));
            }
            Hit::CalAdd => {
                self.finish_edit(true);
                self.dialog = Some(Dialog::NewTask(Due {
                    day: self.agenda_day(today),
                    minute: None,
                }));
                self.show_dialog();
                self.start_edit(Edit::Dialog, String::new());
                self.focus = Some(Hit::DialogField);
            }
            Hit::CalSlot(n, hour) => {
                self.finish_edit(true);
                self.dialog = Some(Dialog::NewTask(Due {
                    day: Day::from_number(n),
                    minute: Some(hour * 60),
                }));
                self.show_dialog();
                self.start_edit(Edit::Dialog, String::new());
                self.focus = Some(Hit::DialogField);
            }
            // The chat's own, over an open task too.
            Hit::Close if self.over.is_some() => self.close_over(keyboard),
            Hit::Close => self.close_side(keyboard),
            Hit::Title => {
                if self.edit == Some(Edit::Title) {
                    return;
                }
                let title = match self.side {
                    Side::Task(id) => self
                        .board
                        .task(id)
                        .map(|t| t.title.clone())
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                self.start_edit(Edit::Title, title);
            }
            Hit::Note => {
                if self.edit == Some(Edit::Note) {
                    return;
                }
                let note = match self.side {
                    Side::Task(id) => self
                        .board
                        .task(id)
                        .map(|t| t.note.clone())
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                self.start_edit(Edit::Note, note);
            }
            Hit::ListButton => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::List, under, Some(hit));
            }
            Hit::DueButton => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::Due, under, Some(hit));
            }
            Hit::DueClear => self.set_due(None),
            Hit::RemindButton => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::Remind, under, Some(hit));
            }
            Hit::RemindOff => {
                self.remind_off();
                self.focus = Some(Hit::RemindButton);
            }
            Hit::RepeatButton => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::Repeat, under, Some(hit));
            }
            Hit::MyDayButton => {
                if let Side::Task(id) = self.side {
                    self.change_my_day(id, None);
                }
            }
            Hit::PriorityButton => {
                if let Side::Task(id) = self.side {
                    let under = self.rect_of(hit);
                    self.open_pop(PopKind::Priority(id), under, Some(hit));
                }
            }
            Hit::HotButton => {
                if let Side::Task(id) = self.side {
                    self.row_action(id, RowAction::Hot);
                }
            }
            Hit::PinButton => {
                if let Side::Task(id) = self.side
                    && let Some(task) = self.board.task_mut(id)
                {
                    task.pinned = !task.pinned;
                }
            }
            Hit::OwnOrder => {
                if self.board.may_sort_by_priority(self.view) {
                    let under = self.rect_of(hit);
                    self.open_pop(PopKind::Sort, under, Some(hit));
                } else {
                    self.sort_by(if self.board.by_hand(self.view) {
                        planner::Sort::Due
                    } else {
                        planner::Sort::Hand
                    });
                }
            }
            Hit::StageButton => {
                self.open_pop(PopKind::Stage, self.rect_of(hit), Some(hit));
            }
            Hit::AssignButton => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::Assign, under, Some(hit));
            }
            Hit::FileAdd => {
                if let Side::Task(id) = self.side {
                    self.wants_pick = Some(Pick::Attach(id, false));
                }
            }
            Hit::WorkLink(i) => self.work_link(i),
            Hit::WorkFree => self.work_free(),
            Hit::FileOpen(i) => {
                if let Side::Task(id) = self.side
                    && let Some(file) = self.board.task(id).and_then(|t| t.attachments.get(i))
                {
                    let (id, name) = (file.id.clone(), file.name.clone());
                    let picture = super::note_pictures::shown(&file.mime);
                    self.open_kept(&id, &name, picture);
                }
            }
            Hit::FileRemove(i) => {
                if let Side::Task(id) = self.side
                    && let Some(file) = self.board.task(id).and_then(|t| t.attachments.get(i))
                {
                    self.deleting = Some((file.id.clone(), file.name.clone()));
                    self.dialog = Some(Dialog::DeleteFile(id, i));
                    self.show_dialog();
                    self.focus = Some(Hit::DialogNo);
                }
            }
            Hit::SendAgain => {
                if let Side::Task(id) = self.side {
                    self.finish_edit(true);
                    self.board.send_again(id);
                }
            }
            Hit::AsAtHub => {
                if let Side::Task(id) = self.side {
                    self.finish_edit(false);
                    super::tasks_hub::with_clock(|clock| self.board.as_at_hub(id, clock));
                    self.focus = Some(Hit::Title);
                }
            }
            Hit::UploadStop(number) => {
                if let Some(one) = self.board.uploads.take(number)
                    && one.state != crate::uploads::State::Going
                {
                    super::tasks_hub::sent_and_gone(&one.path);
                }
                self.toast = None;
                self.board.send_files();
            }
            Hit::UploadAgain(number) => {
                let files = self
                    .board
                    .uploads
                    .get(number)
                    .map(|one| one.task.clone())
                    .map(|task| self.board.files_on(&task))
                    .unwrap_or_default();
                if let Some((one, file)) = self.board.uploads.retry(number, &files) {
                    super::tasks_hub::sent_and_gone(&one.path);
                    self.file_came(&one, file);
                }
                self.board.send_files();
            }
            Hit::CommentAdd => {
                if self.edit != Some(Edit::Comment)
                    && let Side::Task(id) = self.side
                    && self.board.task_writable(id)
                {
                    let draft = self.board.comment_drafts.remove(&id).unwrap_or_default();
                    self.start_edit(Edit::Comment, draft);
                }
            }
            Hit::CommentRemove(i) => {
                if let Side::Task(id) = self.side
                    && let Some(comment) = self.board.comments.get(&id).and_then(|c| c.get(i))
                {
                    let mut words: String = comment.text.chars().take(80).collect();
                    if words.len() < comment.text.len() {
                        words = format!("{}\u{2026}", words.trim_end());
                    }
                    self.deleting = Some((comment.id.clone(), words));
                    self.dialog = Some(Dialog::DeleteComment(id));
                    self.show_dialog();
                    self.focus = Some(Hit::DialogNo);
                }
            }
            Hit::Done => {
                if let Side::Task(id) = self.side {
                    self.activate(Hit::Check(id), keyboard);
                }
            }
            Hit::SubTitle(i) => {
                if self.edit != Some(Edit::RenameStep(i))
                    && let Side::Task(id) = self.side
                    && let Some(step) = self.board.task(id).and_then(|t| t.subtasks.get(i)).cloned()
                {
                    self.start_edit(Edit::RenameStep(i), step.title);
                    self.step_id = step.id;
                }
            }
            Hit::SubCheck(i) => {
                self.finish_edit(true);
                if let Side::Task(id) = self.side
                    && let Some(sub) = self.board.task_mut(id).and_then(|t| t.subtasks.get_mut(i))
                {
                    sub.done = !sub.done;
                }
            }
            Hit::SubAdd => {
                if self.edit != Some(Edit::Subtask) {
                    self.start_edit(Edit::Subtask, String::new());
                }
            }
            Hit::TagAdd => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::Tag, under, Some(hit));
            }
            Hit::TagRemove(i) => {
                if let Side::Task(id) = self.side
                    && let Some(task) = self.board.task_mut(id)
                    && i < task.tags.len()
                {
                    task.tags.remove(i);
                    self.focus = Some(Hit::TagAdd);
                }
            }
            Hit::SubRemove(i) => {
                self.finish_edit(self.edit != Some(Edit::RenameStep(i)));
                if let Side::Task(id) = self.side
                    && let Some(task) = self.board.task_mut(id)
                    && i < task.subtasks.len()
                {
                    task.subtasks.remove(i);
                    self.focus = Some(if i < task.subtasks.len() {
                        Hit::SubRemove(i)
                    } else {
                        Hit::SubAdd
                    });
                }
            }
            Hit::Delete => {
                if let Side::Task(id) = self.side {
                    self.delete_tasks(&[id], "Task deleted");
                }
            }
            Hit::RowDelete(id) => self.delete_tasks(&[id], "Task deleted"),
            Hit::Pop(i) => self.pick(i),
            Hit::PickDate(n) => {
                if let Some(pick) = &mut self.picker {
                    pick.go(Day::from_number(n));
                }
            }
            Hit::PickMonth(forward) => {
                if let Some(pick) = &mut self.picker {
                    let first = Day {
                        day: 1,
                        ..pick.month
                    };
                    let there = first.add(if forward { 31 } else { -1 });
                    pick.month = Day { day: 1, ..there };
                }
            }
            Hit::PickTime => {
                if self.edit != Some(Edit::PickTime) {
                    let twelve = self.twelve.get();
                    let words = self
                        .picker
                        .and_then(|pick| pick.minute)
                        .map(|minute| planner::time_words(minute, twelve))
                        .unwrap_or_default();
                    self.start_edit(Edit::PickTime, words);
                    self.caret.sync(&self.text, &format!("{:?}", self.edit));
                    self.caret.place(&self.text, 0, false);
                    self.caret.place(&self.text, self.text.len(), true);
                }
            }
            Hit::PickMinute(step) => {
                self.finish_edit(false);
                if let Some(pick) = &mut self.picker {
                    pick.wrong = false;
                    let m = pick.minute.unwrap_or(planner::MORNING) as i32 + step;
                    pick.minute = Some(m.rem_euclid(24 * 60) as u32);
                }
            }
            Hit::PickAllDay => {
                self.finish_edit(false);
                if let Some(pick) = &mut self.picker {
                    pick.wrong = false;
                    pick.minute = if pick.minute.is_some() {
                        None
                    } else {
                        Some(planner::MORNING)
                    };
                }
            }
            Hit::PickSave => {
                if self.picker.is_some_and(|pick| pick.wrong) {
                    self.error = Some((Edit::PickTime, "Type a time like 9:30"));
                } else if let Some(pick) = self.picker {
                    self.close_over(keyboard);
                    if pick.until {
                        self.repeat_until(pick.day);
                    } else if pick.remind {
                        self.set_remind(At {
                            day: pick.day,
                            minute: pick.minute.unwrap_or(9 * 60),
                        });
                        self.focus = Some(Hit::RemindButton);
                    } else {
                        self.set_due(Some(Due {
                            day: pick.day,
                            minute: pick.minute,
                        }));
                        self.focus = Some(Hit::DueButton);
                    }
                }
            }
            Hit::PickCancel | Hit::DialogNo => self.close_over(keyboard),
            Hit::DialogYes => self.dialog_yes(),
            Hit::DialogPick(i) if self.dialog == Some(Dialog::HandOver) => self.pick_heir(i),
            Hit::DialogPick(i) => self.dialog_pick = i,
            Hit::DialogField => self.edit = Some(Edit::Dialog),
            Hit::Given(press) => self.given(press),
            Hit::SearchField => self.edit = Some(Edit::Search),
            Hit::Found(id) => self.found(id),
            Hit::FoundSaid(at) => self.found_said(at),
            Hit::SearchHere(here) => self.search_here(here),
            Hit::FoundList(id) => {
                self.close_over(false);
                self.go(View::List(id));
            }
            Hit::FeedItem(i) => {
                let task = self.board.feed.get(i).and_then(|n| n.task);
                if let Some(note) = self.board.feed.get_mut(i) {
                    note.seen = true;
                }
                if let Some(id) = task.filter(|id| self.board.task(*id).is_some()) {
                    self.close_over(keyboard);
                    self.open_task(id, Some(Hit::Bell));
                }
            }
            Hit::FeedClear => {
                self.board.feed.clear();
            }
            Hit::ToastUndo => {
                self.undo();
            }
            Hit::ToastClose => {
                // Also one whose time has just passed: it was still in sight.
                if self.undos.count() > 0 {
                    let ids = self.undos.drain();
                    self.board.release(&ids);
                } else if self.toast.take().is_none() {
                    self.lost = None;
                }
                self.arm_undo_timer();
            }
            Hit::ToastCopy => {
                if let Some(lost) = &self.lost {
                    if crate::win::shelf::clipboard::put_text(self.hwnd, &lost.text).is_some() {
                        self.lost = None;
                        self.toast = Some(tr("Copied"));
                    } else {
                        self.toast = Some(tr("The clipboard is busy. Try again."));
                    }
                }
            }
        }
    }

    /// Whether letters go to a field.
    pub fn typing(&self) -> bool {
        self.edit.is_some()
    }

    // WM_CHAR delivers non-BMP characters as two UTF-16 units (including Win + .).
    pub fn typed_unit(&mut self, unit: u16) {
        let first = self.high_surrogate.take();
        if (0xd800..=0xdbff).contains(&unit) {
            self.high_surrogate = Some(unit);
        } else if let Some(c) = char::from_u32(u32::from(unit)) {
            self.typed(c);
        } else if let Some(high) = first
            && let Some(Ok(c)) = char::decode_utf16([high, unit]).next()
        {
            self.typed(c);
        }
    }

    /// A letter typed, at the caret in place of what is selected. Backspace, Ctrl+V and the rest come as keys
    /// (`key`): their characters aren't typed.
    pub fn typed(&mut self, c: char) {
        if c.is_control() || self.over == Some(Over::Viewer) || self.note_letter(c) {
            return;
        }
        self.caret.sync(&self.text, &format!("{:?}", self.edit));
        let lines = false;
        let most = self.most();
        if self.caret.insert(
            &mut self.text,
            c.encode_utf8(&mut [0; 4]),
            lines,
            most,
            true,
        ) {
            self.retyped();
        }
        self.say_cut();
    }

    /// Words that did not fit in their field are told of; no longer once the field takes them.
    fn say_cut(&mut self) {
        let short = matches!(self.edit, None | Some(Edit::PickTime | Edit::Search));
        if self.caret.cut && !short {
            let words = tr("It did not all fit. The most characters here:");
            let words = format!("{words} {}", self.most());
            self.cut = Some(words.clone());
            if self.edit == Some(Edit::Dialog) {
                // A dialog covers the toast.
                self.error = Some((
                    Edit::Dialog,
                    "It did not all fit: this is as long as it can be",
                ));
            } else {
                self.toast = Some(words);
            }
        } else if let Some(words) = self.cut.take()
            && self.toast.as_ref() == Some(&words)
        {
            self.toast = None;
        }
    }

    /// Where the caret is, in the window's pixels: an input method shows there what it composes.
    pub(super) fn caret_area(&self) -> Option<windows::Win32::Foundation::RECT> {
        self.edit?;
        let noted = match &self.pad {
            Some(pad) if self.edit == Some(Edit::Note) && !self.note_link => self
                .noted
                .caret(pad.caret)
                .map(|(x, y, tall)| [x, y, 1.0, tall]),
            _ => None,
        };
        let [x, y, w, h] = noted.or(self.caret_at.get())?;
        Some(windows::Win32::Foundation::RECT {
            left: x.round() as i32,
            top: y.round() as i32,
            right: (x + w).ceil() as i32,
            bottom: (y + h).ceil() as i32,
        })
    }

    /// The words typed changed.
    fn retyped(&mut self) {
        self.error = None;
        if self.edit == Some(Edit::Search) {
            self.focus = Some(Hit::SearchField);
            self.search_typed();
        } else if let Some(Edit::InviteEmail(id)) = self.edit {
            self.focus = Some(Hit::InviteEmail(id));
        } else if self.edit == Some(Edit::PickTime)
            && let Some(pick) = &mut self.picker
        {
            // As it is typed, so the line under it says what will be saved.
            let empty = self.text.trim().is_empty();
            let said = planner::time_said(&self.text);
            pick.wrong = said.is_none() && (pick.remind || !empty);
            if said.is_some() || (empty && !pick.remind) {
                pick.minute = said;
            }
        }
    }

    /// How many characters the field being typed in takes.
    fn most(&self) -> usize {
        match self.edit {
            // An address for the note's words.
            Some(Edit::Note) => 2000,
            Some(
                Edit::RenameStep(_)
                | Edit::Subtask
                | Edit::Title
                | Edit::RowTitle(_)
                | Edit::Quick
                | Edit::QuickDay(_)
                | Edit::QuickColumn(_),
            ) => planner::TITLE,
            Some(Edit::Dialog) if matches!(self.dialog, Some(Dialog::NewTask(_))) => planner::TITLE,
            Some(Edit::Comment) => planner::COMMENT,
            Some(Edit::HubChat) => 4000,
            Some(Edit::ClaimEmailInvite) => 400,
            Some(Edit::Tag) => planner::TAG,
            Some(Edit::Column | Edit::RenameColumn(_)) => planner::COLUMN_NAME,
            Some(
                Edit::NewList
                | Edit::NewTeamList(_)
                | Edit::RenameList(_)
                | Edit::HeadName(_)
                | Edit::NewWorkspace
                | Edit::Dialog,
            ) => planner::LIST_NAME,
            Some(Edit::InviteEmail(_)) => 254,
            Some(Edit::PickTime) => 8,
            _ => 200,
        }
    }

    /// A key for the field being typed in (`typing::Caret`): whether it took it.
    fn field_key(&mut self, key: u16) -> bool {
        self.caret.sync(&self.text, &format!("{:?}", self.edit));
        // A list pasted where one step is typed: a step for each of its lines.
        if self.edit == Some(Edit::Subtask)
            && super::field::pasting(self.hwnd, key)
            && self.text.trim().is_empty()
            && let Side::Task(id) = self.side
            && let Some(words) = super::field::clipboard(self.hwnd)
            && planner::step_lines(&words).nth(1).is_some()
        {
            let count = self.board.add_steps(id, &words);
            let left = planner::step_lines(&words).count() - count;
            self.toast = Some(format!("{} {count}", tr("Subtasks added:")));
            if left > 0
                && let Some(said) = &mut self.toast
            {
                said.push_str(&format!(". {} {left}", tr("Did not fit, 100 at most:")));
            }
            return true;
        }
        let (lines, most) = (false, self.most());
        match super::field::press_in(self.hwnd, &mut self.caret, &mut self.text, key, lines, most) {
            Some(changed) => {
                if changed {
                    self.retyped();
                }
                self.say_cut();
                true
            }
            None => false,
        }
    }

    /// A key; whether it was Tasks' to take.
    pub fn key(&mut self, key: u16, shift: bool, control: bool) -> bool {
        let today = now().day;
        let _ = today;
        if key == VK_ESCAPE.0 {
            self.ringed = true;
            if self.cancel_drag() {
            } else if self.over.is_none() && self.note_link {
                self.note_link = false;
            } else if self.team_back() {
            } else if self.over.is_some() {
                self.close_over(true);
            } else if let Some(edit) = self.edit {
                self.finish_edit(matches!(edit, Edit::Note));
                self.focus = Some(match edit {
                    Edit::Title => Hit::Title,
                    Edit::RowTitle(id) => Hit::Row(id),
                    Edit::Note => Hit::Note,
                    Edit::NewList => Hit::NewList,
                    Edit::RenameList(id) => Hit::Nav(View::List(id)),
                    Edit::HeadName(id) => Hit::HeadName(id),
                    Edit::NewTeamList(anchor) => Hit::NewTeamList(anchor),
                    Edit::NewWorkspace => Hit::NewWorkspace,
                    Edit::InviteEmail(anchor) => Hit::InviteEmail(anchor),
                    Edit::ClaimEmailInvite => Hit::ClaimEmailInvite,
                    Edit::Subtask => Hit::SubAdd,
                    Edit::RenameStep(i) => Hit::SubTitle(i),
                    Edit::Tag => Hit::TagAdd,
                    Edit::QuickDay(n) => Hit::QuickDay(n),
                    Edit::QuickColumn(i) => Hit::QuickColumn(i),
                    Edit::Column => Hit::AddColumn,
                    Edit::RenameColumn(i) => Hit::ColumnMenu(i),
                    _ => Hit::Quick,
                });
            } else if self.menu_over {
                self.menu_over = false;
            } else if self.side_open() {
                self.close_side(true);
            } else if self.picking() {
                self.stop_picking();
            } else {
                return false;
            }
            return true;
        }
        if self.over == Some(Over::Viewer) && self.view_key(key) {
            return true;
        }
        // A long list of people or files goes by with the arrows; Tab stops on what is in sight.
        if self.over == Some(Over::Files) && (key == VK_DOWN.0 || key == VK_UP.0) {
            let step = 96.0 * self.scale();
            return self.files_wheel(if key == VK_UP.0 { step } else { -step });
        }
        if self.over == Some(Over::Approvals) && (key == VK_DOWN.0 || key == VK_UP.0) {
            let step = 96.0 * self.scale();
            return self.approvals_wheel(if key == VK_UP.0 { step } else { -step });
        }
        if self.over == Some(Over::Time) && (key == VK_DOWN.0 || key == VK_UP.0) {
            let step = 96.0 * self.scale();
            return self.time_wheel(if key == VK_UP.0 { step } else { -step });
        }
        if self.over == Some(Over::Past) && (key == VK_DOWN.0 || key == VK_UP.0) {
            let step = 96.0 * self.scale();
            return self.past_wheel(if key == VK_UP.0 { step } else { -step });
        }
        if self.over == Some(Over::Auto) && (key == VK_DOWN.0 || key == VK_UP.0) {
            let step = 96.0 * self.scale();
            return self.auto_wheel(if key == VK_UP.0 { step } else { -step });
        }
        if self.over == Some(Over::Repeat) && (key == VK_DOWN.0 || key == VK_UP.0) {
            let step = 96.0 * self.scale();
            return self.repeat_wheel(if key == VK_UP.0 { step } else { -step });
        }
        if self.over == Some(Over::Routine) && (key == VK_DOWN.0 || key == VK_UP.0) {
            let step = 96.0 * self.scale();
            return self.routine_wheel(if key == VK_UP.0 { step } else { -step });
        }
        // Files copied in Explorer go onto the open task.
        if self.over.is_none()
            && super::field::pasting(self.hwnd, key)
            && let Side::Task(id) = self.side
            && let Some(files) = super::shelf::clipboard::copied_files(self.hwnd)
            && self.attach(id, files, self.edit == Some(Edit::Note))
        {
            return true;
        }
        if control && (key == VK_DOWN.0 || key == VK_UP.0) && self.edit.is_none() {
            self.ringed = true;
            if self.over.is_none() && self.step_place(key == VK_DOWN.0) {
                return true;
            }
        }
        if control
            && (key == VK_LEFT.0 || key == VK_RIGHT.0)
            && self.edit.is_none()
            && self.over.is_none()
            && self.step_column(key == VK_RIGHT.0)
        {
            self.ringed = true;
            return true;
        }
        if let Some(Hit::Edge(edge)) = self.focus
            && !control
            && self.edit.is_none()
            && self.over.is_none()
            && self.edge_key(edge, key)
        {
            return true;
        }
        if control && key == VK_F.0 && self.over.is_none() {
            self.activate(Hit::Search, true);
            return true;
        }
        if matches!(self.edit, Some(Edit::InviteEmail(_))) {
            if key == VK_TAB.0 {
                self.focus_step(!shift);
                return true;
            }
            if let Some(hit) = self.focus
                && !matches!(hit, Hit::InviteEmail(_))
                && key == VK_RETURN.0
            {
                self.activate(hit, true);
                return true;
            }
        }
        if self.edit.is_some() && self.over != Some(Over::Viewer) {
            if self.note_key(key, shift, control)
                || (self.edit != Some(Edit::Note) || self.note_link) && self.field_key(key)
            {
                return true;
            }
            if key == VK_RETURN.0 {
                self.commit();
                return true;
            }
            if key == VK_TAB.0 {
                // On to the buttons and back: what is typed in a window over the page stays there.
                if matches!(self.edit, Some(Edit::Dialog | Edit::Search | Edit::HubChat)) {
                    self.edit = None;
                } else {
                    self.finish_edit(true);
                }
            } else if key == VK_DOWN.0 && self.edit == Some(Edit::Search) {
                self.search_step(true);
                return true;
            } else {
                return key == VK_BACK.0
                    || key == VK_DELETE.0
                    || key == VK_LEFT.0
                    || key == VK_RIGHT.0;
            }
        }
        self.ringed = true;
        // The month's days, likewise.
        if self.over.is_none()
            && self.period == MONTH
            && let Some(Hit::CalDay(number)) = self.focus
            && let Some((_, step)) = [
                (VK_LEFT.0, -1),
                (VK_RIGHT.0, 1),
                (VK_UP.0, -7),
                (VK_DOWN.0, 7),
            ]
            .iter()
            .find(|(k, _)| *k == key)
        {
            let day = Day::from_number(number + step);
            if !self.month_has(day) {
                self.cal_start = self.period_start(day);
            }
            self.cal_day = Some(day);
            self.focus = Some(Hit::CalDay(day.number()));
            return true;
        }
        // In the date picker the arrows go over the days, as in any calendar.
        if self.over == Some(Over::Picker)
            && let Some(pick) = &mut self.picker
            && let Some(step) = [
                (VK_LEFT.0, -1),
                (VK_RIGHT.0, 1),
                (VK_UP.0, -7),
                (VK_DOWN.0, 7),
            ]
            .iter()
            .find_map(|(k, step)| (*k == key).then_some(*step))
        {
            let day = pick.day.add(step);
            pick.go(day);
            self.focus = Some(Hit::PickDate(day.number()));
            return true;
        }
        // Page Up and Page Down: the same day a month away. Enter on the chosen day keeps it.
        if self.over == Some(Over::Picker)
            && let Some(pick) = &mut self.picker
        {
            if key == VK_PRIOR.0 || key == VK_NEXT.0 {
                let day = pick.day.a_month_on(key == VK_NEXT.0);
                pick.go(day);
                self.focus = Some(Hit::PickDate(day.number()));
                return true;
            }
            if key == VK_RETURN.0 && self.focus == Some(Hit::PickDate(pick.day.number())) {
                self.activate(Hit::PickSave, true);
                return true;
            }
        }
        match key {
            k if k == VK_TAB.0 => {
                self.focus_step(!shift);
                true
            }
            k if k == VK_RETURN.0 || k == VK_SPACE.0 => {
                let Some(focus) = self.focus else {
                    self.focus_step(true);
                    return true;
                };
                if k == VK_RETURN.0
                    && shift
                    && let Hit::Row(id) = focus
                {
                    self.open_task(id, Some(focus));
                    self.expanded = true;
                    self.focus = Some(Hit::Note);
                } else if k == VK_SPACE.0
                    && control
                    && let Hit::Row(id) | Hit::Check(id) = focus
                {
                    self.toggle_pick(id);
                } else if k == VK_SPACE.0
                    && let Hit::Row(id) = focus
                {
                    self.activate(Hit::Check(id), true);
                } else {
                    self.activate(focus, true);
                }
                true
            }
            // Home and End: a menu's first and last.
            k if (k == 0x24 || k == 0x23) && self.over == Some(Over::Pop) => {
                let kind = self.pop.as_ref().map(|pop| pop.kind.clone());
                let count = kind.map_or(0, |kind| self.pop_items(&kind, lang(), true).len());
                self.focus = Some(Hit::Pop(if k == 0x24 {
                    0
                } else {
                    count.saturating_sub(1)
                }));
                true
            }
            k if k == VK_DOWN.0 || k == VK_UP.0 => {
                if self.over == Some(Over::Search) {
                    self.search_step(k == VK_DOWN.0);
                } else {
                    self.row_step(k == VK_DOWN.0);
                }
                true
            }
            k if (k == VK_LEFT.0 || k == VK_RIGHT.0)
                && !control
                && self.over.is_none()
                && self.side == Side::Nothing
                && !self.menu_over
                && self.strip.get().limit > 0. =>
            {
                let right = k == VK_RIGHT.0;
                self.pan_column(right);
                self.focus = Some(Hit::Pan(if self.pan.get() <= 0. {
                    true
                } else if self.pan.get() >= self.strip.get().limit {
                    false
                } else {
                    right
                }));
                true
            }
            k if k == VK_F2.0 => {
                if let Some(Hit::Row(id) | Hit::Check(id) | Hit::RowMenu(id)) = self.focus {
                    self.rename_row(id);
                }
                true
            }
            k if (k == VK_LEFT.0 || k == VK_RIGHT.0) && control => {
                if let Some(Hit::Row(id)) = self.focus
                    && self.board_shown().is_some()
                {
                    self.shift_card(id, k == VK_RIGHT.0);
                    if let Some(task) = self.board.task(id) {
                        let strip = self.strip.get();
                        let start = task.column as f64 * strip.pitch;
                        let (left, right) = self.middle();
                        let last =
                            start + strip.pitch - page_view::GAP * self.scale() - (right - left);
                        self.pan_to(self.pan.get().max(last).min(start));
                        self.focus = Some(Hit::Row(id));
                    }
                }
                true
            }
            // Ctrl+A while several are picked: all of them.
            0x41 if control && self.picking() && self.over.is_none() => {
                self.pick_act(pick_view::Act::All);
                true
            }
            k if k == VK_DELETE.0 && self.picking() && self.over.is_none() => {
                // Never the one under the focus alone, which may not be picked.
                let ids = self.picks();
                if !ids.is_empty() && ids.iter().all(|id| self.board.task_writable(*id)) {
                    self.pick_act(pick_view::Act::Delete);
                }
                true
            }
            k if k == VK_DELETE.0 => {
                let selected = match self.focus {
                    Some(Hit::Row(id) | Hit::Check(id) | Hit::RowMenu(id) | Hit::RowDelete(id)) => {
                        Some(id)
                    }
                    _ => match self.side {
                        Side::Task(id) => Some(id),
                        _ => None,
                    },
                };
                if let Some(id) = selected
                    && self.over.is_none()
                {
                    self.delete_tasks(&[id], "Task deleted");
                }
                true
            }
            // Ctrl+Z: the newest delete undone, while its Undo shows.
            0x5A if control => self.undo(),
            // The menu key, or Shift+F10: the menu of the row or list with the focus.
            k if k == 0x5D || (k == 0x79 && shift) => match self.focus {
                Some(
                    hit @ (Hit::Row(_)
                    | Hit::Nav(View::List(_))
                    | Hit::SpacesMenu
                    | Hit::Workspace(_)
                    | Hit::WorkspaceMenu(_)
                    | Hit::ListMenu(_)
                    | Hit::ColumnMenu(_)),
                ) => {
                    let r = self.rect_of(hit);
                    self.context_on(hit, r[0] + 24.0 * self.scale(), r[1] + r[3]);
                    true
                }
                _ => false,
            },
            k if self.over.is_none() && !control && !self.full_task() => {
                let view = match k {
                    0x31 => Some(View::MyDay),
                    0x32 => Some(View::Next7),
                    0x33 => Some(View::All),
                    0x34 => Some(View::Calendar),
                    _ => None,
                };
                if let Some(view) = view {
                    self.go(view);
                    return true;
                }
                if k == 0x4E {
                    self.new_task(true);
                    // The N itself isn't typed.
                    self.swallow_char = true;
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn focusable(&self) -> Vec<Hit> {
        let from = self.modal_from.get();
        let mut seen = Vec::new();
        // The picker's days are one stop, the arrows go over them: Tab does not pass all six weeks.
        let day = self
            .picker
            .map(|pick| match pick.day.month == pick.month.month {
                true if pick.day.year == pick.month.year => pick.day,
                _ => Day {
                    day: 1,
                    ..pick.month
                },
            });
        for (_, hit) in
            self.targets
                .borrow()
                .iter()
                .skip(if self.over.is_some() { from } else { 0 })
        {
            if let Hit::PickDate(n) = hit
                && day.is_some_and(|day| day.number() != *n)
            {
                continue;
            }
            if hit.stops() && *hit != Hit::Scrim.not_scrim() && !seen.contains(hit) {
                seen.push(*hit);
            }
        }
        seen
    }

    fn focus_step(&mut self, forward: bool) {
        let all = self.focusable();
        if all.is_empty() {
            return;
        }
        let at = self.focus.and_then(|f| all.iter().position(|h| *h == f));
        let next = match (at, forward) {
            (None, true) if self.focus.is_some() => self.focus_at.get() % all.len(),
            (None, false) if self.focus.is_some() => {
                (self.focus_at.get().min(all.len()) + all.len() - 1) % all.len()
            }
            (None, true) => 0,
            (None, false) => all.len() - 1,
            (Some(i), true) => (i + 1) % all.len(),
            (Some(i), false) => (i + all.len() - 1) % all.len(),
        };
        self.focus = Some(all[next]);
        self.ringed = true;
        // A field come to by Tab is typed in at once.
        self.edit = match all[next] {
            Hit::DialogField => Some(Edit::Dialog),
            Hit::SearchField => Some(Edit::Search),
            Hit::HubChatField => Some(Edit::HubChat),
            _ => self.edit,
        };
    }

    /// Up and Down: the next row (task, menu item, result) in that direction.
    fn row_step(&mut self, down: bool) {
        let rows: Vec<Hit> = self
            .focusable()
            .into_iter()
            .filter(|h| {
                matches!(
                    h,
                    Hit::Row(_)
                        | Hit::Pop(_)
                        | Hit::Found(_)
                        | Hit::FoundList(_)
                        | Hit::Nav(_)
                        | Hit::DialogPick(_)
                        | Hit::FeedItem(_)
                )
            })
            .collect();
        let same = |a: &Hit, b: &Hit| std::mem::discriminant(a) == std::mem::discriminant(b);
        let rows: Vec<Hit> = match self.focus {
            Some(f) if rows.iter().any(|r| same(r, &f)) => {
                rows.into_iter().filter(|r| same(r, &f)).collect()
            }
            _ => rows
                .into_iter()
                .filter(|r| !matches!(r, Hit::Nav(_)))
                .collect(),
        };
        if rows.is_empty() {
            return;
        }
        let at = self.focus.and_then(|f| rows.iter().position(|h| *h == f));
        // The row it was on is gone: the one that took its place, or the one before.
        let all = self.focusable();
        let gone = self.focus.filter(|_| at.is_none()).map(|_| {
            let from = self.focus_at.get();
            let place = |hit: &Hit| all.iter().position(|h| h == hit).unwrap_or(0);
            let after = rows.iter().position(|hit| place(hit) >= from);
            match after {
                Some(i) if down => i,
                Some(i) => i.saturating_sub(1),
                None => rows.len() - 1,
            }
        });
        let next = match (at, down) {
            (None, _) => gone.unwrap_or(0),
            (Some(i), true) => (i + 1).min(rows.len() - 1),
            (Some(i), false) => i.saturating_sub(1),
        };
        self.focus = Some(rows[next]);
        if let Hit::DialogPick(i) = rows[next] {
            if self.dialog == Some(Dialog::HandOver) {
                self.pick_heir(i);
            }
            self.dialog_pick = i;
        }
    }

    /// A letter that came with a key Tasks already took (N): not typed.
    pub fn swallow(&mut self) -> bool {
        std::mem::take(&mut self.swallow_char)
    }

    /// Esc on the window: whether it is used up (the window doesn't close on it).
    pub fn wants_text_cursor(&self) -> bool {
        matches!(
            self.hover,
            Some(
                Hit::Quick
                    | Hit::Title
                    | Hit::RowTitle(_)
                    | Hit::Note
                    | Hit::SearchField
                    | Hit::DialogField
            )
        )
    }
}

fn tag_label(tag: &str) -> String {
    match tag {
        "ondaero-pc" => tr("PC"),
        "ondaero-phone" => tr("Phone"),
        _ => format!("#{tag}"),
    }
}

pub(super) fn sort_name(sort: planner::Sort) -> &'static str {
    match sort {
        planner::Sort::Due => "By due date",
        planner::Sort::Priority => "By priority",
        planner::Sort::Hand => "Own order",
    }
}

/// `hand`: in an order made by hand or by priority, where dates part nothing.
fn grouping_name(by: GroupBy, hand: bool) -> String {
    tr(match by {
        GroupBy::Due if hand => "No groups",
        GroupBy::Due => "By due date",
        GroupBy::Column => "By column",
        GroupBy::Person => "By person",
        GroupBy::Priority => "By priority",
    })
}

/// A list and where it is, by their names.
struct Place {
    id: u32,
    name: String,
    space: String,
    space_name: String,
}

/// What one page was narrowed to.
#[derive(Default)]
struct Sift {
    filter: Filter,
    tag: Option<String>,
    assignee: Option<String>,
    scope: Option<String>,
    more: crate::views::More,
}

impl Sift {
    fn of(view: &planner::SavedView) -> Self {
        Self {
            filter: view.filter,
            tag: view.tag.clone(),
            assignee: view.person.clone(),
            scope: view.scope.clone(),
            more: view.more.clone(),
        }
    }
}

/// One of the choices under Filter.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Narrow {
    State(Filter),
    Hot,
    Priority(Option<u8>),
    Tag(String),
}

/// Among other filters it says what it is of.
fn priority_filter(priority: Option<u8>) -> String {
    match priority {
        Some(_) => tr("Priority: {name}").replace("{name}", &priority_name(priority)),
        None => priority_name(None),
    }
}

fn priority_name(priority: Option<u8>) -> String {
    tr((PRIORITIES.iter().find(|one| one.0 == priority)).map_or("", |one| one.1))
}

/// When what is done was done: "done in the last 7 days".
fn period_words(period: crate::views::Period) -> String {
    use crate::views::Period;
    let (from, to) = match period {
        Period::Today => return tr("done today"),
        Period::Week => return tr("done in the last 7 days"),
        Period::Month => return tr("done in the last 30 days"),
        Period::Range(from, to) => (from, to),
    };
    let end = |words: &str, day: Option<i64>| {
        let day = Day::from_number(day?);
        Some(format!(
            "{} {}",
            tr(words),
            planner::plain_date(day, lang())
        ))
    };
    let ends = [end("from", from), end("to", to)];
    let mut words = vec![tr("done")];
    words.extend(ends.into_iter().flatten());
    words.join(" ")
}

fn filter_name(filter: &Filter) -> String {
    match filter {
        Filter::Everything => tr("Filter"),
        Filter::Open => tr("Not done"),
        Filter::Completed => tr("Completed only"),
        Filter::Overdue => tr("Overdue"),
        Filter::NoDate => tr("No date"),
        Filter::Today => tr("My day"),
    }
}

impl Hit {
    /// The card under an overlay's items: it keeps clicks from the scrim beneath, and is nothing itself.
    const fn not_scrim(self) -> Hit {
        Hit::Column(usize::MAX)
    }
}

struct Fonts {
    /// The parts both halves draw alike.
    nav: nav::Fonts,
    big: Format,
    title: Format,
    head: Format,
    /// A task's title, and a count after a block's name.
    task: Format,
    count: Format,
    body: Format,
    small: Format,
}

/// What draws, and where its targets go.
struct Painter<'a> {
    c: &'a ID2D1DeviceContext5,
    g: &'a Graphics,
    ui: Palette,
    s: f64,
    f: &'a Fonts,
    icons: &'a Icons,
    targets: &'a RefCell<Vec<([f64; 4], Hit)>>,
    clip: Cell<Option<[f64; 4]>>,
    hover: Option<Hit>,
    focus: Option<Hit>,
    pressed: Option<Hit>,
    lang: Lang,
    twelve: bool,
    now: At,
    /// The caret and the other end of what is selected in the words typed (`TasksWindow::text`).
    typing: (usize, usize),
    caret_at: &'a Cell<Option<[f64; 4]>>,
}

impl Painter<'_> {
    /// What draws the parts Settings draws alike.
    fn ink(&self) -> nav::Ink<'_> {
        nav::Ink {
            c: self.c,
            g: self.g,
            icons: self.icons,
            ui: self.ui,
            s: self.s,
            f: &self.f.nav,
        }
    }

    /// The same, drawing on black.
    fn on_island(&self) -> Self {
        Painter {
            ui: self.ui.on_island(),
            clip: self.clip.clone(),
            ..*self
        }
    }

    /// The same, drawing on what lies over the page: its ground is lighter in the dark, and so are lines on it.
    fn on_raised(&self) -> Self {
        let mut ui = self.ui;
        if !high_contrast() {
            ui.line = D2D1_COLOR_F {
                a: 0.32,
                ..ui.muted
            };
            ui.stroke = ui.line;
        }
        Painter {
            ui,
            clip: self.clip.clone(),
            ..*self
        }
    }

    /// How a target is: under the pointer, pressed, with the focus.
    fn state(&self, hit: Hit) -> nav::State {
        nav::State {
            selected: false,
            hover: self.hover == Some(hit),
            pressed: self.pressed == Some(hit) && self.hover == Some(hit),
            focus: self.focus == Some(hit),
        }
    }

    /// Under what is chosen: a breath of the accent; the system's colour round it with high contrast, whose own
    /// highlight is solid and would need its own ink for every word.
    fn chosen(&self, r: [f64; 4], radius: f64) {
        if high_contrast() {
            let o = self.s;
            let inside = [r[0] + o, r[1] + o, r[2] - 2.0 * o, r[3] - 2.0 * o];
            self.stroke_width(inside, (radius - o).max(0.0), self.ui.accent, 2.0 * self.s);
        } else {
            self.fill(r, radius, self.ui.nav_on);
        }
    }

    /// One of a few to choose from, in a dialog.
    fn choice(&self, r: [f64; 4], on: bool) {
        let radius = RADIUS * self.s;
        if on {
            self.chosen(r, radius);
            self.stroke_width(r, radius, self.ui.accent, 1.5 * self.s);
        } else {
            self.stroke(r, radius, self.ui.line);
        }
    }

    /// What a part of the open task lies on: lighter than the black round it, so each part ends where it ends.
    fn sheet_ink(&self) -> D2D1_COLOR_F {
        if high_contrast() {
            self.ui.surface
        } else {
            blocks::sheet()
        }
    }

    fn sheet(&self, r: [f64; 4]) {
        let radius = blocks::SHEET_RADIUS * self.s;
        self.fill(r, radius, self.sheet_ink());
        if high_contrast() {
            self.stroke(r, radius, self.ui.stroke);
        }
    }

    fn fill(&self, r: [f64; 4], radius: f64, ink: D2D1_COLOR_F) {
        let _ = paint::pill(self.c, r[0], r[1], r[2], r[3], radius, ink);
    }

    fn stroke(&self, r: [f64; 4], radius: f64, ink: D2D1_COLOR_F) {
        let _ = paint::outline_pill(self.c, r, radius, ink, self.s);
    }

    fn stroke_width(&self, r: [f64; 4], radius: f64, ink: D2D1_COLOR_F, width: f64) {
        let _ = paint::outline_pill(self.c, r, radius, ink, width);
    }

    fn circle(&self, x: f64, y: f64, r: f64, ink: D2D1_COLOR_F) {
        let _ = paint::circle(self.c, x, y, r, ink);
    }

    fn icon(&self, name: &'static str, x: f64, y: f64, size: f64, ink: D2D1_COLOR_F) {
        self.icons.draw_colored(
            self.c,
            name,
            x,
            y,
            size,
            f64::from(ink.a),
            [f64::from(ink.r), f64::from(ink.g), f64::from(ink.b)],
        );
    }

    fn measure(&self, words: &str, font: &Format) -> f64 {
        Text::new(self.g, words, font, 0.0).map_or(0.0, |t| t.width)
    }

    /// Words from (`x`, `y`), cut short with "…" past `most`; their width.
    fn text(
        &self,
        words: &str,
        font: &Format,
        x: f64,
        y: f64,
        ink: D2D1_COLOR_F,
        most: f64,
    ) -> f64 {
        if most <= 0.0 {
            return 0.0;
        }
        match Text::fitted(self.g, words, font, 0.0, most) {
            Ok(t) => {
                let _ = t.draw(self.c, x, y, ink);
                t.width.min(most)
            }
            Err(_) => 0.0,
        }
    }

    fn text_mid(
        &self,
        words: &str,
        font: &Format,
        x: f64,
        r: [f64; 4],
        ink: D2D1_COLOR_F,
        most: f64,
    ) -> f64 {
        if most <= 0.0 {
            return 0.0;
        }
        match Text::fitted(self.g, words, font, 0.0, most) {
            Ok(t) => {
                let _ = t.draw(self.c, x, r[1] + (r[3] - t.height) / 2.0, ink);
                t.width.min(most)
            }
            Err(_) => 0.0,
        }
    }

    fn text_center(&self, words: &str, font: &Format, r: [f64; 4], ink: D2D1_COLOR_F) {
        if let Ok(t) = Text::fitted(self.g, words, font, 0.0, r[2].max(1.0)) {
            let w = t.width.min(r[2]);
            let _ = t.draw(
                self.c,
                r[0] + (r[2] - w) / 2.0,
                r[1] + (r[3] - t.height) / 2.0,
                ink,
            );
        }
    }

    fn text_right(&self, words: &str, font: &Format, right: f64, r: [f64; 4], ink: D2D1_COLOR_F) {
        if let Ok(t) = Text::new(self.g, words, font, 0.0) {
            let _ = t.draw(self.c, right - t.width, r[1] + (r[3] - t.height) / 2.0, ink);
        }
    }

    /// Words wrapped at `width`; the height used.
    /// Under the words of what could not be read: the button that reads it again, `hit`. How tall it is, with its room.
    fn again(&self, [x, y, width]: [f64; 3], hit: Hit) -> f64 {
        let s = self.s;
        let wide = self.ink().capsule_width(false, &tr("Try again"));
        let button = [x, y, wide.min(width), 32.0 * s];
        self.pill_button(button, "", "Try again", hit, false);
        48.0 * s
    }

    /// As `wrapped`, and said at once by a screen reader: a trouble, or what is waited for.
    fn heeded(
        &self,
        words: &str,
        font: &Format,
        x: f64,
        y: f64,
        width: f64,
        ink: D2D1_COLOR_F,
    ) -> f64 {
        super::spoken::heed(&tr(words));
        self.wrapped(words, font, x, y, width, ink)
    }

    fn wrapped(
        &self,
        words: &str,
        font: &Format,
        x: f64,
        y: f64,
        width: f64,
        ink: D2D1_COLOR_F,
    ) -> f64 {
        match Text::wrapped(self.g, words, font, 0.0, width.max(10.0)) {
            Ok(t) => {
                let _ = t.draw(self.c, x, y, ink);
                t.height
            }
            Err(_) => 0.0,
        }
    }

    /// How tall `words` are, wrapped at `width`.
    fn wrapped_height(&self, words: &str, font: &Format, width: f64) -> f64 {
        Text::wrapped(self.g, words, font, 0.0, width.max(10.0)).map_or(0.0, |t| t.height)
    }

    fn lit(&self, hit: Hit) -> bool {
        self.hover == Some(hit)
    }

    /// The part of `r` that shows; none if it is out of sight.
    fn in_clip(&self, r: [f64; 4]) -> Option<[f64; 4]> {
        Some(match self.clip.get() {
            Some(c) => {
                let (l, t) = (r[0].max(c[0]), r[1].max(c[1]));
                let (rr, b) = (
                    (r[0] + r[2]).min(c[0] + c[2]),
                    (r[1] + r[3]).min(c[1] + c[3]),
                );
                if rr <= l || b <= t {
                    return None;
                }
                [l, t, rr - l, b - t]
            }
            None => r,
        })
    }

    fn hit(&self, r: [f64; 4], hit: Hit) {
        if let Some(r) = self.in_clip(r) {
            super::spoken::mark(self.targets.borrow().len());
            self.targets.borrow_mut().push((r, hit));
        }
    }

    /// A target Tab reaches though nothing shows (a row's ⋯ away from the pointer).
    fn hit_hidden(&self, r: [f64; 4], hit: Hit) {
        self.hit([r[0], r[1], 0.0001, 0.0001], hit);
        let _ = r;
    }

    fn ring_if(&self, hit: Hit, r: [f64; 4], radius: f64) {
        if self.focus == Some(hit) {
            ring(self.c, r, radius, &self.ui, self.s);
        }
    }

    fn clip(&self, r: [f64; 4]) {
        unsafe {
            self.c.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: r[0] as f32,
                    top: r[1] as f32,
                    right: (r[0] + r[2]) as f32,
                    bottom: (r[1] + r[3]) as f32,
                },
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }
        self.clip.set(Some(r));
        super::spoken::within(r);
    }

    fn unclip(&self) {
        unsafe { self.c.PopAxisAlignedClip() };
        self.clip.set(None);
        super::spoken::outside();
    }

    /// A clip inside the one there is; what `clip_back` takes to end it.
    fn clip_within(&self, r: [f64; 4]) -> Option<[f64; 4]> {
        let outer = self.clip.get();
        let inner = self.in_clip(r).unwrap_or([r[0], r[1], 0.0, 0.0]);
        self.clip(inner);
        outer
    }

    fn clip_back(&self, outer: Option<[f64; 4]>) {
        self.unclip();
        self.clip.set(outer);
    }

    /// What is wrong with what was typed, on its line `r` under the field.
    fn wrong(&self, words: &str, r: [f64; 4]) {
        let x = r[0] + 12.0 * self.s;
        let most = r[2] - 24.0 * self.s;
        self.text_mid(words, &self.f.small, x, r, self.ui.danger, most);
    }

    /// A round button with an icon alone.
    fn button_icon(&self, r: [f64; 4], icon: &'static str, hit: Hit) {
        self.round_button(r, icon, 18.0, self.ui.text, hit);
    }

    /// A smaller one, beside words.
    fn button_small(&self, r: [f64; 4], icon: &'static str, hit: Hit) {
        self.round_button(r, icon, 16.0, self.ui.text, hit);
    }

    fn round_button(
        &self,
        r: [f64; 4],
        icon: &'static str,
        size: f64,
        ink: D2D1_COLOR_F,
        hit: Hit,
    ) {
        let d = r[2].min(r[3]);
        let at = [r[0] + (r[2] - d) / 2.0, r[1] + (r[3] - d) / 2.0, d, d];
        self.ink().tint(at, d / 2.0, self.state(hit));
        let inset = (d - size * self.s) / 2.0;
        self.icon(icon, at[0] + inset, at[1] + inset, size * self.s, ink);
        self.hit(r, hit);
        self.ring_if(hit, at, d / 2.0);
    }

    /// A remove control (a subtask, a file, a comment): a bin, red under the pointer.
    fn remove_button(&self, r: [f64; 4], hit: Hit) {
        let lit = self.lit(hit) || self.focus == Some(hit);
        let ink = if lit { self.ui.danger } else { self.ui.muted };
        self.round_button(r, "isle-trash", 16.0, ink, hit);
    }

    /// A value's remove control: its \u{d7}, red under the pointer.
    fn remove_chip(&self, r: [f64; 4], hit: Hit) {
        let lit = self.lit(hit) || self.focus == Some(hit);
        let ink = if lit { self.ui.danger } else { self.ui.muted };
        self.round_button(r, "isle-close-symbolic", 13.0, ink, hit);
    }

    /// A person's circle with their letters.
    fn avatar(&self, name: &str, r: [f64; 4]) {
        let letters = shell_view::initials(name);
        self.ink()
            .person(r, &letters, shell_view::person_color(name));
    }

    /// A capsule button with an icon (or none, "") and words (or none): outlined, tinted while `on`.
    fn pill_button(&self, r: [f64; 4], icon: &'static str, label: &str, hit: Hit, on: bool) {
        let radius = r[3] / 2.0;
        let mut ink = self.ink();
        if on {
            self.chosen(r, radius);
        }
        if matches!(hit, Hit::Delete | Hit::PreviewSpace | Hit::MemberOut) {
            ink.ui.text = self.ui.danger;
        }
        if label.is_empty() {
            let tone = nav::push_box(self.c, r, Push::Plain, self.state(hit), &ink.ui, self.s);
            let size = 16.0 * self.s;
            let (dx, dy) = ((r[2] - size) / 2.0, (r[3] - size) / 2.0);
            self.icon(icon, r[0] + dx, r[1] + dy, size, tone);
            self.ring_if(hit, r, radius);
        } else {
            let icon = (!icon.is_empty()).then_some(icon);
            ink.capsule(r, Push::Plain, icon, label, self.state(hit));
        }
        self.hit(r, hit);
    }

    /// The one thing to do here: a solid capsule.
    fn main_button(&self, r: [f64; 4], icon: &'static str, label: &str, hit: Hit) {
        let icon = (!icon.is_empty()).then_some(icon);
        self.ink()
            .capsule(r, Push::Primary, icon, label, self.state(hit));
        self.hit(r, hit);
    }

    /// What can't be taken back lightly: the whole button red.
    fn grave_button(&self, r: [f64; 4], label: &str, hit: Hit) {
        self.ink()
            .capsule(r, Push::Danger, None, label, self.state(hit));
        self.hit(r, hit);
    }

    fn symbols(&self, r: [f64; 4]) {
        let width = r[2] / SYMBOLS.len() as f64;
        for (i, symbol) in SYMBOLS.iter().enumerate() {
            let cell = [r[0] + width * i as f64, r[1], width, r[3]];
            self.text_center(symbol.trim(), &self.f.body, cell, self.ui.text);
            self.hit(cell, Hit::Symbol(i));
            self.ring_if(Hit::Symbol(i), cell, 6. * self.s);
        }
    }

    /// A text field: its words and a caret while typed in, else its hint.
    fn field(&self, r: [f64; 4], text: &str, hint: &str, active: bool) {
        let s = self.s;
        let ui = self.ui;
        nav::field_box(self.c, r, (active, false, false), &ui, s);
        let x = r[0] + 14.0 * s;
        if text.is_empty() {
            self.text_mid(
                hint,
                &self.f.body,
                x,
                r,
                ui.muted,
                r[2] - (x - r[0]) - 10.0 * s,
            );
            if active {
                let line = [x - 1.0 * s, r[1] + 8.0 * s, 1.5 * s, r[3] - 16.0 * s];
                self.fill(line, 0.0, ui.text);
                self.caret_at.set(Some(line));
            }
        } else if let Ok(t) = Text::new(self.g, &super::ru::own(text), &self.f.body, 0.0) {
            let (caret, anchor) = self.typing_in(text, active);
            // The caret stays in view.
            let most = r[2] - 24.0 * s;
            let at = super::field::point_of(&t, text, caret).0;
            let shift = (at - most).max(0.0);
            let top = r[1] + (r[3] - t.height) / 2.0;
            self.clip_inner([r[0] + 6.0 * s, r[1], r[2] - 12.0 * s, r[3]], || {
                self.selection(&t, text, caret, anchor, x - shift, top);
                let _ = t.draw(self.c, x - shift, top, ui.text);
            });
            if active {
                let cx = x - shift + at + 0.5 * s;
                let line = [cx, r[1] + 8.0 * s, 1.5 * s, r[3] - 16.0 * s];
                self.fill(line, 0.0, ui.text);
                self.caret_at.set(Some(line));
            }
        }
    }

    /// The caret and the other end of what is selected in `text`, the words typed while `active` (at their end
    /// otherwise).
    fn typing_in(&self, text: &str, active: bool) -> (usize, usize) {
        let (caret, anchor) = self.typing;
        let fits = |at: usize| at <= text.len() && text.is_char_boundary(at);
        if active && fits(caret) && fits(anchor) {
            (caret, anchor)
        } else {
            (text.len(), text.len())
        }
    }

    /// What is selected of `words` (laid out as `t`, drawn at `x`, `y`) shaded, as Windows' fields shade it.
    fn selection(&self, t: &Text, words: &str, caret: usize, anchor: usize, x: f64, y: f64) {
        if caret == anchor {
            return;
        }
        let ink = D2D1_COLOR_F {
            a: 0.35,
            ..self.ui.accent
        };
        for b in super::field::parts(t, words, caret.min(anchor)..caret.max(anchor)) {
            let (left, top) = (x + f64::from(b.left), y + f64::from(b.top));
            self.fill(
                [
                    left,
                    top,
                    f64::from(b.width).max(2.0 * self.s),
                    f64::from(b.height),
                ],
                0.0,
                ink,
            );
        }
    }

    fn clip_inner(&self, r: [f64; 4], draw: impl FnOnce()) {
        let before = self.clip.get();
        self.clip(r);
        draw();
        unsafe { self.c.PopAxisAlignedClip() };
        self.clip.set(before);
        super::spoken::outside();
    }
}

/// Where Ondaero's window first opens, before a place kept puts it back (`settings_window::show`): as big as Tasks
/// is made, in the middle of the work area of the display the pointer is on, whole inside it.
pub fn first_place() -> (i32, i32, i32, i32) {
    super::settings_window::first_place_of(SIZE)
}

#[cfg(test)]
mod layout_tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_is_typed_in_a_column_follows_it_as_the_columns_change() {
        let mut board = Board::empty();
        board.take_local(None, true, now().day);
        let list = board.lists[0].id;
        let column = |hub: &str| planner::Column {
            hub: hub.into(),
            name: hub.to_uppercase(),
        };
        // Being typed in the second, as someone puts one before it.
        board.lists[0].columns = vec![column("a"), column("new"), column("b")];
        let at = board.column_by_hub(list, "b");
        assert_eq!(at, Some(2));
        for edit in [Edit::RenameColumn, Edit::QuickColumn] {
            assert_eq!(in_column(edit(1), at), Some(edit(2)));
        }
        // Deleted: its name with it, a new card in the first, where its cards go.
        board.lists[0].columns.pop();
        let at = board.column_by_hub(list, "b");
        assert_eq!(in_column(Edit::RenameColumn(1), at), None);
        assert_eq!(
            in_column(Edit::QuickColumn(1), at),
            Some(Edit::QuickColumn(0))
        );
    }

    /// What draws, and Ondaero's window made but never shown.
    fn hidden() -> (
        Graphics,
        HWND,
        ContainerVisual,
        windows::System::DispatcherQueueController,
    ) {
        use crate::win;
        unsafe {
            let _ = win::RoInitialize(win::RO_INIT_SINGLETHREADED);
            let queue = win::CreateDispatcherQueueController(win::DispatcherQueueOptions {
                dwSize: size_of::<win::DispatcherQueueOptions>() as u32,
                threadType: win::DQTYPE_THREAD_CURRENT,
                apartmentType: win::DQTAT_COM_STA,
            })
            .unwrap();
            let g = Graphics::new(win::Compositor::new().unwrap()).unwrap();
            let hwnd = win::main_window_handle().unwrap();
            let root = g.compositor.CreateContainerVisual().unwrap();
            (g, hwnd, root, queue)
        }
    }

    // A menu opens on what is chosen, is stepped through by keys and letters, stays while several are ticked, and
    // offers only what this person may do.
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn a_menu_offers_what_may_be_done_and_is_found_by_letters() {
        let (g, hwnd, root, _queue) = hidden();
        super::super::ru::choose(crate::settings::Language::Russian);
        let mut w = TasksWindow::new(hwnd, &g, bakery(now().day), &root).unwrap();
        w.size = (1180, 760);
        let of = |w: &TasksWindow, hub: &str| w.board.task_by_hub(hub).unwrap();
        let (menu, own) = (of(&w, "t1"), of(&w, "p1"));
        let names = |w: &TasksWindow| -> Vec<(String, String, bool)> {
            w.pop_items(&w.pop.as_ref().unwrap().kind, lang(), true)
        };
        let words = |w: &TasksWindow| -> Vec<String> {
            names(w)
                .iter()
                .map(|(a, b, _)| format!("{}|{b}", a.trim_start_matches('\u{2060}')))
                .collect()
        };
        w.open_task(menu, None);
        w.activate(Hit::ListButton, false);
        w.draw(&g, false).unwrap();
        assert_eq!(
            words(&w),
            [
                "Личные дела|",
                "Покупки|",
                "Сайт|Пекарня",
                "Рецепты|Пекарня"
            ]
        );
        assert_eq!(w.focus, Some(Hit::Pop(2)), "on the list it is in");
        // «п», then the next one that starts with it; a longer word.
        for (typed, at) in [("п", 1), ("п", 1), ("р", 3)] {
            w.pop_typed = None;
            assert!(w.menu_letter(typed.chars().next().unwrap()));
            assert_eq!(w.focus, Some(Hit::Pop(at)), "{typed}");
        }
        w.pop_typed = None;
        "ли".chars().for_each(|c| assert!(w.menu_letter(c)));
        assert_eq!(w.focus, Some(Hit::Pop(0)));
        w.key(0x23, false, false);
        assert_eq!(w.focus, Some(Hit::Pop(3)));
        w.key(0x24, false, false);
        assert_eq!(w.focus, Some(Hit::Pop(0)));
        w.key(VK_ESCAPE.0, false, false);
        assert_eq!((w.over, w.focus), (None, Some(Hit::ListButton)));
        // Two people are ticked in one go.
        w.activate(Hit::AssignButton, false);
        w.draw(&g, false).unwrap();
        let before = names(&w).iter().filter(|i| i.2).count();
        for i in 0..2 {
            w.activate(Hit::Pop(i), false);
            w.draw(&g, false).unwrap();
            assert_eq!((w.over, w.focus), (Some(Over::Pop), Some(Hit::Pop(i))));
        }
        assert_eq!((before, names(&w).iter().filter(|i| i.2).count()), (1, 1));
        w.close_over(false);
        w.close_side(false);
        // A column steps aside without being dragged.
        let site = w.board.task(menu).unwrap().list;
        w.go(View::List(site));
        w.draw(&g, false).unwrap();
        let offered = |w: &TasksWindow, i| -> Vec<_> {
            let actions = w.column_actions(i);
            actions.iter().map(|a| a.1).collect()
        };
        use ColumnAction::{Delete, Rename, To};
        assert_eq!(offered(&w, 0), [To(1), Rename, Delete]);
        assert_eq!(offered(&w, 2), [To(1), Rename, Delete]);
        w.activate(Hit::ColumnMenu(0), false);
        w.activate(Hit::Pop(0), false);
        assert_eq!((w.over, w.focus), (None, Some(Hit::ColumnMenu(1))));
        let columns = &w.board.list(site).unwrap().columns;
        assert_eq!(columns[1].hub, "c1");
        assert_eq!(w.board.task(menu).unwrap().column, 1);
        // A list this person may only look at takes no task, and its own task's menu changes nothing in it.
        w.board.spaces[1].role = "viewer".into();
        w.open_task(own, None);
        w.activate(Hit::ListButton, false);
        assert_eq!(words(&w), ["Личные дела|", "Покупки|"]);
        w.activate(Hit::Pop(1), false);
        assert_eq!(w.board.task(own).unwrap().list, w.board.lists[1].id);
        w.close_side(false);
        w.activate(Hit::RowMenu(menu), false);
        let offered: Vec<_> = w.row_actions(menu).iter().map(|a| a.1).collect();
        assert_eq!(
            offered,
            [RowAction::Open, RowAction::MyDay, RowAction::Several]
        );
        w.close_over(false);
        // An account's hub: a link to the web, for a viewer too; a priority is for those who may change the task.
        w.board.online = true;
        w.board.team = crate::planner::TeamCapabilities::of(
            &serde_json::json!({"team_capabilities": {"team": true, "account": true}}),
        );
        w.board
            .hub_holders(&serde_json::json!({"task_work": []}), 0);
        let has = |w: &TasksWindow, action| w.row_actions(menu).iter().any(|a| a.1 == action);
        assert!(has(&w, RowAction::Link) && !has(&w, RowAction::Priority));
        w.board.spaces[1].role = "editor".into();
        assert!(has(&w, RowAction::Link) && has(&w, RowAction::Priority));
        let link = w.board.link_of(w.board.task(menu).unwrap()).unwrap();
        assert!(link.starts_with("https://ondaero.com/app/lists/") && link.ends_with("?task=t1"));
        w.row_action(menu, RowAction::Priority);
        assert_eq!(w.focus, Some(Hit::Pop(4)), "no priority yet");
        w.activate(Hit::Pop(1), false);
        assert_eq!(w.board.marks(w.board.task(menu).unwrap()).0, Some(1));
        assert!(!has(&w, RowAction::Hot), "an older hub keeps no hot ones");
        w.board.spaces[1].role = "viewer".into();
        w.open_task(menu, None);
        w.activate(Hit::PinButton, false);
        assert!(!w.board.task(menu).unwrap().pinned && w.toast.is_some());
        super::super::ru::choose(crate::settings::Language::System);
        crate::win::APP.with(|slot| slot.borrow_mut().take());
    }

    // The menu's edge and the open task's: dragged, by the keys, put back by Esc and by two clicks.
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn an_edge_makes_the_menu_and_the_task_wider() {
        use super::super::graphics::pictures;
        let (g, hwnd, root, _queue) = hidden();
        for (shade, dark, scale, wide) in
            [("light", false, 1.0, 1440.0), ("dark", true, 1.5, 1180.0)]
        {
            super::super::ru::choose(crate::settings::Language::Russian);
            pictures::display(Some(scale), false);
            let mut w = TasksWindow::new(hwnd, &g, bakery(now().day), &root).unwrap();
            nav::set_dark(Some(dark));
            w.theme_dark = Some(dark);
            w.size = ((wide * scale) as u32, (760.0 * scale) as u32);
            w.go(View::All);
            let task = w.board.task_by_hub("t1").unwrap();
            w.open_task(task, None);
            w.draw(&g, false).unwrap();
            let s = w.scale();
            let middle = |w: &TasksWindow, hit| {
                let r = w.rect_of(hit);
                assert!(r[2] > 1.0, "{hit:?}");
                ((r[0] + r[2] / 2.0) as i32, (r[1] + r[3] / 2.0) as i32)
            };
            let drag = |w: &mut TasksWindow, hit, by: f64| {
                let (x, y) = middle(w, hit);
                w.pointer(x, y, false);
                assert!(w.column_cursor());
                w.press(x, y);
                w.pointer(x + (by * s) as i32, y, true);
                assert!(w.widening());
                w.draw(&g, false).unwrap();
                (x + (by * s) as i32, y)
            };
            let (menu, side) = (Hit::Edge(Wide::Menu), Hit::Edge(Wide::Task));
            let usual = (w.wide_now(Wide::Menu), w.wide_now(Wide::Task));
            // Esc while it is held: as it was.
            drag(&mut w, menu, 60.0);
            assert!(w.key(VK_ESCAPE.0, false, false) && !w.widening());
            assert_eq!(w.panels(), Panels::default());
            w.draw(&g, false).unwrap();
            let (x, y) = drag(&mut w, menu, 60.0);
            w.release(x, y);
            assert_eq!(w.wide_now(Wide::Menu), usual.0 + 60.0);
            w.draw(&g, false).unwrap();
            let (x, y) = drag(&mut w, side, -40.0);
            w.release(x, y);
            assert!((w.wide_now(Wide::Task) - usual.1 - 40.0).abs() <= 1.0);
            w.draw(&g, false).unwrap();
            // Far past its least and most, each stops there, and the page keeps its room.
            for (hit, edge, by) in [
                (menu, Wide::Menu, -900.0),
                (menu, Wide::Menu, 900.0),
                (side, Wide::Task, 900.0),
                (side, Wide::Task, -900.0),
            ] {
                let (x, y) = drag(&mut w, hit, by);
                w.release(x, y);
                w.draw(&g, false).unwrap();
                let (left, right) = w.middle();
                assert!(right - left >= (LEAST_MIDDLE - 1.0) * s, "{edge:?} {by}");
                if let Some(dir) = std::env::var_os("ONDAERO_PICTURES") {
                    let most = (by > 0.0) == (edge == Wide::Menu);
                    let end = if most { "most" } else { "least" };
                    let percent = scale * 100.0;
                    let name = format!("edge-{edge:?}-{end}-{shade}-{percent}.bmp");
                    w.hover = Some(hit);
                    w.rested = true;
                    pictures::next(std::path::Path::new(&dir).join(name), w.size);
                    w.draw(&g, false).unwrap();
                }
            }
            assert!(w.panels().menu > 208 && w.panels().task >= 360);
            // By the keys; they go no further than the window lets them.
            w.focus = Some(menu);
            let before = w.wide_now(Wide::Menu);
            assert!(w.key(VK_LEFT.0, false, false));
            assert_eq!(w.wide_now(Wide::Menu), before - 16.0);
            w.key(0x24, false, false);
            assert_eq!(w.panels().menu, Panels::MENU.0);
            // Two clicks: the usual one.
            w.draw(&g, false).unwrap();
            for hit in [menu, side] {
                let (x, y) = middle(&w, hit);
                for _ in 0..2 {
                    w.press(x, y);
                    w.release(x, y);
                }
                w.draw(&g, false).unwrap();
            }
            assert_eq!(w.panels(), Panels::default());
            // Folded, or in a narrow window, there is no edge to take.
            w.set_panels(Panels {
                folded: true,
                menu: 300,
                task: 0,
            });
            w.close_side(false);
            w.draw(&g, false).unwrap();
            assert!(
                !w.targets
                    .borrow()
                    .iter()
                    .any(|(_, h)| matches!(h, Hit::Edge(_)))
            );
            assert!(w.panels().folded);
            w.size.0 = (620.0 * scale) as u32;
            w.open_task(task, None);
            w.draw(&g, false).unwrap();
            assert!(
                !w.targets
                    .borrow()
                    .iter()
                    .any(|(_, h)| matches!(h, Hit::Edge(_)))
            );
        }
        pictures::display(None, false);
        crate::win::APP.with(|slot| slot.borrow_mut().take());
    }

    // The whole app: a link handed over by a second start before the hub is there and after, a task given and a
    // comment, each a press away from its task; gone or another's, it is said.
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn a_link_and_an_alert_open_their_task() {
        use crate::win::pages::Action;
        use crate::win::{App, Mode, hand_task, with_app};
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
        let island = with_app(|app| app.island.hwnd).unwrap();
        let open = |app: &App| {
            let window = app.tasks_window.as_ref().unwrap();
            let Side::Task(id) = window.side else {
                return None;
            };
            window.board.task(id).map(|t| t.hub.clone())
        };
        let hello = json!({"t": "welcome", "me": {"person_id": "p1", "name": "Den"},
            "spaces": [{"id": "s1", "name": "Office", "role": "owner"}],
            "members": [{"space_id": "s1", "person_id": "p1", "name": "Den", "role": "owner"}],
            "lists": [{"id": "l1", "space_id": "s1", "name": "Tasks", "default": true}],
            "tasks": [{"id": "t1", "title": "Report", "done": false, "list_id": "l1", "assignee_ids": ["p1"], "updated_ms": 5},
                      {"id": "t2", "title": "Milk", "done": false, "list_id": "l1", "updated_ms": 5}]});
        // Nothing but the tasks window is open, and the hub is not there yet.
        hand_task(island, "t1");
        with_app(|app| {
            assert!(app.shell.as_ref().is_some_and(|s| s.mode == Mode::Tasks));
            assert_eq!(app.planner_mut().wanted_task.as_deref(), Some("t1"));
            assert!(open(app).is_none());
            app.tasks_heard(&hello);
            assert_eq!(open(app).as_deref(), Some("t1"));
            assert!(app.planner_mut().wanted_task.is_none());
        });
        // What is no id, and a task that is not there.
        hand_task(island, "../x");
        with_app(|app| assert_eq!(open(app).as_deref(), Some("t1")));
        hand_task(island, "gone");
        with_app(|app| {
            let window = app.tasks_window.as_mut().unwrap();
            assert!(window.toast.as_deref().unwrap().contains("удалена"));
            assert!(window.board.wanted_task.is_none());
            window.toast = None;
            window.close_side(false);
            // A task given and a comment: told on the island (the window may be in front: its task is not open).
            let given = json!({"t": "event", "kind": "note", "from": "hub", "data": {"code": "assigned",
                "args": {"task_id": "t2", "title": "Milk", "by": "Anna"}}});
            let said = json!({"t": "comment", "op": "put", "comment": {"id": "c1", "task_id": "t1", "text": "Готово?",
                "by": "p2", "by_name": "Anna", "created_ms": 9, "updated_ms": 9}});
            for (message, key, task) in [
                (&given, "task-assigned", "t2"),
                (&said, "task-comment", "t1"),
            ] {
                app.tasks_heard(message);
                // A full-screen program or Windows' quiet hours on this computer hold it back: put there by hand.
                let held = app.quiet() || app.island.hidden;
                if held {
                    let words = ("Milk".to_owned(), "Anna".to_owned());
                    app.island.alerts.shown =
                        Some(crate::win::tasks_hub::task_alert(key, task.into(), words));
                }
                let alert = app.island.alerts.shown.as_ref().unwrap();
                assert_eq!((alert.key, alert.id.as_str()), (key, task));
                app.act(Action::OpenAlert);
                app.island.alerts.shown = None;
                assert_eq!(open(app).as_deref(), Some(task), "{key}");
                app.tasks_window.as_mut().unwrap().close_side(false);
            }
            assert_eq!(app.planner_mut().feed.len(), 2);
            // The same comment again is no news.
            app.tasks_heard(&said);
            assert_eq!(app.planner_mut().feed.len(), 2);
            app.finish();
        });
        // What Windows still has to say to its windows.
        crate::win::shelf::tests::run_for(600);
    }

    // The whole app, by Windows' own messages: Back and Forward by the keys and the mouse, also from Settings; the
    // menu's width and its folding in the settings' file, and in the window opened again.
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn what_was_moved_is_there_when_the_window_opens_again() {
        use crate::win::Mode;
        use crate::win::{App, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, with_app};
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{WM_SYSKEYDOWN, WM_XBUTTONUP};
        let home = std::path::PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap());
        let dir = crate::win::paths::roaming();
        assert!(dir.starts_with(&home));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        std::fs::write(
            &file,
            r#"{"language": "russian", "check_updates": false, "voice_assistant": false, "clipboard_history": false}"#,
        )
        .unwrap();
        unsafe {
            crate::win::RoInitialize(crate::win::RO_INIT_SINGLETHREADED).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let app = crate::win::start().unwrap();
            crate::win::APP.with(|slot| *slot.borrow_mut() = Some(app));
        }
        with_app(|app| {
            app.open_tasks();
            let send = |app: &mut App, message, wide: usize, (x, y): (i32, i32)| {
                let at = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
                let (_, asked) = app.main_message(message, WPARAM(wide), at);
                asked
            };
            let view = |app: &App| app.tasks_window.as_ref().unwrap().view;
            app.tasks_window.as_mut().unwrap().go(View::MyDay);
            app.tasks_window.as_mut().unwrap().go(View::Calendar);
            send(app, WM_SYSKEYDOWN, 0x25, (0, 0));
            assert_eq!(view(app), View::MyDay);
            send(app, WM_SYSKEYDOWN, 0x27, (0, 0));
            assert_eq!(view(app), View::Calendar);
            send(app, WM_XBUTTONUP, 1 << 16, (0, 0));
            assert_eq!(view(app), View::MyDay);
            send(app, WM_XBUTTONUP, 2 << 16, (0, 0));
            assert_eq!(view(app), View::Calendar);
            app.show_mode(Mode::Settings);
            let asked = send(app, WM_XBUTTONUP, 1 << 16, (0, 0));
            assert!(matches!(
                asked,
                Some(crate::win::settings_window::Asked::Tasks)
            ));
            app.show_mode(Mode::Tasks);
            assert_eq!(view(app), View::Calendar);
            // The menu's edge, dragged by 40.
            let hit = Hit::Edge(Wide::Menu);
            let r = app.tasks_window.as_ref().unwrap().rect_of(hit);
            assert!(r[2] > 1.0);
            let s = app.tasks_window.as_ref().unwrap().scale();
            let (x, y) = ((r[0] + r[2] / 2.0) as i32, (r[1] + r[3] / 2.0) as i32);
            let to = x + (40.0 * s) as i32;
            send(app, WM_MOUSEMOVE, 0, (x, y));
            send(app, WM_LBUTTONDOWN, 1, (x, y));
            send(app, WM_MOUSEMOVE, 1, (to, y));
            assert_eq!(app.settings.window_panels, Panels::default());
            send(app, WM_LBUTTONUP, 0, (to, y));
            let menu = app.settings.window_panels.menu;
            assert!(menu.abs_diff(248) <= 1, "{menu}");
            send(app, WM_KEYDOWN, 0x27, (0, 0));
            assert!(app.settings.window_panels.menu > menu);
            app.flush();
            let kept = crate::settings::Settings::load(&file).0.window_panels;
            assert_eq!(kept, app.settings.window_panels);
            // Folded by its button, and so after the window is closed.
            let r = app.tasks_window.as_ref().unwrap().rect_of(Hit::Collapse);
            let at = ((r[0] + r[2] / 2.0) as i32, (r[1] + r[3] / 2.0) as i32);
            send(app, WM_LBUTTONDOWN, 1, at);
            send(app, WM_LBUTTONUP, 0, at);
            app.close_main();
            assert!(app.tasks_window.is_none());
            app.open_tasks();
            let now = app.tasks_window.as_ref().unwrap().panels();
            assert!(now.folded && now.menu == kept.menu);
            app.flush();
            assert!(
                crate::settings::Settings::load(&file)
                    .0
                    .window_panels
                    .folded
            );
            // A task typed and not added is in its field when the app runs again.
            let drafts = |app: &App| {
                let dir = app.settings_path.parent().unwrap().to_path_buf();
                crate::drafts::load(&dir).unwrap().unwrap_or_default().words
            };
            let window = app.tasks_window.as_mut().unwrap();
            window.go(View::All);
            window.start_edit(Edit::Quick, "Не дописано".into());
            app.finish();
            let kept = drafts(app);
            assert!(
                kept.iter().any(|words| words.text == "Не дописано"),
                "{kept:?}"
            );
        })
        .unwrap();
        // What Windows still has to say to its windows.
        crate::win::shelf::tests::run_for(600);
    }

    // Back and Forward: the pages as they were left, "Assigned to me" apart from All tasks, a deleted list passed over.
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn back_comes_to_the_page_as_it_was_left() {
        let (g, hwnd, root, _queue) = hidden();
        let mut w = TasksWindow::new(hwnd, &g, bakery(now().day), &root).unwrap();
        w.size = (900, 420);
        let step = |w: &mut TasksWindow, ahead| {
            w.travel(ahead, true);
            w.draw(&g, false).unwrap();
            w.settle_sight();
        };
        w.go(View::All);
        w.draw(&g, false).unwrap();
        w.scroll = 60.0_f64.min(w.most_scroll.get());
        let left = w.scroll;
        assert!(left > 0.0);
        w.activate(Hit::Mine, false);
        assert!(w.mine() && w.scroll == 0.0);
        let list = w.board.lists[0].id;
        let gone = w.board.lists[1].id;
        w.go(View::List(gone));
        w.go(View::List(list));
        w.go(View::List(list));
        // The list between them is gone, and with it its page.
        w.board.lists.retain(|l| l.id != gone);
        step(&mut w, false);
        assert!(w.mine());
        assert_eq!(w.focus, Some(Hit::Mine));
        step(&mut w, false);
        assert_eq!((w.page(), w.scroll), ((View::All, false), left));
        step(&mut w, true);
        assert!(w.mine());
        step(&mut w, true);
        assert_eq!(w.page(), (View::List(list), false));
        step(&mut w, true);
        assert_eq!(w.page(), (View::List(list), false));
        // An open task closes first; a page chosen anew leaves nothing ahead.
        let task = w.board.tasks.iter().find(|t| t.list == list).unwrap().id;
        w.open_task(task, None);
        step(&mut w, false);
        assert!(!w.side_open() && w.page() == (View::List(list), false));
        step(&mut w, false);
        assert!(w.mine());
        w.go(View::Calendar);
        step(&mut w, true);
        assert_eq!(w.view, View::Calendar);
        // A dialog with words in it stays.
        w.activate(Hit::CalAdd, true);
        "Торт".chars().for_each(|c| w.typed(c));
        step(&mut w, false);
        assert!(w.over.is_some() && w.text == "Торт" && w.view == View::Calendar);
        // A page shorter than it was is not left past its end.
        w.close_over(false);
        w.go(View::All);
        w.draw(&g, false).unwrap();
        w.scroll = 9000.0;
        assert!(w.settle_sight());
        assert_eq!(w.scroll, w.most_scroll.get());
        crate::win::APP.with(|slot| slot.borrow_mut().take());
    }

    // A month's page: its days by the mouse and the arrows, a step to the next month, a new task on the day chosen.
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn the_calendar_shows_a_month() {
        let (g, hwnd, root, _queue) = hidden();
        let today = now().day;
        let mut w = TasksWindow::new(hwnd, &g, bakery(today), &root).unwrap();
        w.size = (1280, 800);
        w.go(View::Calendar);
        w.draw(&g, false).unwrap();
        w.activate(Hit::CalPeriod(MONTH), false);
        w.draw(&g, false).unwrap();
        assert!(w.month_has(today) && w.agenda_day(today) == today);
        assert_eq!(w.agenda_days().len(), 42);
        // From one day to the next one over the month's end: the page turns with it.
        let last = w.cal_month().add(31);
        let last = Day { day: 1, ..last }.add(-1);
        w.activate(Hit::CalDay(last.number()), false);
        w.key(VK_RIGHT.0, false, false);
        w.draw(&g, false).unwrap();
        let first = last.add(1);
        assert_eq!((w.cal_month(), w.agenda_day(today)), (first, first));
        w.activate(Hit::CalStep(true), false);
        let next = first.add(31);
        assert_eq!(
            (next.month, next.year),
            (w.cal_month().month, w.cal_month().year)
        );
        assert_eq!(w.agenda_day(today), w.cal_month());
        // What is added goes on the day chosen.
        w.activate(Hit::CalAdd, false);
        "Торт".chars().for_each(|c| w.typed(c));
        w.activate(Hit::DialogYes, false);
        let made = w.board.tasks.iter().find(|t| t.title == "Торт").unwrap();
        assert_eq!(
            made.due,
            Some(Due {
                day: w.cal_month(),
                minute: None
            })
        );
        w.close_side(false);
        // The week around the day that was looked at, and back to today.
        let day = w.cal_month();
        w.activate(Hit::CalPeriod(7), false);
        assert!(w.cal_start <= day && day < w.cal_start.add(7));
        w.activate(Hit::CalPeriod(MONTH), false);
        w.activate(Hit::CalToday, false);
        assert!(w.month_has(today) && w.agenda_day(today) == today);
        // Every month starts on its page's first week.
        for n in 0..24 {
            w.activate(Hit::CalStep(true), false);
            let first = w.cal_month();
            assert!(w.cal_start <= first && first < w.cal_start.add(7), "{n}");
        }
        for _ in 0..24 {
            w.activate(Hit::CalStep(false), false);
        }
        assert!(w.month_has(today));
        // Another computer's number of days is not taken.
        w.set_period(5);
        assert_eq!(w.period(), MONTH);
        crate::win::APP.with(|slot| slot.borrow_mut().take());
    }

    // A window over the page keeps what is typed in it through Tab and a stray click, and gives the focus back.
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn a_dialog_keeps_what_is_typed_and_gives_the_focus_back() {
        let (g, hwnd, root, _queue) = hidden();
        let mut w = TasksWindow::new(hwnd, &g, bakery(now().day), &root).unwrap();
        w.size = (1180, 760);
        w.go(View::Calendar);
        w.draw(&g, false).unwrap();
        let tab = |w: &mut TasksWindow, shift| {
            w.key(VK_TAB.0, shift, false);
            w.draw(&g, false).unwrap();
        };
        let open = |w: &mut TasksWindow| {
            w.focus = Some(Hit::CalAdd);
            w.activate(Hit::CalAdd, true);
            w.draw(&g, false).unwrap();
            assert_eq!(w.focus, Some(Hit::DialogField));
        };
        open(&mut w);
        "Испечь".chars().for_each(|c| w.typed(c));
        tab(&mut w, false);
        assert_eq!((w.focus, w.text.as_str()), (Some(Hit::DialogNo), "Испечь"));
        // Back in the field, more is typed.
        tab(&mut w, true);
        assert!(w.focus == Some(Hit::DialogField) && w.typing());
        w.key(0x23, false, false);
        " торт".chars().for_each(|c| w.typed(c));
        // A click beside it.
        w.press(5, 400);
        w.release(5, 400);
        w.draw(&g, false).unwrap();
        assert_eq!(
            (w.over, w.focus),
            (Some(Over::Dialog), Some(Hit::DialogField))
        );
        // Round and round, it never leaves the dialog.
        for _ in 0..7 {
            tab(&mut w, false);
            assert!(matches!(
                w.focus,
                Some(Hit::DialogField | Hit::DialogNo | Hit::DialogYes)
            ));
        }
        while w.focus != Some(Hit::DialogYes) {
            tab(&mut w, false);
        }
        w.key(VK_RETURN.0, false, false);
        assert!(w.over.is_none() && w.board.tasks.iter().any(|t| t.title == "Испечь торт"));
        w.close_side(false);
        // Nothing typed: a click beside it closes it, as Esc does; either way the focus is where it was.
        open(&mut w);
        w.press(5, 400);
        w.release(5, 400);
        assert_eq!((w.over, w.focus), (None, Some(Hit::CalAdd)));
        open(&mut w);
        "Черновик".chars().for_each(|c| w.typed(c));
        w.key(VK_ESCAPE.0, false, false);
        assert_eq!((w.over, w.focus), (None, Some(Hit::CalAdd)));
        open(&mut w);
        assert_eq!(w.text, "");
        w.key(VK_ESCAPE.0, false, false);
        // A question from a menu: back to what the menu was of.
        let site = w.board.task_by_hub("t1").unwrap();
        let site = w.board.task(site).unwrap().list;
        w.go(View::List(site));
        w.draw(&g, false).unwrap();
        w.activate(Hit::ColumnMenu(1), false);
        let last = w.column_actions(1).len() - 1;
        w.activate(Hit::Pop(last), false);
        assert_eq!((w.over, w.focus), (Some(Over::Dialog), Some(Hit::DialogNo)));
        w.key(VK_RETURN.0, false, false);
        assert_eq!((w.over, w.focus), (None, Some(Hit::ColumnMenu(1))));
        // What is looked for stays while the results are gone through.
        w.activate(Hit::Search, true);
        "меню".chars().for_each(|c| w.typed(c));
        w.draw(&g, false).unwrap();
        // Over a list, where to look comes first; Down goes past it.
        for here in [false, true] {
            tab(&mut w, false);
            assert_eq!(w.focus, Some(Hit::SearchHere(here)));
            w.draw(&g, false).unwrap();
        }
        tab(&mut w, false);
        assert!(matches!(w.focus, Some(Hit::Found(_) | Hit::FoundList(_))) && w.text == "меню");
        w.key(VK_ESCAPE.0, false, false);
        assert_eq!((w.focus, w.text.as_str()), (Some(Hit::Search), ""));
        // The chat's cross closes the chat, and the task under it stays.
        let task = w.board.task_by_hub("t1").unwrap();
        w.open_task(task, None);
        w.activate(Hit::HubChat, false);
        "Привет".chars().for_each(|c| w.typed(c));
        w.draw(&g, false).unwrap();
        w.activate(Hit::Scrim, false);
        assert_eq!((w.over, w.text.as_str()), (Some(Over::HubChat), "Привет"));
        w.activate(Hit::Close, false);
        assert_eq!((w.over, w.side), (None, Side::Task(task)));
        crate::win::APP.with(|slot| slot.borrow_mut().take());
    }

    /// The hub's answer that one invitation to the bakery waits.
    fn mailed_to(w: &mut TasksWindow, email: &str) {
        let asked = w.board.outbox.last().unwrap();
        assert_eq!(
            (&asked["op"], &asked["space_id"]),
            (&"invites_mailed".into(), &"s".into())
        );
        let one = serde_json::json!({"email": email, "role": "viewer", "list_id": null, "list_name": null,
            "expires_ms": 1_799_000_000_000_i64});
        let answer = serde_json::json!({"t": "team_result", "op": "invites_mailed", "ok": true,
            "request_id": asked["request_id"], "result": [one]});
        w.team_result(&answer);
    }

    // The owner changes what somebody may do, hands on their work and takes them out, and takes an invitation back;
    // nobody else can. Escape goes a step back.
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn a_view_keeps_what_the_filter_showed() {
        let (g, hwnd, root, _queue) = hidden();
        let mut w = TasksWindow::new(hwnd, &g, bakery(now().day), &root).unwrap();
        w.size = (1180, 760);
        // Nothing chosen yet: said what to do, no empty view made.
        w.go(View::MyDay);
        w.activate(Hit::CreateView, true);
        assert!(w.view == View::All && w.over.is_none() && w.toast.take().is_some());
        let own = w
            .board
            .lists
            .iter()
            .find(|l| l.kind == Kind::Personal && w.board.in_all(l.id))
            .unwrap()
            .id;
        let site = w.board.lists.iter().find(|l| l.hub == "b").unwrap().id;
        let (a, b) = (
            w.board.add("Мука", site, 0, None, false).unwrap(),
            w.board.add("Сахар", own, 0, None, false).unwrap(),
        );
        for id in [a, b] {
            w.board.task_mut(id).unwrap().tags = vec!["склад".into()];
        }
        w.activate(Hit::Scope(2), true);
        w.tag = Some("склад".into());
        w.draw(&g, false).unwrap();
        assert!(w.focusable().contains(&Hit::CreateView));
        w.activate(Hit::CreateView, true);
        w.draw(&g, false).unwrap();
        assert!(w.text.contains("#склад"), "{}", w.text);
        w.text = "  ".into();
        w.dialog_yes();
        assert!(w.error.is_some() && w.saved.is_empty());
        w.text = "Склад пекарни".into();
        w.dialog_yes();
        let View::Custom(id) = w.view else { panic!() };
        let seen = |w: &TasksWindow, id: u32| {
            w.draw(&g, false).unwrap();
            let tasks = w.board.tasks_for_filter(w.view, now().day, &w.filter);
            let mut tasks = tasks.into_iter().filter(|t| w.visible_task(t, now().day));
            tasks.any(|t| t.id == id)
        };
        assert!(seen(&w, a) && !seen(&w, b));
        assert_eq!(super::super::ru::bare(&w.view_name()), "Склад пекарни");
        // All tasks is whole again, and the view stays as saved.
        w.go(View::All);
        assert!(!w.filtered() && w.scope.is_none() && seen(&w, b));
        w.go(View::Custom(id));
        assert!(seen(&w, a) && !seen(&w, b));
        // What is added there has its tag.
        w.draw(&g, false).unwrap();
        assert!(w.focusable().contains(&Hit::Destination(site)));
        w.activate(Hit::Destination(site), true);
        w.start_edit(Edit::Quick, "Дрожжи".into());
        w.commit();
        assert!(w.error.is_none(), "{:?}", w.error);
        let new = w.board.tasks.iter().find(|t| t.title == "Дрожжи").unwrap();
        assert_eq!((new.list, &new.tags), (site, &vec!["склад".to_owned()]));
        // It lives through a restart in the settings' file, and is not another person's.
        let file = serde_json::to_string(&w.saved).unwrap();
        assert_eq!(
            serde_json::from_str::<Vec<planner::SavedView>>(&file).unwrap(),
            w.saved
        );
        w.saved[0].who = "somebody".into();
        assert!(w.saved_view(id).is_none());
        w.saved[0].who = w.board.me.0.clone();
        // Another name, then gone; the tasks stay.
        w.ask_view(Some(id));
        w.text = "Склад".into();
        w.dialog_yes();
        assert_eq!(
            (w.saved.len(), super::super::ru::bare(&w.view_name())),
            (1, "Склад".to_owned())
        );
        let at = w
            .page_actions()
            .iter()
            .position(|one| one.0 == "Delete view");
        w.activate(Hit::Gear, true);
        w.activate(Hit::Pop(at.unwrap()), true);
        assert!(w.saved.is_empty() && w.view == View::All && w.board.task(a).is_some());
        // One kept by the site: by priority and person, and what was done in a week.
        let today = now().day;
        let week = Some(crate::views::Period::Week);
        w.views_came(vec![planner::SavedView {
            id: 7,
            who: w.board.me.0.clone(),
            name: "Срочное".into(),
            person: Some(w.board.me.0.clone()),
            more: crate::views::More {
                priority: Some(Some(0)),
                period: week,
                device: None,
                hot: false,
            },
            hub: "h".into(),
            ..Default::default()
        }]);
        w.go(View::Custom(7));
        assert!(!seen(&w, a));
        let hub = w.board.task(a).unwrap().hub.clone();
        w.board.mark_priority(&hub, Some(0));
        assert!(!seen(&w, a));
        w.board.task_mut(a).unwrap().assignees = vec![w.board.me.0.clone()];
        assert!(seen(&w, a) && !seen(&w, b));
        let words = w.choice_words(&w.choice());
        for part in ["Приоритет: Срочный", "Назначено мне", "выполнено за 7 дней"]
        {
            assert!(words.contains(part), "{words}");
        }
        // Done long ago it is not of this week.
        w.more.priority = None;
        w.board.task_mut(a).unwrap().done = true;
        w.board.task_mut(a).unwrap().done_at_ms = Some(0);
        assert!(!w.visible_task(w.board.task(a).unwrap(), today));
        // Narrowed elsewhere while it is in sight; then deleted there.
        w.views_came(vec![planner::SavedView {
            person: None,
            more: Default::default(),
            tag: Some("склад".into()),
            ..w.saved[0].clone()
        }]);
        assert!(seen(&w, b) && w.more == Default::default());
        w.views_came(Vec::new());
        assert!(w.view == View::All && !w.filtered() && w.toast.is_some());
        crate::win::APP.with(|slot| slot.borrow_mut().take());
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn a_page_that_is_no_more_says_why() {
        use serde_json::json;
        let (g, hwnd, root, _queue) = hidden();
        let open = || {
            let mut w = TasksWindow::new(hwnd, &g, bakery(now().day), &root).unwrap();
            w.size = (1180, 760);
            let list = w.board.lists.iter().find(|l| l.hub == "b").unwrap().id;
            w.go(View::List(list));
            let task = w.board.tasks.iter().find(|t| t.list == list).unwrap().id;
            w.open_task(task, None);
            w.draw(&g, false).unwrap();
            w
        };
        // Only a viewer from now on, with a menu and a field open: nothing more is taken.
        let mut w = open();
        let Side::Task(task) = w.side else { panic!() };
        w.activate(Hit::Title, true);
        w.board.hub_member(
            &json!({"space_id": "s", "person_id": "anna", "name": "Анна", "role": "viewer"}),
        );
        w.lists_heard(None);
        w.draw(&g, false).unwrap();
        assert!(w.toast.is_none() && w.side == Side::Task(task));
        let before = w.board.task(task).cloned();
        for c in "нет".chars() {
            w.typed(c);
        }
        w.finish_edit(true);
        assert_eq!(w.board.task(task).cloned(), before);
        let shown = w.focusable();
        assert!(!shown.contains(&Hit::Quick) && !shown.contains(&Hit::Delete));
        // Taken out of the space while a task of it is open.
        w.board.hub_member_gone("s", "anna");
        w.lists_heard(None);
        w.draw(&g, false).unwrap();
        assert_eq!((w.view, w.side), (View::MyDay, Side::Nothing));
        let said = w.toast.take().unwrap();
        assert!(said.contains("Пекарня"), "{said}");
        w.lists_heard(None);
        assert!(w.toast.is_none(), "said once");
        // Somebody deleted the list alone.
        let mut w = open();
        w.board.hub_list_gone("b");
        w.lists_heard(None);
        let said = w.toast.take().unwrap();
        assert!(said.contains("Сайт"), "{said}");
        // This person's own leaving is not explained to them.
        let mut w = open();
        w.leaving = Some("s".into());
        w.board.hub_member_gone("s", "anna");
        w.lists_heard(None);
        assert!(w.view == View::MyDay && w.toast.is_none());
        crate::win::APP.with(|slot| slot.borrow_mut().take());
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn the_people_of_a_space_are_managed_by_its_owner() {
        use serde_json::json;
        let (g, hwnd, root, _queue) = hidden();
        let mut w = TasksWindow::new(hwnd, &g, bakery(now().day), &root).unwrap();
        w.size = (1180, 760);
        let list = w.board.lists.iter().find(|l| l.hub == "b").unwrap().id;
        let answered = |w: &mut TasksWindow, ok: bool| {
            let (id, op, _) = w.team_request.clone().unwrap();
            let answer =
                json!({"t": "team_result", "op": op, "ok": ok, "request_id": id, "result": {}});
            w.team_result(&answer);
            w.toast.clone().unwrap()
        };
        w.board.email_invites = true;
        w.open_team(list, false, false);
        mailed_to(&mut w, "new@bakery.example");
        w.draw(&g, false).unwrap();
        let shown = w.focusable();
        // The owner's own line opens nothing.
        assert!(!shown.contains(&Hit::TeamLine(0)));
        assert!(shown.contains(&Hit::TeamLine(1)) && shown.contains(&Hit::TeamLine(2)));
        w.activate(Hit::TeamLine(1), true);
        w.draw(&g, false).unwrap();
        assert!(w.focusable().contains(&Hit::MemberOut));
        let before = w.board.outbox.len();
        w.activate(Hit::MemberRole(false), true);
        assert_eq!(w.board.outbox.len(), before, "nothing to change");
        w.activate(Hit::MemberRole(true), true);
        let asked = w.board.outbox.last().unwrap();
        assert_eq!(
            [
                &asked["op"],
                &asked["space_id"],
                &asked["person_id"],
                &asked["role"]
            ],
            ["member_role", "s", "olga", "viewer"]
        );
        assert!(answered(&mut w, true).contains("Ольга Ким"));
        // Asked about first; one step back with Escape, then another.
        w.activate(Hit::MemberOut, true);
        assert_eq!(
            w.focus,
            Some(Hit::MemberStay),
            "Enter does not take them out"
        );
        w.key(VK_ESCAPE.0, false, false);
        assert!(w.team_open.is_some() && !w.team_out);
        let before = w.board.outbox.len();
        w.activate(Hit::MemberOutYes, true);
        assert_eq!(w.board.outbox.len(), before, "not before it is asked");
        // An older hub hands nothing on, and is not asked to.
        w.activate(Hit::MemberOut, true);
        w.draw(&g, false).unwrap();
        assert!(!w.focusable().contains(&Hit::NextHands(0)));
        w.board.team.as_mut().unwrap().space_journal = true;
        w.draw(&g, false).unwrap();
        assert!(w.focusable().contains(&Hit::NextHands(1)));
        w.activate(Hit::NextHands(1), true);
        w.activate(Hit::MemberOutYes, true);
        let asked = w.board.outbox.last().unwrap();
        assert_eq!(
            [&asked["op"], &asked["person_id"], &asked["hand_to"]],
            ["member_remove", "olga", "anna"]
        );
        let refused = answered(&mut w, false);
        assert_eq!(
            refused,
            tr("Nothing has changed: the hub refused. Try again.")
        );
        // The invitation.
        assert!(w.over.is_some() && w.team_open.is_none());
        w.activate(Hit::TeamLine(2), true);
        w.draw(&g, false).unwrap();
        w.activate(Hit::MemberOut, true);
        let asked = w.board.outbox.last().unwrap();
        assert_eq!(asked["op"], "invite_email_revoke");
        assert_eq!(asked["email"], "new@bakery.example");
        assert!(asked.get("list_id").is_none());
        assert!(answered(&mut w, true).contains("new@bakery.example"));
        assert_eq!(w.board.outbox.last().unwrap()["op"], "invites_mailed");
        // On the board's own list, whoever is of the team is changed with the team.
        w.close_over(true);
        w.open_team(list, true, false);
        w.draw(&g, false).unwrap();
        assert!(!w.focusable().contains(&Hit::TeamLine(1)));
        w.close_over(true);
        // Nobody else may, nor asks who was invited.
        w.board.spaces[1].role = "editor".into();
        let before = w.board.outbox.len();
        w.open_team(list, false, false);
        w.activate(Hit::TeamLine(1), true);
        w.draw(&g, false).unwrap();
        assert!(w.team_open.is_none() && w.board.outbox.len() == before);
        crate::win::APP.with(|slot| slot.borrow_mut().take());
    }

    /// Made-up tasks of a bakery, as its hub says them.
    fn bakery(today: Day) -> Board {
        use serde_json::json;
        let day = |n: i64| today.add(n).key();
        let task = |id: &str,
                    list: &str,
                    title: &str,
                    column: &str,
                    due: Option<String>,
                    n: i64| {
            json!({"id": id, "list_id": list, "title": title, "column_id": column, "due_date": due,
                    "created_ms": n, "updated_ms": n, "rank": null, "subtasks": []})
        };
        let mut menu = task(
            "t1",
            "b",
            "Обновить меню на сайте и сверить зимние цены с кухней до открытия новой витрины на Садовой",
            "c1",
            Some(day(1)),
            1,
        );
        menu["note"] =
            json!("Новые цены взять у кухни.\n\nФото десертов уже готовы, осталось подписать.");
        menu["subtasks"] = json!([{"id": "s1", "title": "Собрать цены", "done": true},
            {"id": "s2", "title": "Подписать фото", "done": false}]);
        menu["tags"] = json!(["сайт"]);
        menu["assignee_ids"] = json!(["olga"]);
        let mut done = task("t6", "b", "Заказать вывеску", "c3", None, 9);
        done["done"] = json!(true);
        let mut late = task(
            "t5",
            "b",
            "Ответить поставщику муки",
            "c2",
            Some(day(-2)),
            5,
        );
        late["assignee_ids"] = json!(["anna", "olga"]);
        let mut timed = task("p5", "p", "Встреча с пекарем", "", Some(day(0)), 12);
        timed["due_time"] = json!("11:30");
        let mut board = Board::empty();
        board.online = true;
        board.email_invites = true;
        board.hub_welcome(
            &json!({
                "me": {"person_id": "anna", "name": "Анна"},
                "team_capabilities": {"team": true, "board_columns": true, "task_order": true, "navigation": true,
                    "list_delete": true, "space_manage": true, "board_invites": true},
                "order": {"sorts": {"b": "manual"}, "day_ranks": {}},
                "navigation": {"spaces": ["s"], "pinned_spaces": [], "pinned_lists": []},
                "spaces": [{"id": "h", "name": "Личное", "role": "owner"}, {"id": "s", "name": "Пекарня", "role": "owner"}],
                "members": [{"space_id": "s", "person_id": "anna", "name": "Анна Белова", "role": "owner"},
                    {"space_id": "s", "person_id": "olga", "name": "Ольга Ким", "role": "editor"}],
                "lists": [{"id": "p", "space_id": "h", "name": "Личные дела", "default": true, "position": 0},
                    {"id": "q", "space_id": "h", "name": "Покупки", "position": 1},
                    {"id": "b", "space_id": "s", "name": "Сайт", "position": 0, "columns": [
                        {"id": "c1", "name": "Сделать"}, {"id": "c2", "name": "В работе"}, {"id": "c3", "name": "Готово"}]},
                    {"id": "r", "space_id": "s", "name": "Рецепты", "position": 1}],
                "tasks": [menu, late, done, timed,
                    task("t2", "b", "Проверить форму заказа", "c1", None, 2),
                    task("t3", "b", "Написать о доставке по выходным", "c1", None, 3),
                    task("t4", "b", "Выбрать шрифт", "c2", None, 4),
                    task("p1", "p", "Записаться к врачу", "", Some(day(0)), 6),
                    task("p2", "p", "Оплатить счёт за свет", "", Some(day(-3)), 7),
                    task("p3", "p", "Разобрать балкон", "", None, 8),
                    task("p4", "p", "Забрать посылку", "", Some(day(1)), 10),
                    task("q1", "q", "Молоко", "", Some(day(5)), 11)]
            }),
            &planner::Clock {
                at_of: &|_| None,
                ms_of: &|_| None,
                today,
            },
        );
        board
    }

    const NOTE: &str = "# Запуск сайта\nСобрали **всё** к *пятнице*: <u>макеты</u>, ~~старые тексты~~ и ==важные правки==. \
Подробности на [странице проекта](https://ondaero.com/help) или https://ondaero.com, команда `npm run build`.\n\
## Что осталось\n- [x] Проверить форму заказа\n- [ ] Сфотографировать витрину\n  - [ ] утром, пока светло\n\
- Меню\n  - завтраки\n1. Сначала цены\n2. Потом фотографии\n> Покупатель видит цену раньше картинки.\n\
![Витрина.jpg|50%](ondaero://file/f1)\n📎 [Договор с типографией.pdf](ondaero://file/f2)\n\
| Раздел | Кто | Срок |\n| --- | --- | --- |\n| Меню | Анна | пятница |\n| Доставка и самовывоз по выходным | Ольга | среда |\n\
---\n```\nnpm ci\nnpm run build\n```\n### Мелочи\nПоследняя строка";

    // An open task's note: as it is read, typed in, with its tools; its picture on the whole window; the card in two
    // columns that go by on their own.
    #[test]
    #[ignore = "draws pictures: ONDAERO_PICTURES"]
    fn a_note_is_drawn_to_a_file() {
        use super::super::graphics::pictures;
        let dir = std::path::PathBuf::from(std::env::var_os("ONDAERO_PICTURES").unwrap());
        use crate::settings::Language::{English, Russian};
        let (g, hwnd, root, _queue) = hidden();
        for (shade, language, dark, contrast, scale, wide, high) in [
            ("dark", Russian, true, false, 1.0, 1440.0, 860.0),
            ("light", Russian, false, false, 1.0, 1440.0, 860.0),
            ("light", English, false, false, 1.5, 1180.0, 760.0),
            ("contrast", English, true, true, 1.0, 1180.0, 760.0),
            ("narrow", Russian, true, false, 1.5, 620.0, 640.0),
        ] {
            super::super::ru::choose(language);
            pictures::display(Some(scale), contrast);
            let mut w = TasksWindow::new(hwnd, &g, bakery(now().day), &root).unwrap();
            nav::set_dark(Some(dark));
            w.theme_dark = Some(dark);
            w.size = ((wide * scale) as u32, (high * scale) as u32);
            let id = w.board.task_by_hub("t1").unwrap();
            let t = w.board.task_mut(id).unwrap();
            t.note = NOTE.into();
            t.attachments = [
                ("f1", "Витрина.jpg", "image/jpeg"),
                ("f2", "Договор с типографией.pdf", "application/pdf"),
                ("f3", "Вывеска.png", "image/png"),
            ]
            .map(|(id, name, mime)| planner::Attachment {
                id: id.into(),
                name: name.into(),
                size: 420_000,
                mime: mime.into(),
                by: "anna".into(),
            })
            .into();
            let shot = |w: &mut TasksWindow, name: &str| {
                let percent = (scale * 100.0) as u32;
                for _ in 0..2 {
                    pictures::next(dir.join(format!("{name}-{shade}-{percent}.bmp")), w.size);
                    w.draw(&g, false).unwrap();
                    if !w.settle_sight() {
                        break;
                    }
                }
            };
            let list = w.board.task(id).unwrap().list;
            w.go(View::List(list));
            w.open_task(id, None);
            super::super::note_pictures::paint("f1", (1600, 1000));
            super::super::note_pictures::paint("f3", (500, 900));
            shot(&mut w, "n1-panel");
            w.panel_scroll = 420.0 * scale;
            shot(&mut w, "n2-panel-below");
            w.panel_scroll = w.most_panel.get();
            shot(&mut w, "n3-panel-end");
            w.panel_scroll = 0.0;
            w.activate(Hit::ExpandTask, false);
            shot(&mut w, "n4-whole");
            w.panel_scroll = 420.0 * scale;
            w.hover = Some(Hit::NoteOpen(11));
            shot(&mut w, "n5-whole-below");
            w.hover = None;
            // To where the picture is in the lower half of what shows.
            for step in 0..80 {
                w.panel_scroll = f64::from(step) * 40.0 * scale;
                w.draw(&g, false).unwrap();
                let r = w.rect_of(Hit::NoteOpen(11));
                if r[2] > 50.0 && r[1] < f64::from(w.size.1) * 0.7 {
                    break;
                }
            }
            // Typed in where it is pressed.
            let r = w.rect_of(Hit::NoteOpen(11));
            assert!(r[2] > 50.0, "the picture is in sight: {r:?}");
            let y = (r[1] - 16.0 * scale) as i32;
            w.press((r[0] + 60.0 * scale) as i32, y);
            w.release((r[0] + 60.0 * scale) as i32, y);
            assert_eq!(w.edit, Some(Edit::Note));
            let pad = w.pad.as_ref().unwrap();
            assert_eq!(*pad.here(), crate::note::Kind::Quote, "at {}", pad.caret);
            shot(&mut w, "n6-typing");
            // To the next line down, over the picture, and into the table.
            let at = w.pad.as_ref().unwrap().caret;
            w.key(VK_DOWN.0, false, false);
            shot(&mut w, "n6-typing");
            assert!(w.pad.as_ref().unwrap().caret > at);
            w.pad.as_mut().unwrap().place(NOTE.len() / 3, false);
            let cell = w.pad.as_ref().unwrap().note.text.find("пятница").unwrap();
            w.pad.as_mut().unwrap().choose(cell, false);
            w.note_typed();
            w.activate(
                Hit::NoteTool(note_view::Tool::Mark(crate::note::BOLD)),
                false,
            );
            shot(&mut w, "n7-table");
            w.activate(Hit::NoteTable(crate::note_edit::Table::Row), false);
            w.activate(Hit::NoteTool(note_view::Tool::Link), false);
            for c in "ondaero.com".chars() {
                w.typed(c);
            }
            shot(&mut w, "n8-link");
            w.key(VK_ESCAPE.0, false, false);
            assert!(w.edit == Some(Edit::Note) && !w.note_link);
            w.key(VK_ESCAPE.0, false, false);
            assert!(w.edit.is_none());
            let note = w.board.task(id).unwrap().note.clone();
            assert!(
                note.contains("**пятница**") && note.contains("|  |  |  |"),
                "{note}"
            );
            // The picture on the whole window, and the next one.
            w.panel_scroll = 420.0 * scale;
            shot(&mut w, "n9-whole");
            w.activate(Hit::NoteOpen(11), false);
            shot(&mut w, "v1-picture");
            w.key(VK_RIGHT.0, false, false);
            w.activate(Hit::Viewer(note_view::Viewing::Zoom(true)), false);
            shot(&mut w, "v2-next");
            w.key(VK_ESCAPE.0, false, false);
            assert!(w.over.is_none() && w.side == Side::Task(id));
            // A file the hub took is put in the words.
            w.board
                .uploads
                .add("t1".into(), "C:/Ещё.png".into(), true, 10);
            let one = w.board.uploads.of("t1").next().unwrap().clone();
            w.board.uploads.take(one.number);
            w.file_came(
                &one,
                planner::Attachment {
                    id: "f4".into(),
                    name: "Ещё.png".into(),
                    size: 10,
                    mime: "image/png".into(),
                    by: String::new(),
                },
            );
            let task = w.board.task(id).unwrap();
            assert!(
                task.note
                    .trim_end()
                    .ends_with("![Ещё.png](ondaero://file/f4)"),
                "{}",
                task.note
            );
            assert_eq!(task.attachments.len(), 4);
            w.board.task_mut(id).unwrap().note.clear();
            w.close_side(false);
            w.open_task(id, None);
            shot(&mut w, "e1-empty");
            w.activate(Hit::Note, false);
            shot(&mut w, "e2-empty-typing");
            w.finish_edit(false);
        }
        pictures::display(None, false);
        nav::set_dark(None);
    }

    // Tasks' pages, its card and its dialogs in Russian, light and dark, at 100 and 150 %: pictures to be looked at,
    // no window shown.
    /// A task done by keyboard leaves the page: Tab and the arrows go on from where it was, not from the window's top.
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn the_keyboard_goes_on_where_a_done_task_was() {
        let (g, hwnd, root, _queue) = hidden();
        let mut w = TasksWindow::new(hwnd, &g, bakery(now().day), &root).unwrap();
        w.size = (1280, 1400);

        w.go(View::All);
        w.filter = Filter::Open;
        w.draw(&g, false).unwrap();
        let rows = |w: &TasksWindow| -> Vec<Hit> {
            let all = w.focusable().into_iter();
            all.filter(|h| matches!(h, Hit::Row(_))).collect()
        };
        let before = rows(&w);
        assert!(before.len() > 4);
        for down in [true, false] {
            let Hit::Row(id) = before[if down { 1 } else { 3 }] else {
                unreachable!()
            };
            w.focus = Some(Hit::Check(id));
            w.draw(&g, false).unwrap();
            w.key(VK_SPACE.0, false, false);
            w.draw(&g, false).unwrap();
            assert!(!rows(&w).contains(&Hit::Row(id)));
            w.key(if down { VK_DOWN.0 } else { VK_UP.0 }, false, false);
            assert_eq!(w.focus, Some(before[2]));
        }
    }

    /// What Narrator does, by Windows' own hand: finds what is in the window, reads it, presses a tick, writes in a
    /// field, and hears where the keyboard went.
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn a_screen_reader_reads_the_window_and_presses() {
        use super::super::spoken::{self, MESSAGE};
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        };
        use windows::Win32::UI::Accessibility::*;
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
        };
        use windows::core::implement;

        #[implement(IUIAutomationFocusChangedEventHandler)]
        struct Heard(std::sync::mpsc::Sender<String>);
        impl IUIAutomationFocusChangedEventHandler_Impl for Heard_Impl {
            fn HandleFocusChangedEvent(
                &self,
                sender: windows::core::Ref<IUIAutomationElement>,
            ) -> Result<()> {
                let name = unsafe { sender.ok()?.CurrentName() }?;
                let _ = self.0.send(String::from_utf16_lossy(&name));
                Ok(())
            }
        }

        #[implement(IUIAutomationNotificationEventHandler)]
        struct Told(std::sync::mpsc::Sender<String>);
        impl IUIAutomationNotificationEventHandler_Impl for Told_Impl {
            fn HandleNotificationEvent(
                &self,
                _: windows::core::Ref<IUIAutomationElement>,
                _: NotificationKind,
                _: NotificationProcessing,
                words: &windows::core::BSTR,
                _: &windows::core::BSTR,
            ) -> Result<()> {
                let _ = self.0.send(String::from_utf16_lossy(words));
                Ok(())
            }
        }

        let (g, hwnd, root, _queue) = hidden();
        super::super::ru::choose(crate::settings::Language::English);
        let today = now().day;
        let mut w = TasksWindow::new(hwnd, &g, bakery(today), &root).unwrap();
        w.size = (1280, 2000);
        w.go(View::All);
        w.board.prefs.show_done = true;
        let task = w.board.task_by_hub("p1").unwrap();
        let title = w.board.task(task).unwrap().title.clone();
        let tick = format!("Done: {title}");
        w.draw(&g, false).unwrap();
        // Asked for the first time, the window is told of when it is drawn next.
        let at = hwnd.0 as isize;
        let (said, came) = std::sync::mpsc::channel::<String>();
        let (told, heard) = std::sync::mpsc::channel::<String>();
        let (ended, end) = std::sync::mpsc::channel();
        let wanted = tick.clone();
        let client = std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let all: IUIAutomation5 =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap();
            let hwnd = HWND(at as *mut _);
            let window = all.ElementFromHandle(hwnd).unwrap();
            let told: IUIAutomationNotificationEventHandler = Told(told).into();
            all.AddNotificationEventHandler(&window, TreeScope_Element, None, &told)
                .unwrap();
            let everything = all.CreateTrueCondition().unwrap();
            let find = |name: &str| {
                for _ in 0..100 {
                    let there = window.FindAll(TreeScope_Children, &everything).unwrap();
                    for i in 0..there.Length().unwrap() {
                        let one = there.GetElement(i).unwrap();
                        if one.CurrentName().is_ok_and(|n| n == name) {
                            return one;
                        }
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                panic!("{name} is not in the window");
            };
            let handler: IUIAutomationFocusChangedEventHandler = Heard(said).into();
            all.AddFocusChangedEventHandler(None, &handler).unwrap();
            let box_ = find(&wanted);
            assert_eq!(
                box_.CurrentControlType().unwrap(),
                UIA_CheckBoxControlTypeId
            );
            let place = box_.CurrentBoundingRectangle().unwrap();
            assert!(place.right > place.left && place.bottom > place.top);
            let toggle: IUIAutomationTogglePattern =
                box_.GetCurrentPatternAs(UIA_TogglePatternId).unwrap();
            assert_eq!(toggle.CurrentToggleState().unwrap(), ToggleState_Off);
            toggle.Toggle().unwrap();
            let field = find("New task");
            let fields = window.FindAll(TreeScope_Children, &everything).unwrap();
            let field = (0..fields.Length().unwrap())
                .map(|i| fields.GetElement(i).unwrap())
                .find(|one| one.CurrentControlType().unwrap() == UIA_EditControlTypeId)
                .unwrap_or(field);
            let value: IUIAutomationValuePattern =
                field.GetCurrentPatternAs(UIA_ValuePatternId).unwrap();
            value.SetValue(&"Order flour".into()).unwrap();
            for _ in 0..100 {
                if value.CurrentValue().unwrap() == "Order flour" {
                    ended.send(()).unwrap();
                    std::thread::sleep(Duration::from_millis(1500));
                    all.RemoveAllEventHandlers().unwrap();
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("what was written is not in the field");
        });
        let started = Instant::now();
        let mut done = false;
        let mut focus = Vec::new();
        while !client.is_finished() && started.elapsed() < Duration::from_secs(30) {
            let mut message = MSG::default();
            while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                if message.message == MESSAGE {
                    for ask in spoken::asked(hwnd) {
                        w.obey(ask);
                    }
                    w.draw(&g, false).unwrap();
                } else {
                    unsafe { DispatchMessageW(&message) };
                }
            }
            if end.try_recv().is_ok() {
                done = true;
                // A question opens: it is said, once.
                let list = w.board.task(task).unwrap().list;
                w.finish_edit(true);
                w.dialog = Some(Dialog::DeleteList(list));
                w.show_dialog();
                w.draw(&g, false).unwrap();
                w.draw(&g, false).unwrap();
            }
            focus.extend(came.try_iter());
            std::thread::sleep(Duration::from_millis(5));
        }
        client.join().unwrap();
        focus.extend(came.try_iter());
        assert!(done);
        assert!(w.board.task(task).unwrap().done);
        assert!(focus.contains(&tick), "{focus:?}");
        let heard: Vec<_> = heard.try_iter().collect();
        // Asked from the same process, Windows hands each over twice: the question came as often as the notice did.
        let notices = heard.iter().filter(|s| s.starts_with("Completed")).count();
        let asked = heard.iter().filter(|s| s.starts_with("Delete")).count();
        assert!(asked > 0 && asked == notices, "{heard:?}");
        spoken::forget(hwnd);
    }

    /// A trouble, and what is waited for, are said as they come, each once: no one has to look for them.
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn what_goes_wrong_is_said_once() {
        let (g, hwnd, root, _queue) = hidden();
        super::super::ru::choose(crate::settings::Language::English);
        let mut w = TasksWindow::new(hwnd, &g, bakery(now().day), &root).unwrap();
        w.size = (1280, 900);
        w.board.online = true;
        let said = |w: &mut TasksWindow| {
            // Drawn again and again, it is said once.
            w.draw(&g, false).unwrap();
            w.draw(&g, false).unwrap();
            w.said_news.take()
        };
        let task = w.board.task_by_hub("p1").unwrap();
        w.open_task(task, None);
        assert_eq!(said(&mut w), Vec::<String>::new());
        // The connection goes, and what waits is counted without a word.
        w.board.online = false;
        let off = "Not connected to the hub. Changes made now are sent once it is back.";
        assert!(said(&mut w).is_empty(), "it may be back at once");
        w.cut_since.set(Instant::now().checked_sub(CUT_FOR));
        assert_eq!(said(&mut w), [off]);
        w.board.unsent_count = 3;
        assert!(said(&mut w).is_empty());
        (w.board.online, w.board.unsent_count) = (true, 0);
        assert!(said(&mut w).is_empty());
        // A file that did not get there.
        let hub = w.board.task(task).unwrap().hub.clone();
        let file = std::path::PathBuf::from("C:/Смета.pdf");
        w.board.uploads.add(hub.clone(), file, false, 10);
        let number = w.board.uploads.of(&hub).next().unwrap().number;
        assert!(said(&mut w).is_empty());
        w.board.uploads.failed(number, 0);
        let news = said(&mut w);
        assert!(
            news.len() == 1 && news[0].starts_with("Смета.pdf: "),
            "{news:?}"
        );
        // A page over the window says it opened; then what came, or why it did not.
        w.board.past.of = Some(crate::past::Of::Bin);
        w.over = Some(Over::Past);
        assert!(said(&mut w).is_empty());
        w.board.past.failed = true;
        assert_eq!(said(&mut w), ["The hub could not be reached."]);
        // It is asked for again from there, which is said too.
        let again = Hit::Past(past_view::Press::Again);
        assert!(w.rect_of(again)[2] > 0.0);
        w.board.asks.clear();
        w.activate(again, true);
        assert!(matches!(w.board.asks[..], [planner::Ask::Past(_)]));
        assert_eq!(w.focus, Some(Hit::Past(past_view::Press::Close)));
        assert_eq!(said(&mut w), ["Loading\u{2026}"]);
        assert!(w.rect_of(again)[2] == 0.0);
        // Closed, what stands under it is not news again.
        w.close_over(false);
        assert!(said(&mut w).is_empty());
        w.start_edit(Edit::Search, "дрож".into());
        w.over = Some(Over::Search);
        w.board.said.failed = true;
        let note = "Comments were not searched: no connection to the hub.";
        assert!(said(&mut w).contains(&note.to_owned()));
    }

    #[test]
    #[ignore = "draws pictures: ONDAERO_PICTURES"]
    fn every_page_of_tasks_is_drawn_to_a_file() {
        use super::super::graphics::pictures;
        let dir = std::path::PathBuf::from(std::env::var_os("ONDAERO_PICTURES").unwrap());
        use crate::settings::Language::{English, Russian};
        let (g, hwnd, root, _queue) = hidden();
        let today = now().day;
        // (its name, the language, dark, high contrast, the scale, the window's size)
        for (shade, language, dark, contrast, scale, wide, high) in [
            ("dark", Russian, true, false, 1.0, 1440.0, 860.0),
            ("light", Russian, false, false, 1.0, 1440.0, 860.0),
            ("dark", Russian, true, false, 1.5, 1180.0, 760.0),
            ("light", English, false, false, 1.5, 1180.0, 760.0),
            ("contrast", English, true, true, 1.0, 1180.0, 760.0),
            ("dark", Russian, true, false, 2.0, 960.0, 700.0),
            ("narrow", Russian, false, false, 1.0, 620.0, 640.0),
            ("narrow-en", English, true, false, 1.5, 820.0, 640.0),
            // A small display with the window made half as large again.
            ("zoomed", Russian, true, false, 1.5, 910.0, 485.0),
            // As small as the window goes.
            ("least", Russian, false, false, 1.0, 600.0, 460.0),
            // A tablet on its side and upright, a large display.
            ("tablet", Russian, true, false, 1.5, 1280.0, 720.0),
            ("upright", Russian, true, false, 1.5, 768.0, 1024.0),
            ("wide", Russian, true, false, 1.0, 2560.0, 1400.0),
        ] {
            super::super::ru::choose(language);
            pictures::display(Some(scale), contrast);
            let mut w = TasksWindow::new(hwnd, &g, bakery(today), &root).unwrap();
            nav::set_dark(Some(dark));
            w.theme_dark = Some(dark);
            w.size = ((wide * scale) as u32, (high * scale) as u32);
            let list = |w: &TasksWindow, hub: &str| {
                w.board.lists.iter().find(|l| l.hub == hub).unwrap().id
            };
            let task = |w: &TasksWindow, hub: &str| w.board.task_by_hub(hub).unwrap();
            let shot = |w: &mut TasksWindow, name: &str| {
                let percent = (scale * 100.0) as u32;
                pictures::next(dir.join(format!("{name}-{shade}-{percent}.bmp")), w.size);
                w.draw(&g, false).unwrap();
                // A question and a page over the window say what they are; a menu is known by what is in it.
                let opened = w.opened_words(&w.spoken.borrow());
                if std::env::var_os("ONDAERO_SAY").is_some() {
                    println!("SAY {name}: {opened:?}");
                }
                let known = matches!(w.over, None | Some(Over::Pop | Over::Search | Over::Viewer));
                assert!(known || opened.is_some(), "{name} {shade}: {:?}", w.over);
                // Everything to press has a name for who doesn't see it.
                for n in w.spoken.borrow().iter() {
                    assert!(!n.name.trim().is_empty(), "{name} {shade}: {n:?}");
                }
                // Nothing to press stands past the window's sides.
                for (r, hit) in w.targets.borrow().iter() {
                    let right = r[0] + r[2];
                    let fits = r[0] >= -1.0 && right <= f64::from(w.size.0) + 1.0;
                    assert!(fits, "{name} {shade}: {hit:?} {r:?}");
                }
            };
            // Signed in, and nothing has come from the hub yet.
            let came = std::mem::replace(&mut w.board, Board::empty());
            w.go(View::MyDay);
            shot(&mut w, "48-waiting");
            assert!(w.rect_of(Hit::ConnectHub)[2] > 0.0 && w.rect_of(Hit::Quick)[2] == 0.0);
            w.go(View::Next7);
            shot(&mut w, "49-waiting-week");
            assert!(w.rect_of(Hit::ConnectHub)[2] > 0.0);
            w.go(View::Calendar);
            shot(&mut w, "50-waiting-calendar");
            assert!(w.rect_of(Hit::ConnectHub)[2] > 0.0);
            // There is no list yet to add to: that is said, and nothing opens.
            for hit in [Hit::NewTask, Hit::CalAdd] {
                w.toast = None;
                w.activate(hit, false);
                assert!(w.toast.take().is_some() && w.over.is_none() && w.edit.is_none());
            }
            w.board = came;
            w.open_space("s", true);
            w.go(View::MyDay);
            shot(&mut w, "01-my-day-none-picked");
            let event = |start, end, title: &str| page_view::Event {
                start,
                end,
                title: title.into(),
            };
            let agenda = vec![
                (
                    today,
                    vec![
                        event(None, None, "Санитарный день"),
                        event(Some(600), Some(630), "Созвон с командой"),
                        event(Some(840), Some(930), "Макеты витрины с Олегом и дизайнером"),
                    ],
                ),
                (today.add(1), vec![event(None, None, "Новый год")]),
            ];
            w.set_agenda(agenda.clone());
            for hub in ["p1", "p5"] {
                let id = task(&w, hub);
                w.board.task_mut(id).unwrap().my_day = true;
            }
            w.hover = Some(Hit::Row(task(&w, "p1")));
            shot(&mut w, "02-my-day");
            // What a button does is said once the pointer has rested on it.
            w.hover = Some(Hit::OwnOrder);
            assert!(w.rest());
            shot(&mut w, "02-hint");
            assert!(w.leave() && !w.rested);
            w.activate(Hit::Person, false);
            shot(&mut w, "26-person-menu");
            w.close_over(false);
            w.activate(Hit::RowMenu(task(&w, "p5")), false);
            shot(&mut w, "27-row-menu");
            w.close_over(false);
            w.board
                .hub_holders(&serde_json::json!({"task_work": []}), 0);
            w.board.team.as_mut().unwrap().account = true;
            let t2 = task(&w, "t2");
            w.go(View::List(w.board.task(t2).unwrap().list));
            w.draw(&g, false).unwrap();
            w.board.prioritize(t2, Some(1));
            w.activate(Hit::RowMenu(t2), false);
            shot(&mut w, "27-card-menu");
            w.row_action(t2, RowAction::Priority);
            shot(&mut w, "27-priority");
            w.close_over(false);
            w.board.keeps_hot(true);
            w.board.heat(t2, true);
            shot(&mut w, "27-hot-list");
            w.activate(Hit::RowMenu(t2), false);
            shot(&mut w, "27-hot-menu");
            w.close_over(false);
            w.activate(Hit::Nav(View::Hot), false);
            shot(&mut w, "27-hot-page");
            w.open_task(t2, None);
            w.draw(&g, false).unwrap();
            w.panel_scroll = w.most_panel.get().min(220.0 * scale);
            shot(&mut w, "27-hot-task");
            let day = now().day.add(3);
            let dated = w.board.task_mut(t2).unwrap();
            dated.set_due(Some(Due {
                day,
                minute: Some(600),
            }));
            dated.remind_before(60);
            w.panel_scroll = 0.0;
            w.draw(&g, false).unwrap();
            shot(&mut w, "27-remind-set");
            w.activate(Hit::RemindButton, false);
            shot(&mut w, "27-remind-menu");
            w.close_over(false);
            w.close_side(false);
            w.rename_row(t2);
            shot(&mut w, "27-rename-row");
            w.finish_edit(false);
            w.go(View::List(w.board.task(t2).unwrap().list));
            w.rename_row(t2);
            shot(&mut w, "27-rename-card");
            w.finish_edit(false);
            w.go(View::Hot);
            w.start_picking(t2);
            shot(&mut w, "27-hot-pick");
            w.stop_picking();
            w.board.heat(t2, false);
            shot(&mut w, "27-hot-none");
            w.activate(Hit::ColumnMenu(1), false);
            shot(&mut w, "27-column-menu");
            w.close_over(false);
            w.go(View::MyDay);
            let t1 = task(&w, "t1");
            w.open_task(t1, None);
            shot(&mut w, "27-before");
            w.activate(Hit::ListButton, false);
            shot(&mut w, "28-move-to");
            w.close_over(false);
            w.activate(Hit::AssignButton, false);
            shot(&mut w, "28-assign");
            w.close_over(false);
            w.close_side(false);
            w.side = Side::Suggestions;
            shot(&mut w, "03-suggestions");
            w.go(View::All);
            shot(&mut w, "04-all");
            w.activate(Hit::Scope(2), false);
            shot(&mut w, "28-all-scope");
            w.activate(Hit::Mine, false);
            shot(&mut w, "29-mine");
            w.board.online = false;
            w.go(View::MyDay);
            shot(&mut w, "30-offline");
            w.board.online = true;
            let personal = list(&w, "p");
            w.go(View::List(personal));
            w.start_edit(Edit::Quick, "#".into());
            w.error = Some((Edit::Quick, "Type a title first"));
            shot(&mut w, "05-list-wrong");
            w.finish_edit(false);
            w.focus = Some(Hit::Gear);
            w.ringed = true;
            w.toast = Some(
                "Список удалён: \u{201C}Очень длинное название списка покупок к празднику для всей большой семьи и гостей\u{201D}"
                    .into(),
            );
            shot(&mut w, "06-list-toast");
            w.toast = None;
            w.open_task(task(&w, "p5"), None);
            shot(&mut w, "07-list-task");
            w.close_side(false);
            w.go(View::Next7);
            w.start_edit(Edit::QuickDay(today.number()), "#".into());
            w.error = Some((Edit::QuickDay(today.number()), "Type a title first"));
            shot(&mut w, "08-week-wrong");
            w.finish_edit(false);
            let board = list(&w, "b");
            w.go(View::List(board));
            w.hover = Some(Hit::Row(task(&w, "t5")));
            shot(&mut w, "09-board");
            w.hover = None;
            // A window too low for its cards, scrolled.
            let whole = w.size;
            w.size.1 = (430.0 * scale) as u32;
            w.draw(&g, false).unwrap();
            w.scroll = 60.0 * scale;
            shot(&mut w, "09-board-down");
            w.size = whole;
            w.scroll = 0.0;
            w.activate(Hit::QuickColumn(1), false);
            shot(&mut w, "10-board-add");
            w.finish_edit(false);
            w.draw(&g, false).unwrap();
            // A card on its way between two others.
            let held = w.rect_of(Hit::Row(task(&w, "t2")));
            let over = w.rect_of(Hit::Row(task(&w, "t4")));
            if over[2] > 1.0 {
                w.press((held[0] + 60.0) as i32, (held[1] + 20.0) as i32);
                w.pointer(
                    (over[0] + 60.0) as i32,
                    (over[1] + over[3] - 2.0) as i32,
                    true,
                );
                shot(&mut w, "11-board-drag");
                w.cancel_drag();
            }
            w.open_task(task(&w, "t1"), None);
            shot(&mut w, "12-card");
            w.panel_scroll = w.most_panel.get();
            shot(&mut w, "31-card-end");
            w.panel_scroll = 0.0;
            w.activate(Hit::Note, false);
            shot(&mut w, "32-card-note");
            w.finish_edit(false);
            w.activate(Hit::SubAdd, false);
            shot(&mut w, "33-card-step");
            // A title as long as it can be, and a task with as many steps as it takes.
            if let Side::Task(id) = w.side {
                let scroll = w.panel_scroll;
                let before = w.board.task(id).unwrap().subtasks.clone();
                w.board.add_steps(id, &"Шаг\n".repeat(planner::MOST_STEPS));
                w.start_edit(
                    Edit::Title,
                    "Название ".repeat(56).chars().take(500).collect(),
                );
                w.typed('ж');
                shot(&mut w, "33-card-long");
                w.panel_scroll = w.most_panel.get();
                shot(&mut w, "33-card-full");
                w.finish_edit(false);
                w.toast = None;
                w.board.task_mut(id).unwrap().subtasks = before;
                w.panel_scroll = scroll;
            }
            w.finish_edit(false);
            w.activate(Hit::ExpandTask, false);
            shot(&mut w, "34-card-whole");
            w.close_side(false);
            w.menu_over = w.narrow();
            w.hover = Some(Hit::Nav(View::List(list(&w, "r"))));
            shot(&mut w, "35-rail");
            w.activate(Hit::WorkspaceMenu(0), false);
            shot(&mut w, "36-space-menu");
            w.close_over(false);
            let role = std::mem::replace(&mut w.board.spaces[1].role, "editor".into());
            if let Some(id) = w.board.shared_spaces().first().map(|s| s.id.clone())
                && w.board.may_leave(&id)
            {
                w.activate(Hit::LeaveSpace(0), false);
                shot(&mut w, "36-leave");
                w.error = Some((Edit::Dialog, "Try again later"));
                shot(&mut w, "36-leave-wrong");
                w.close_over(false);
            }
            w.board.spaces[1].role = role;
            w.activate(Hit::NewList, false);
            shot(&mut w, "37-new-list");
            w.finish_edit(false);
            w.menu_over = false;
            w.hover = None;
            w.start_edit(Edit::RenameColumn(1), "В работе".into());
            shot(&mut w, "38-rename-column");
            w.finish_edit(false);
            w.activate(Hit::AddColumn, false);
            shot(&mut w, "39-add-column");
            w.finish_edit(false);
            w.activate(Hit::HeadName(board), false);
            shot(&mut w, "40-rename-list");
            w.finish_edit(false);
            w.open_team(board, false, false);
            shot(&mut w, "41-members");
            w.close_over(false);
            w.open_team(board, true, true);
            shot(&mut w, "42-invite");
            w.close_over(false);
            w.over = Some(Over::HubChat);
            w.hub_chat.configured = true;
            w.hub_chat.messages = vec![
                (true, "Что у нас на завтра? Посмотри, пожалуйста, и личные дела, и задачи пекарни, и скажи, что из этого можно спокойно перенести на следующую неделю".into()),
                (
                    false,
                    "Завтра нужно обновить меню на сайте и забрать посылку.".into(),
                ),
            ];
            shot(&mut w, "43-hub-chat");
            w.close_over(false);
            w.go(View::List(list(&w, "r")));
            shot(&mut w, "44-empty-list");
            w.board.files.ready = true;
            for (id, name, risky) in [
                ("a", "Смета на витрину.pdf", false),
                ("b", "setup.exe", true),
            ] {
                w.board.files.put(
                    &serde_json::json!({"id": id, "incoming": true, "status": "offered",
                    "from": {"person_id": "olga", "name": "Ольга Ким"}, "place": "Пекарня",
                    "name": name, "size": 48_000, "executable": risky}),
                );
            }
            w.open_files();
            shot(&mut w, "45-files");
            w.activate(
                Hit::FilesPress(files_view::Press::Show(files_view::Page::People)),
                false,
            );
            shot(&mut w, "46-files-people");
            w.close_over(false);
            w.board.files.ready = false;
            w.dialog = Some(Dialog::Give(task(&w, "t1")));
            w.over = Some(Over::Dialog);
            shot(&mut w, "47-give");
            w.close_over(false);
            w.period = 7;
            w.go(View::Calendar);
            w.cal_start = today.add(-3);
            w.hover = Some(Hit::Row(task(&w, "p1")));
            shot(&mut w, "13-calendar");
            w.hover = None;
            for n in 0..6 {
                let own = w.board.task(task(&w, "p1")).unwrap().list;
                let day = today.add(n / 4);
                w.board.add(
                    &format!("Заказ {n}"),
                    own,
                    0,
                    Some(Due { day, minute: None }),
                    false,
                );
            }
            w.activate(Hit::CalPeriod(MONTH), false);
            shot(&mut w, "54-month");
            w.open_task(task(&w, "p1"), None);
            shot(&mut w, "55-month-task");
            // The hub is silent about a change made here.
            let id = task(&w, "p1");
            let was = w.board.task(id).unwrap().title.clone();
            let long_ago = super::super::sync::hub_now_ms() - 60_000;
            let tell = |w: &mut TasksWindow| {
                super::super::tasks_hub::with_clock(|clock| {
                    w.board.changes(long_ago, clock, &mut || "r".into());
                });
            };
            tell(&mut w);
            w.board.take_all_as_told();
            w.board.task_mut(id).unwrap().title = "Записаться к стоматологу на пятницу".into();
            tell(&mut w);
            w.fail(tr("The hub could not be reached. Try again when it is back.").repeat(2));
            shot(&mut w, "58-not-taken");
            // What went wrong does not go by itself; the same words said of something else would.
            w.time_toast();
            assert!(w.toast_seen.borrow().is_none() && !w.undo_expired() && w.toast.is_some());
            w.activate(Hit::ToastClose, false);
            assert!(w.toast.is_none());
            w.fail(tr("The link could not be copied. Try again."));
            shot(&mut w, "58-failed");
            (w.toast, w.board.online, w.board.unsent_count) = (None, false, 3);
            // A short break is not said: the page would move and back.
            w.time_cut();
            assert!(w.cut_since.get().is_some() && !w.cut_off_long());
            w.cut_since.set(Instant::now().checked_sub(CUT_FOR));
            assert!(w.cut_off_long());
            shot(&mut w, "59-waiting");
            (w.board.online, w.board.unsent_count) = (true, 0);
            w.time_cut();
            assert!(w.cut_since.get().is_none());
            w.activate(Hit::AsAtHub, false);
            assert_eq!(w.board.task(id).unwrap().title, was);
            assert!(!w.board.unheard(id, long_ago + 60_000));
            // A message goes once it is read.
            w.toast = Some("x".into());
            w.time_toast();
            assert!(!w.undo_expired() && w.toast.is_some());
            w.toast_seen.borrow_mut().as_mut().unwrap().1 = Instant::now();
            assert!(w.undo_expired() && w.toast.is_none());
            // Not from under the pointer, nor a deleted task's Undo; the cross closes it at once.
            w.toast = Some("x".into());
            shot(&mut w, "60-message");
            let at = w.toast_at.get();
            w.pointer = (at[0] + 20.0, at[1] + 20.0);
            w.toast_seen.borrow_mut().as_mut().unwrap().1 = Instant::now();
            assert!(!w.undo_expired() && w.toast.is_some());
            w.leave();
            w.toast_seen.borrow_mut().as_mut().unwrap().1 = Instant::now();
            assert!(w.undo_expired() && w.toast.is_none());
            w.toast = Some("x".into());
            w.activate(Hit::ToastClose, false);
            assert!(w.toast.is_none());
            let spare = w.board.clone();
            let gone = vec![w.board.task(id).unwrap().clone()];
            (w.undos).push("Task deleted".into(), gone, Instant::now());
            shot(&mut w, "60-deleted");
            w.activate(Hit::ToastClose, false);
            assert_eq!(w.undos.count(), 0);
            w.board = spare;
            // Files on their way: one goes, one waits, one did not get there, one is too big.
            let hub = w.board.task(task(&w, "p1")).unwrap().hub.clone();
            let big = crate::people_files::MOST + 1;
            for (name, size) in [
                ("Вывеска.png", 900),
                ("Договор на поставку муки и сахара до конца года.pdf", 1000),
                ("Смета.xlsx", 800),
                ("Видео с открытия.mp4", big),
            ] {
                w.board.uploads.add(hub.clone(), name.into(), false, size);
            }
            w.board.asks.clear();
            w.board.send_files();
            let numbers: Vec<u64> = w.board.uploads.of(&hub).map(|one| one.number).collect();
            w.board.uploads.failed(numbers[0], 0);
            w.board.send_files();
            w.board.uploads.moved(numbers[1], 420);
            assert_eq!(w.board.asks.len(), 2);
            w.board.asks.clear();
            shot(&mut w, "56-uploads-top");
            w.panel_scroll = w.most_panel.get();
            shot(&mut w, "56-uploads");
            // The one that did not get there is sent again in its turn; one let go is no longer here.
            w.activate(Hit::UploadAgain(numbers[0]), false);
            w.activate(Hit::UploadStop(numbers[1]), false);
            assert!(matches!(
                w.board.asks.as_slice(),
                [Ask::Upload { number, .. }] if *number == numbers[0]
            ));
            w.board.asks.clear();
            w.board.uploads = crate::uploads::Uploads::default();
            // A file is asked about before it is gone for everyone.
            let id = task(&w, "p1");
            w.board.task_mut(id).unwrap().attachments = vec![planner::Attachment {
                id: "f1".into(),
                name: "Договор.pdf".into(),
                size: 10,
                mime: "application/pdf".into(),
                by: String::new(),
            }];
            w.activate(Hit::FileRemove(0), false);
            assert!(w.board.asks.is_empty() && w.focus == Some(Hit::DialogNo));
            shot(&mut w, "57-delete-file");
            w.activate(Hit::DialogYes, false);
            assert!(matches!(
                w.board.asks.as_slice(),
                [Ask::Remove { id, name }] if id == "f1" && name == "Договор.pdf"
            ));
            w.board.asks.clear();
            w.board.task_mut(id).unwrap().attachments.clear();
            // So is a comment: after No it is still there.
            let me = w.board.me.0.clone();
            w.board.comments.insert(
                id,
                vec![planner::Comment {
                    id: "c1".into(),
                    text: "Позвонить поставщику до обеда".into(),
                    by: me,
                    by_name: "Анна".into(),
                    agent: None,
                    created_ms: 0,
                    updated_ms: 0,
                }],
            );
            w.board.outbox.clear();
            w.activate(Hit::CommentRemove(0), false);
            shot(&mut w, "57-delete-comment");
            w.activate(Hit::DialogNo, false);
            assert!(w.board.outbox.is_empty() && w.board.comments[&id].len() == 1);
            w.activate(Hit::CommentRemove(0), false);
            assert!(w.board.outbox.is_empty() && w.focus == Some(Hit::DialogNo));
            w.activate(Hit::DialogYes, false);
            assert_eq!(
                w.board.outbox,
                [serde_json::json!({"t": "comment", "op": "delete", "id": "c1"})]
            );
            assert!(w.board.comments[&id].is_empty());
            w.board.outbox.clear();
            w.close_side(false);
            w.activate(Hit::CalPeriod(7), false);
            w.go(View::List(board));
            w.list_action(board, ListAction::Delete, false);
            w.focus = None;
            shot(&mut w, "14-delete-list");
            w.close_over(false);
            w.ask_clear_done(w.view);
            shot(&mut w, "15-clear-done");
            w.close_over(false);
            for (dialog, name) in [
                (Dialog::CreateView, "16-new-view"),
                (Dialog::NewColumn(board), "17-new-column"),
                (
                    Dialog::NewTask(Due {
                        day: today,
                        minute: None,
                    }),
                    "18-new-task",
                ),
                (Dialog::DeleteColumn(board, 0), "19-delete-column"),
            ] {
                w.dialog = Some(dialog);
                w.over = Some(Over::Dialog);
                w.error = Some((Edit::Dialog, "Type a name first"));
                shot(&mut w, name);
                w.close_over(false);
            }
            w.activate(Hit::HeadSpace(board), false);
            w.error = Some((Edit::Dialog, "Type a name first"));
            shot(&mut w, "20-space");
            w.managed_space =
                serde_json::json!({"space_id": "s", "name": "Пекарня", "lists": 2, "tasks": 6});
            w.dialog = Some(Dialog::DeleteSpace);
            w.dialog_sure = true;
            shot(&mut w, "21-delete-space");
            w.close_over(false);
            w.picker = Some(Picker::new(false, today, Some(570)));
            w.over = Some(Over::Picker);
            shot(&mut w, "22-date");
            w.close_over(false);
            w.draw(&g, false).unwrap();
            w.activate(Hit::FilterButton, false);
            shot(&mut w, "23-filter");
            w.close_over(false);
            let options = w.filter_options();
            let tagged = options.iter().position(|one| matches!(one, Narrow::Tag(_)));
            for index in [Some(1), tagged].into_iter().flatten() {
                w.activate(Hit::FilterButton, false);
                w.activate(Hit::Pop(index), false);
            }
            shot(&mut w, "23-filtered");
            w.clear_filters();
            {
                let id = list(&w, "b");
                let was = w.view;
                w.go(View::List(id));
                w.draw(&g, false).unwrap();
                w.activate(Hit::FilterButton, false);
                shot(&mut w, "23-filter-list");
                w.close_over(false);
                let look = w.look(id);
                w.activate(Hit::Look(BoardLook::Rows), false);
                let ids: Vec<String> = (w.board.tasks.iter().filter(|t| t.list == id && !t.done))
                    .map(|t| t.hub.clone())
                    .collect();
                for (n, hub) in ids.iter().enumerate().take(3) {
                    w.board.mark_priority(hub, Some(n as u8 % 2));
                }
                w.draw(&g, false).unwrap();
                w.activate(Hit::GroupButton, false);
                shot(&mut w, "48-groups");
                w.close_over(false);
                w.activate(Hit::OwnOrder, false);
                shot(&mut w, "48-sort-menu");
                w.activate(Hit::Pop(1), false);
                shot(&mut w, "48-sorted");
                w.activate(Hit::Look(BoardLook::Columns), false);
                shot(&mut w, "48-sorted-board");
                w.activate(Hit::Look(BoardLook::Rows), false);
                w.activate(Hit::OwnOrder, false);
                w.activate(Hit::Pop(0), false);
                for (index, name) in [
                    (1, "48-by-column"),
                    (2, "48-by-person"),
                    (3, "48-by-priority"),
                ] {
                    w.activate(Hit::GroupButton, false);
                    w.activate(Hit::Pop(index), false);
                    shot(&mut w, name);
                }
                w.activate(Hit::GroupButton, false);
                w.activate(Hit::Pop(0), false);
                assert!(w.groupings.is_empty());
                w.activate(Hit::Look(look), false);
                w.go(was);
            }
            w.board.feed = vec![planner::Note {
                text: "Ольга поручила вам задачу \u{ab}Ответить поставщику муки\u{bb}".into(),
                task: None,
                seen: false,
            }];
            w.over = Some(Over::Feed);
            shot(&mut w, "24-feed");
            let invite = |id: &str, place: &str, inviter: &str, board| crate::invites::Invite {
                id: id.into(),
                place: place.into(),
                board,
                owner: false,
                role: "editor".into(),
                inviter: inviter.into(),
            };
            w.board.invites.items = vec![
                invite(
                    "a",
                    "Ondaero Community",
                    "Александра Константинопольская",
                    false,
                ),
                invite("b", "Меню на февраль", "Ольга", true),
            ];
            w.board.invites.may_decline = true;
            w.show_feed();
            shot(&mut w, "24-invites");
            // What assistants ask to do: under the bell, in a window of its own, and with nothing left.
            let on = w.board.lists[0].hub.clone();
            let at = "2027-02-05T18:30:00.000Z";
            let asked = json!({"waiting": [
                {"id": "p1", "integration": {"name": "Claude Code"}, "tool": "update_task_preview", "state": "waiting",
                 "expires_at": at, "changes": [
                    {"title": "Ответить поставщику муки", "task_id": "t",
                     "before": {"due": null, "list_id": on, "status": "open", "assignee_ids": [],
                                "subtasks": [{"title": "Позвонить", "done": false}]},
                     "after": {"due": {"date": "2027-02-05", "time": "09:30"}, "list_id": on, "status": "done",
                               "assignee_ids": [w.board.me.0.clone()],
                               "subtasks": [{"title": "Позвонить", "done": true}]}},
                    {"title": "Проверить, что все счета за декабрь оплачены и разнесены по папкам поставщиков",
                     "before": {"note": "Коротко"}, "after": {"note": "Сверить с банком каждую строку, \
                      а расхождения записать в таблицу и сказать Ольге до конца недели"}}]},
                {"id": "p2", "integration": {"name": "Codex"}, "tool": "delete_task", "state": "waiting",
                 "expires_at": at, "changes": [{"title": "Старая витрина", "list": "Пекарня"}]}],
                "decided": [
                {"id": "p3", "integration": {"name": "Codex"}, "tool": "create_list", "state": "failed",
                 "expires_at": at, "changes": [{"title": "Склад"}], "error": {"message": "the space is gone"}}]});
            let number = w.board.approvals.ask();
            w.board.approvals.heard(number, &asked);
            w.show_feed();
            shot(&mut w, "24-asked-feed");
            w.activate(Hit::Approval(approvals_view::Press::Open), false);
            let number = w.board.approvals.ask();
            w.board.approvals.heard(number, &asked);
            shot(&mut w, "24-asked");
            w.scroll_by(-2000.0, false, false);
            shot(&mut w, "24-asked-end");
            w.scroll_by(2000.0, false, false);
            let no = Hit::Approval(approvals_view::Press::No(crate::people_files::key("p2")));
            w.activate(no, false);
            assert!(
                w.board.asks.iter().any(
                    |ask| matches!(ask, planner::Ask::Decide { id, yes: false } if id == "p2")
                )
            );
            let said = w.board.approvals.answered("p2", false, Err(0)).unwrap();
            w.approval_said(&said);
            shot(&mut w, "24-asked-failed");
            let number = w.board.approvals.ask();
            w.board.approvals.heard(number, &json!({}));
            w.asked.trouble = None;
            shot(&mut w, "24-asked-none");
            w.close_over(false);
            w.board.invites.items.clear();
            // An assistant's work in the open task: who has it, what it is stuck on, its checks and pages.
            let at = w
                .board
                .tasks
                .iter()
                .position(|t| !t.done && w.board.task_writable(t.id) && !t.hub.is_empty());
            let (id, hub) = (
                w.board.tasks[at.unwrap()].id,
                w.board.tasks[at.unwrap()].hub.clone(),
            );
            let (held, online) = (
                json!({"task_id": hub, "agent": {"id": "i", "name": "Claude Code"}, "blocked": true}),
                w.board.online,
            );
            w.board.hub_holder(&held);
            w.board.online = true;
            w.open_task(id, None);
            let number = w.board.work.ask(&hub);
            w.board.work.heard(number, &json!({
                "blocked": "нет доступа к почте поставщика", "acceptance": "Ответ отправлен, цена на муку записана в таблицу",
                "reports": [{"outcome": "partial", "agent": "Claude Code",
                             "summary": "Письмо написано и проверено. Отправить его без доступа к почте нельзя."}],
                "links": [{"url": "https://github.com/bakery/site/pull/12", "title": "Новые цены на сайте"}]}));
            shot(&mut w, "24-work");
            w.scroll_by(-700.0, false, false);
            w.panel_scroll = w.most_panel.get();
            shot(&mut w, "24-work-end");
            w.activate(Hit::WorkFree, false);
            w.activate(Hit::WorkLink(0), false);
            let asks = &w.board.asks;
            assert!(
                asks.iter()
                    .any(|ask| matches!(ask, planner::Ask::Free { task } if *task == hub))
            );
            assert!(
                asks.iter()
                    .any(|ask| matches!(ask, planner::Ask::Web(url) if url.ends_with("/12")))
            );
            // This person's own time: started here, going on, over the page, and what the week was made of.
            let clock = super::super::tasks_hub::now_ms();
            let time = |state: &str, since: i64| {
                json!({
                "now_ms": clock, "today_ms": 5_100_000, "days": [{"ms": 5_100_000}, {"ms": 9_000_000}],
                "current": if state.is_empty() { json!(null) } else {
                    json!({"task_id": hub, "title": "Ответить поставщику муки и согласовать цену на весь следующий квартал",
                           "state": state, "since_ms": since, "task_ms": 4_500_000})
                },
                "tasks": [{"task_id": hub, "ms": 4_500_000}],
                "pieces": [
                    {"id": "a", "task_id": hub, "title": "Ответить поставщику муки", "from_ms": since, "to_ms": null},
                    {"id": "b", "task_id": hub, "title": "Ответить поставщику муки", "from_ms": clock - 9_000_000, "to_ms": clock - 6_600_000},
                    {"id": "c", "task_id": "gone", "title": null, "from_ms": clock - 90_000_000, "to_ms": clock - 81_000_000}]})
            };
            let hear = |w: &mut TasksWindow, state: &str, since: i64| {
                let number = w.board.time.read().unwrap().number;
                assert!(w.board.time.heard(number, Ok(&time(state, since)), clock));
            };
            let last = |w: &TasksWindow| match w.board.asks.last() {
                Some(planner::Ask::Time(request)) => request.body.clone(),
                _ => None,
            };
            use time_view::Press as Timed;
            hear(&mut w, "", clock);
            w.scroll_by(-700.0, false, false);
            w.panel_scroll = w.most_panel.get();
            shot(&mut w, "25-time-start");
            w.activate(Hit::Time(Timed::Start), false);
            assert_eq!(last(&w), Some(json!({"action": "start", "task_id": hub})));
            w.board.time.busy = false;
            hear(&mut w, "running", clock - 60_000);
            w.panel_scroll = w.most_panel.get();
            shot(&mut w, "25-time-running");
            w.activate(Hit::Time(Timed::Now(crate::my_time::Do::Toggle)), false);
            assert_eq!(last(&w), Some(json!({"action": "pause"})));
            w.board.time.busy = false;
            hear(&mut w, "paused", clock);
            w.panel_scroll = w.most_panel.get();
            shot(&mut w, "25-time-paused");
            // Forgotten since the morning: asked before it stops, and a wrong answer says what is right.
            hear(&mut w, "running", clock - 5 * 3_600_000);
            w.activate(Hit::Time(Timed::Now(crate::my_time::Do::Stop)), false);
            assert_eq!(w.dialog, Some(Dialog::WorkedTime(true)));
            shot(&mut w, "25-time-forgotten");
            w.text = "7:00".into();
            w.activate(Hit::DialogYes, false);
            shot(&mut w, "25-time-wrong");
            w.text = "1:30".into();
            w.activate(Hit::DialogYes, false);
            assert_eq!(last(&w), Some(json!({"action": "stop", "minutes": 90})));
            w.board.time.busy = false;
            let was = w.view;
            w.close_side(false);
            w.go(View::MyDay);
            shot(&mut w, "25-time-day");
            w.activate(Hit::Time(Timed::Open), false);
            w.board.time.busy = false;
            hear(&mut w, "running", clock - 60_000);
            shot(&mut w, "25-time-pieces");
            let piece = crate::people_files::key("b");
            w.activate(Hit::Time(Timed::Remove(piece)), false);
            shot(&mut w, "25-time-remove");
            w.activate(Hit::Time(Timed::Sure(piece)), false);
            assert!(matches!(w.board.asks.last(),
                Some(planner::Ask::Time(one)) if one.method == "DELETE" && one.path.ends_with("/work/b")));
            w.close_over(false);
            w.board.time = crate::my_time::MyTime::default();
            w.go(was);
            w.board.hub_holder(&json!({"task_id": hub}));
            w.board.online = online;
            // What the task said before, and the bin.
            {
                use crate::past::Of;
                use past_view::Press as Was;
                let team = w.board.team;
                w.board.online = true;
                w.board.team.get_or_insert_default().task_past = true;
                let page = w.view;
                let id = w.board.task_by_hub(&hub).unwrap();
                w.open_task(id, None);
                shot(&mut w, "25-past-card");
                w.panel_scroll = w.most_panel.get();
                shot(&mut w, "25-past-line");
                w.activate(Hit::Past(Was::Task), false);
                shot(&mut w, "25-past-loading");
                w.board.past.failed = true;
                shot(&mut w, "25-past-failed");
                w.board.past.failed = false;
                let number = |w: &TasksWindow| match w.board.asks.last() {
                    Some(planner::Ask::Past(request)) => request.number,
                    _ => panic!("not asked"),
                };
                let long =
                    "Сначала позвонить на склад и узнать, сколько мешков осталось. ".repeat(6);
                let was = json!({"title": "Ответить поставщику", "note": long, "due_date": "2027-02-01", "due_time": "10:00",
                                 "subtasks": [{"id": "s", "title": "Цена за мешок", "done": true}], "assignee_ids": ["left"],
                                 "tags": [], "done": true});
                let task = json!({"version": 1, "title": "Ответить поставщику муки", "tags": []});
                let said = json!({"kept_days": 30, "task": task, "changes": [
                    {"id": "a", "at": "2027-01-01T10:00:00Z", "by_name": "Анна", "agent": "Claude", "was": was},
                    {"id": "b", "at": "2026-12-30T10:00:00Z", "by_name": null, "agent": null, "was": {"title": "Ответить поставщику муки"}}]});
                let n = number(&w);
                assert!(w.board.past.heard(n, Some(&said)));
                shot(&mut w, "25-past-changes");
                assert!(w.past_wheel(-10_000.0));
                shot(&mut w, "25-past-changes-end");
                w.activate(Hit::Past(Was::Close), false);
                assert_eq!(w.focus, Some(Hit::Past(Was::Task)));
                w.activate(Hit::Past(Was::Bin), false);
                assert_eq!(w.board.past.of, Some(Of::Bin));
                let n = number(&w);
                let bin = json!({"kept_days": 30, "tasks": [
                    {"id": "x", "title": "Купить дрожжи, соль и новую лопату для печи, а ещё мешки для мусора", "list_id": "none",
                     "deleted_at": "2027-01-01T10:00:00Z", "by_name": "Анна"}]});
                assert!(w.board.past.heard(n, Some(&bin)));
                shot(&mut w, "25-past-bin");
                w.activate(Hit::Past(Was::Back(crate::people_files::key("x"))), false);
                assert!(w.board.past.busy);
                w.close_over(false);
                // Its automations, those of the board around it, and what one asks for.
                {
                    use auto_view::Press as Auto;
                    w.board.team.get_or_insert_default().automations = true;
                    w.board.team.get_or_insert_default().account = true;
                    let id = w.board.task_by_hub(&hub).unwrap();
                    w.open_task(id, None);
                    w.panel_scroll = w.most_panel.get();
                    shot(&mut w, "25-auto-line");
                    w.activate(Hit::Auto(Auto::Task), false);
                    // For all there is: also an hour and an event of a calendar.
                    w.close_over(false);
                    w.activate(Hit::Auto(Auto::All), false);
                    let n = match w.board.asks.last() {
                        Some(planner::Ask::Rules(request)) => request.number,
                        _ => panic!("not asked"),
                    };
                    let event = json!({"rules": [{"id": "e", "version": 1, "name": "Итоги", "on": true, "scope": {"kind": "all"},
                        "when": {"kind": "calendar.event", "minutes": 10},
                        "do": [{"kind": "task", "title": "Записать итоги: {event}", "list_id": ""}]}]});
                    shot(&mut w, "25-auto-all-loading");
                    assert!(w.board.automations.heard(n, Some(&json!({"rules": []}))));
                    shot(&mut w, "25-auto-all-empty");
                    w.close_over(false);
                    w.activate(Hit::Auto(Auto::All), false);
                    let n = match w.board.asks.last() {
                        Some(planner::Ask::Rules(request)) => request.number,
                        _ => panic!("not asked"),
                    };
                    assert!(w.board.automations.heard(n, Some(&event)));
                    shot(&mut w, "25-auto-all-event");
                    w.close_over(false);
                    w.open_task(id, None);
                    w.activate(Hit::Auto(Auto::Task), false);
                    shot(&mut w, "25-auto-loading");
                    let n = match w.board.asks.last() {
                        Some(planner::Ask::Rules(request)) => request.number,
                        _ => panic!("not asked"),
                    };
                    assert!(w.board.automations.heard(n, Some(&json!({"rules": []}))));
                    shot(&mut w, "25-auto-empty");
                    w.activate(
                        Hit::Auto(Auto::Ready(crate::automations::Ready::Late)),
                        false,
                    );
                    let request = match w.board.asks.last() {
                        Some(planner::Ask::Rules(request)) => request.clone(),
                        _ => panic!("not made"),
                    };
                    assert_eq!(request.steps[0].method, "PUT");
                    let list = w.board.task(id).unwrap().list;
                    let list = w.board.list(list).unwrap().hub.clone();
                    let rule = |id: &str,
                                name: &str,
                                kind: &str,
                                place: &str,
                                more: serde_json::Value| {
                        let mut one = json!({"id": id, "version": 1, "name": name, "on": true, "paused": null,
                            "scope": {"kind": kind, "id": place}, "when": {"kind": "task.overdue"}, "if": [],
                            "do": [{"kind": "notify", "to": ["me"], "text": ""}], "except": [], "asks": [],
                            "allowed": false, "gone": false, "last": null});
                        for (key, value) in more.as_object().unwrap() {
                            one[key] = value.clone();
                        }
                        one
                    };
                    let said = json!({"limits": {"rules": 50}, "rules": [
                        rule("own", "Сообщать мне, когда задача просрочена", "task", &hub,
                            json!({"last": {"state": "done", "reason": null, "at": "2027-01-01T10:00:00Z"}})),
                        rule("asks", "Проверка готового", "list", &list, json!({"on": false, "asks": [0, 1],
                            "when": {"kind": "task.status", "others": true},
                            "if": [{"field": "status", "is": ["review", "testing"]}, {"field": "hot", "is": [true]}],
                            "do": [{"kind": "notify", "to": ["me", "assignees", "left"], "text": ""},
                                   {"kind": "priority", "value": "P0"}]})),
                        rule("stopped", "Когда задачу переместили", "all", "", json!({"on": false, "paused": "too_often",
                            "last": {"state": "failed", "reason": "no_column", "at": "2027-01-01T10:00:00Z"}})),
                    ]});
                    assert!(w.board.automations.heard(request.number, Some(&said)));
                    shot(&mut w, "25-auto-some");
                    let at = crate::people_files::key("asks");
                    w.activate(Hit::Auto(Auto::Turn(at)), false);
                    shot(&mut w, "25-auto-asks");
                    w.activate(Hit::Auto(Auto::Yes(at)), false);
                    assert!(matches!(w.board.asks.last(), Some(planner::Ask::Rules(one))
                        if one.steps[0].body.as_ref().is_some_and(|body| body["allow"] == true)));
                    w.activate(Hit::Auto(Auto::Close), false);
                    assert_eq!(w.focus, Some(Hit::Auto(Auto::Task)));
                }
                w.close_side(false);
                w.go(page);
                w.board.team = team;
                w.board.online = online;
            }
            // A task that comes again: the usual ones, every part of the rule, its last day, and what "done" says then.
            use repeat_view::Press as Again;
            {
                use crate::my_routine::Act;
                use routine_view::Press as Day;
                let was = w.view;
                w.close_side(false);
                w.go(View::MyDay);
                w.board.online = true;
                w.board.routine.welcome(&json!({"routine": null}));
                w.activate(Hit::Routine(Day::Open), false);
                shot(&mut w, "25-routine-how");
                let day = json!({"title": "Обед", "key": "c.1", "phase": "active", "at": clock - 60_000,
                                 "done": 3, "total": 8, "auto": true});
                w.board.routine.hear(&day);
                shot(&mut w, "25-routine-day");
                w.activate(Hit::Routine(Day::Now(Act::Later)), false);
                assert!(matches!(w.board.asks.last(),
                    Some(planner::Ask::Routine(one)) if one["op"] == "later" && one["key"] == "c.1"));
                shot(&mut w, "25-routine-sent");
                w.close_over(false);
                w.board.routine.hear(&day);
                shot(&mut w, "25-routine-bar");
                w.board.routine.hear(&json!({"phase": "asleep", "key": ""}));
                w.activate(Hit::Routine(Day::Open), false);
                shot(&mut w, "25-routine-rest");
                w.close_over(false);
                w.board.routine = Default::default();
                w.board.online = online;
                w.go(was);
            }
            w.board.team.as_mut().unwrap().task_repeats = true;
            let side = w.side;
            let of = |w: &TasksWindow| match w.side {
                Side::Task(id) => w.board.task(id).cloned().unwrap(),
                _ => unreachable!(),
            };
            if !matches!(w.side, Side::Task(_)) {
                let id = w.board.task_by_hub(&hub).unwrap();
                w.open_task(id, None);
            }
            w.set_due(None);
            shot(&mut w, "26-repeat-line");
            w.activate(Hit::Repeat(Again::Open), false);
            shot(&mut w, "26-repeat-none");
            w.activate(Hit::Repeat(Again::Usual(2)), false);
            assert_eq!(of(&w).due.map(|due| due.day), Some(now().day));
            shot(&mut w, "26-repeat-week");
            w.activate(Hit::Repeat(Again::Every(1)), false);
            let other = crate::again::weekday(now().day) % 7 + 1;
            w.activate(Hit::Repeat(Again::Day(other)), false);
            w.activate(Hit::Repeat(Again::Times), false);
            w.activate(Hit::Repeat(Again::Left(-1)), false);
            let rule = of(&w).repeat.unwrap();
            assert_eq!((rule.every, rule.days.len(), rule.left), (2, 2, Some(4)));
            shot(&mut w, "26-repeat-times");
            w.activate(Hit::Repeat(Again::Until), false);
            shot(&mut w, "26-repeat-last-day");
            w.activate(Hit::PickSave, false);
            assert_eq!(w.over, Some(Over::Repeat));
            let rule = of(&w).repeat.unwrap();
            assert!(rule.until.is_some() && rule.left.is_none());
            shot(&mut w, "26-repeat-until");
            w.close_over(false);
            shot(&mut w, "26-repeat-set");
            let one = of(&w);
            let words = finished_words(true, &one.title, one.next_due(now().day));
            w.toast = Some(words);
            shot(&mut w, "26-repeat-done");
            w.toast = None;
            w.activate(Hit::Repeat(Again::Open), false);
            w.activate(Hit::Repeat(Again::Off), false);
            assert_eq!(of(&w).repeat, None);
            w.close_over(false);
            if side != w.side {
                w.close_side(false);
            }
            // A space offered to this person, then one of theirs handed over.
            w.board.team.as_mut().unwrap().owner_offers = true;
            let me = w.board.me.0.clone();
            let space = w.board.shared_spaces()[0].id.clone();
            let offers = |w: &mut TasksWindow, offer: serde_json::Value| {
                let asked = w.board.invites.ask_offers();
                let me = w.board.me.0.clone();
                w.board.invites.offers_heard(asked, &json!([offer]), &me);
            };
            offers(
                &mut w,
                json!({"id": "o", "space_name": "Пекарня на Садовой", "from_id": "x", "from_name": "Ольга", "to_id": me}),
            );
            w.show_feed();
            shot(&mut w, "24-owner-asked");
            w.close_over(false);
            offers(&mut w, json!({}));
            w.open_hand_over(&space);
            w.activate(Hit::DialogPick(0), false);
            shot(&mut w, "26-hand-over");
            w.activate(Hit::DialogYes, false);
            shot(&mut w, "26-hand-over-untold");
            w.close_over(false);
            offers(
                &mut w,
                json!({"id": "g", "space_id": space, "from_id": me, "to_id": "x", "to_name": "Ольга",
                       "expires_ms": 1_799_000_000_000_i64}),
            );
            w.open_hand_over(&space);
            shot(&mut w, "26-offered");
            w.close_over(false);
            offers(&mut w, json!({}));
            // Its people: what one of them may do, taking them out, and an invitation nobody answered.
            w.board.team.as_mut().unwrap().space_journal = true;
            w.board.email_invites = true;
            w.open_team(list(&w, "b"), false, false);
            mailed_to(&mut w, "novaya.sotrudnitsa@pekarnya.example");
            shot(&mut w, "60-people");
            w.activate(Hit::TeamLine(1), false);
            shot(&mut w, "61-person");
            w.activate(Hit::MemberOut, false);
            shot(&mut w, "62-take-out");
            w.close_over(false);
            w.open_team(list(&w, "b"), false, false);
            mailed_to(&mut w, "novaya.sotrudnitsa@pekarnya.example");
            w.activate(Hit::TeamLine(2), false);
            shot(&mut w, "63-invited");
            w.close_over(false);
            let owner = std::mem::replace(&mut w.board.spaces[1].role, "viewer".into());
            w.open_team(list(&w, "b"), false, false);
            shot(&mut w, "64-people-viewer");
            w.close_over(false);
            w.board.spaces[1].role = owner;
            w.close_over(false);
            offers(&mut w, json!({}));
            w.activate(Hit::Search, false);
            w.text = "по".into();
            w.hover = Some(Hit::Found(task(&w, "p4")));
            shot(&mut w, "25-search");
            // What was written under tasks comes after them, and the arrows go through all of it.
            let (online, tasks) = (w.board.online, w.board.tasks.clone());
            w.board.online = true;
            let to = list(&w, "b");
            for n in 1..8 {
                w.board
                    .add(&format!("Поставка {n}"), to, 0, None, false)
                    .unwrap();
            }
            let ask = w.board.said.look("по", true).unwrap();
            let one = |id: &str, kind: &str, words: &str| json!({"id": id, "kind": kind, "task_id": "p4", "excerpt": words, "by": "Мария", "at": "2026-12-30T10:00:00Z"});
            let found = json!({"all_words": true, "more": true, "sources": [
                one("a", "comment", "Позвонили поставщику, привезут по вторникам и пятницам до восьми утра"),
                one("b", "report", "Проверено по списку: всё сходится"),
                json!({"id": "c", "kind": "comment", "task_id": "not here", "excerpt": "по", "at": ""}),
            ]});
            assert!(w.board.said.heard(ask.number, 200, &found));
            w.hover = None;
            w.focus = Some(Hit::SearchField);
            w.edit = Some(Edit::Search);
            shot(&mut w, "25-search-said");
            let mut seen = Vec::new();
            for _ in 0..200 {
                w.key(VK_DOWN.0, false, false);
                w.draw(&g, false).unwrap();
                let now = w.focus.unwrap();
                if seen.last() == Some(&now) {
                    break;
                }
                assert!(w.rect_of(now)[3] > 40.0, "{now:?} out of sight");
                seen.push(now);
            }
            assert!(
                seen.len() > 8 && seen.ends_with(&[Hit::FoundSaid(0), Hit::FoundSaid(1)]),
                "{seen:?}"
            );
            shot(&mut w, "25-search-said-end");
            // Only the list it was opened over: its tasks and what was written under them.
            assert!(seen.iter().any(|hit| matches!(hit, Hit::FoundList(_))));
            w.activate(Hit::SearchHere(true), false);
            assert_eq!((w.text.as_str(), w.edit), ("по", Some(Edit::Search)));
            shot(&mut w, "25-search-here");
            let here: Vec<Hit> = w.targets.borrow().iter().map(|(_, hit)| *hit).collect();
            assert!(
                !here
                    .iter()
                    .any(|hit| matches!(hit, Hit::FoundList(_) | Hit::FoundSaid(_)))
            );
            let View::List(open) = w.view else {
                panic!("{:?}", w.view)
            };
            let mine = here.iter().filter_map(|hit| match hit {
                Hit::Found(id) => Some(w.board.task(*id).unwrap().list),
                _ => None,
            });
            let mine: Vec<u32> = mine.collect();
            assert!(!mine.is_empty() && mine.iter().all(|list| *list == open));
            w.activate(Hit::SearchHere(false), false);
            (w.focus, w.edit) = (seen.last().copied(), None);
            w.draw(&g, false).unwrap();
            for _ in 0..seen.len() {
                w.key(VK_UP.0, false, false);
                w.draw(&g, false).unwrap();
            }
            assert_eq!(
                (w.focus, w.edit),
                (Some(Hit::SearchField), Some(Edit::Search))
            );
            w.activate(Hit::FoundSaid(1), false);
            assert_eq!((w.over, w.side), (None, Side::Task(task(&w, "p4"))));
            w.close_side(false);
            w.activate(Hit::Search, false);
            "молоко".chars().for_each(|c| w.typed(c));
            shot(&mut w, "25-search-none");
            w.close_over(false);
            (w.board.online, w.board.tasks) = (online, tasks);
            // A list left out of All tasks and another hidden, and what each menu says of them.
            use crate::visibility::{Kind as What, Switch, Visibility};
            w.board.seen = Some(Visibility::default());
            w.board.turn_seen(What::List, "b", Switch::InAll, false);
            w.board.turn_seen(What::List, "r", Switch::Hidden, true);
            w.go(View::All);
            shot(&mut w, "27-left-out");
            w.activate(Hit::InAllMenu, false);
            shot(&mut w, "27-what-to-show");
            w.close_over(false);
            w.menu_over = w.narrow();
            shot(&mut w, "27-menu");
            let under = w.rect_of(Hit::HiddenMenu);
            w.open_pop(PopKind::Hidden, under, None);
            shot(&mut w, "27-hidden");
            w.close_over(false);
            w.place = Some(Place {
                id: 0,
                name: "Сайт".into(),
                space: "gone".into(),
                space_name: "Пекарня на Садовой улице".into(),
            });
            w.toast = w.lost_words(0);
            shot(&mut w, "49-lost");
            w.toast = None;
            w.go(View::All);
            w.clear_filters();
            w.activate(Hit::Scope(2), true);
            w.filter = Filter::Open;
            shot(&mut w, "50-narrowed");
            w.activate(Hit::CreateView, true);
            shot(&mut w, "51-save-view");
            w.dialog_yes();
            shot(&mut w, "52-view");
            w.activate(Hit::Gear, true);
            shot(&mut w, "53-view-menu");
            w.close_over(false);
            w.toast = None;
            w.saved.clear();
            w.go(View::All);
            w.clear_filters();
            w.close_over(false);
        }
        pictures::display(None, false);
        assert!(!pictures::contrast());
        nav::set_dark(None);
        super::super::ru::choose(crate::settings::Language::System);
    }

    // What is hidden leaves the menu and All tasks, and comes back. Its pictures are looked at.
    #[test]
    #[ignore = "needs a desktop: ONDAERO_TEST_HOME"]
    fn what_is_hidden_goes_and_comes_back() {
        use crate::win::shelf::tests::{picture, run_for};
        use crate::win::{App, with_app};
        use serde_json::json;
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
        let hwnd = with_app(|app| app.tasks_window.as_ref().unwrap().hwnd).unwrap();
        let shot = |name: &str| {
            with_app(App::draw_tasks);
            run_for(500);
            picture(name, hwnd);
        };
        let mut lists =
            vec![json!({"id": "p", "name": "Дом", "space_id": "home", "default": true})];
        let mut spaces = vec![json!({"id": "home", "name": "Личное", "role": "owner"})];
        for (id, name, role) in [
            ("a", "Пекарня", "owner"),
            ("b", "PIXEL", "editor"),
            ("c", "По кайфу", "editor"),
            ("d", "Поставщик муки и дрожжей для пекарни", "viewer"),
        ] {
            spaces.push(json!({"id": id, "name": name, "role": role}));
            for (n, list) in ["IT", "Склад", "Реклама"].iter().enumerate() {
                lists.push(json!({"id": format!("{id}{n}"), "name": list, "space_id": id}));
            }
        }
        let welcome = json!({
            "t": "welcome",
            "me": {"person_id": "anna", "name": "Анна"},
            "team_capabilities": {"team": true, "navigation": true, "space_manage": true, "visibility": true},
            "navigation": {"spaces": [], "pinned_spaces": [], "pinned_lists": [], "remember_open": false},
            "spaces": spaces, "lists": lists, "members": [],
            "tasks": [{"id": "t", "title": "Настроить принтер", "done": false, "list_id": "c0", "updated_ms": 5},
                {"id": "u", "title": "Заказать муку", "done": false, "list_id": "a0", "updated_ms": 5},
                {"id": "v", "title": "Купить лампу", "done": false, "list_id": "p", "updated_ms": 5}]
        });
        with_app(|app| app.tasks_heard(&welcome));
        let choose = |w: &mut TasksWindow, words: &str| {
            let kind = w.pop.clone().unwrap().kind;
            let items = w.pop_items(&kind, lang(), true);
            let at = items.iter().position(|i| i.0.trim() == tr(words)).unwrap();
            w.pick(at);
        };
        let seen = |w: &TasksWindow| -> Vec<String> {
            let today = now().day;
            let all = w.board.tasks_in(View::All, today).into_iter();
            let mut all: Vec<String> = all
                .filter(|t| w.visible_task(t, today))
                .map(|t| t.title.clone())
                .collect();
            all.sort();
            all
        };
        let in_menu = |w: &TasksWindow, hit: Hit| w.targets.borrow().iter().any(|t| t.1 == hit);
        let mut it = 0;
        window(&mut |w| {
            it = w.board.lists.iter().find(|l| l.hub == "c0").unwrap().id;
            w.activate(Hit::Nav(View::All), false);
            w.activate(Hit::Workspace(2), false);
            assert_eq!(seen(w).len(), 3);
        });
        shot("v1-all");
        window(&mut |w| {
            assert!(!in_menu(w, Hit::HiddenMenu));
            w.activate(Hit::WorkspaceMenu(2), false);
        });
        shot("v2-space-menu");
        window(&mut |w| {
            w.close_over(false);
            w.open_pop(PopKind::ListMenu(it), [60.0, 400.0, 0.0, 0.0], None);
        });
        shot("v3-list-menu");
        window(&mut |w| {
            choose(w, "Leave out of All tasks");
            assert_eq!(seen(w), ["Заказать муку", "Купить лампу"]);
        });
        shot("v4-left-out");
        window(&mut |w| {
            assert!(in_menu(w, Hit::Nav(View::List(it))));
            w.activate(Hit::InAllMenu, false);
        });
        shot("v5-what-to-show");
        window(&mut |w| {
            choose(w, "Пекарня");
            assert_eq!(seen(w), ["Купить лампу"]);
            assert!(matches!(w.pop.as_ref().unwrap().kind, PopKind::InAll));
            choose(w, "Пекарня");
            w.close_over(false);
            w.open_pop(PopKind::ListMenu(it), [60.0, 400.0, 0.0, 0.0], None);
            choose(w, "Hide from me");
        });
        shot("v6-list-hidden");
        window(&mut |w| {
            assert!(!in_menu(w, Hit::Nav(View::List(it))));
            assert!(in_menu(w, Hit::HiddenMenu));
            let at = w.board.shared_spaces().iter().position(|s| s.id == "a");
            w.activate(Hit::WorkspaceMenu(at.unwrap()), false);
            choose(w, "Hide from me");
            assert_eq!(seen(w), ["Купить лампу"]);
            w.activate(Hit::HiddenMenu, false);
        });
        shot("v7-hidden-menu");
        window(&mut |w| {
            w.pick(0);
            assert_eq!(seen(w), ["Заказать муку", "Купить лампу"]);
            w.activate(Hit::HiddenMenu, false);
            w.pick(0);
            // Left out of All tasks before it was hidden: so it is still.
            assert!(!w.board.in_all(it));
            assert_eq!(w.board.hidden_ones().1.len(), 0);
        });
        shot("v8-back");
        window(&mut |w| assert!(!in_menu(w, Hit::HiddenMenu)));
        crate::win::APP.with(|slot| slot.borrow_mut().take());
    }

    // Spaces pinned, moved and folded, a board pinned at the top and found by its space. Its pictures are looked at.
    #[test]
    #[ignore = "needs a desktop: ONDAERO_TEST_HOME"]
    fn the_own_menu_pins_and_folds() {
        use crate::win::shelf::tests::{picture, run_for};
        use crate::win::{App, with_app};
        use serde_json::json;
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
        let hwnd = with_app(|app| app.tasks_window.as_ref().unwrap().hwnd).unwrap();
        let shot = |name: &str| {
            with_app(App::draw_tasks);
            run_for(500);
            picture(name, hwnd);
        };
        let mut lists =
            vec![json!({"id": "p", "name": "Дом", "space_id": "home", "default": true})];
        let mut spaces = vec![json!({"id": "home", "name": "Личное", "role": "owner"})];
        for (id, name, role) in [
            ("a", "Пекарня", "owner"),
            ("b", "PIXEL", "editor"),
            ("c", "По кайфу", "editor"),
            ("d", "Поставщик муки и дрожжей для пекарни", "viewer"),
        ] {
            spaces.push(json!({"id": id, "name": name, "role": role}));
            for (n, list) in ["IT", "Склад", "Реклама"].iter().enumerate() {
                lists.push(json!({"id": format!("{id}{n}"), "name": list, "space_id": id}));
            }
        }
        let welcome = json!({
            "t": "welcome",
            "me": {"person_id": "anna", "name": "Анна"},
            "team_capabilities": {"team": true, "navigation": true, "space_manage": true},
            "navigation": {"spaces": [], "pinned_spaces": [], "pinned_lists": [], "remember_open": false},
            "spaces": spaces, "lists": lists, "members": [],
            "tasks": [{"id": "t", "title": "Настроить принтер", "done": false, "list_id": "c0", "updated_ms": 5}]
        });
        with_app(|app| app.tasks_heard(&welcome));
        shot("m1-folded");
        let names = |w: &TasksWindow| -> Vec<String> {
            w.board
                .shared_spaces()
                .iter()
                .map(|s| s.name.clone())
                .collect()
        };
        let choose = |w: &mut TasksWindow, words: &str| {
            let kind = w.pop.clone().unwrap().kind;
            let items = w.pop_items(&kind, lang(), true);
            let at = items.iter().position(|i| i.0 == tr(words)).unwrap();
            w.pick(at);
        };
        let mut it = 0;
        window(&mut |w| {
            // PIXEL at the top, and По кайфу over Пекарня.
            assert!(names(w).iter().all(|n| !n.is_empty()));
            w.activate(Hit::WorkspaceMenu(1), false);
        });
        shot("m2-space-menu");
        window(&mut |w| {
            choose(w, "Pin at the top");
            assert_eq!(names(w)[0], "PIXEL");
            w.activate(Hit::WorkspaceMenu(2), false);
            choose(w, "Move up");
            assert_eq!(names(w)[..3], ["PIXEL", "По кайфу", "Пекарня"]);
            assert_eq!(w.focus, Some(Hit::WorkspaceMenu(1)));
            it = w.board.lists.iter().find(|l| l.hub == "c0").unwrap().id;
            w.board.pin_list(it);
            w.activate(Hit::Nav(View::List(it)), false);
            // Opened from the top, its space stays folded.
            assert!(!w.space_open_now("c"));
        });
        shot("m3-pinned");
        window(&mut |w| {
            w.activate(Hit::Workspace(1), false);
            w.activate(Hit::SpacesMenu, false);
        });
        shot("m4-open");
        window(&mut |w| {
            choose(w, "Remember open spaces");
            w.activate(Hit::SpacesMenu, false);
        });
        shot("m6-remembered");
        window(&mut |w| {
            w.close_over(false);
            w.activate(Hit::Search, false);
            for c in "кайфу it".chars() {
                w.typed(c);
            }
        });
        shot("m5-search");
        window(&mut |w| {
            w.finish_edit(true);
            assert_eq!(w.view, View::List(it));
            // The next start with the same person: as they were left.
            w.turned.clear();
            w.menu_of = None;
            w.menu_came();
            assert!(w.space_open_now("c") && !w.space_open_now("a"));
            w.activate(Hit::FoldAll, false);
            assert!(!w.space_open_now("c"));
        });
    }

    // What a newcomer meets: a day with overdue tasks, a list to look at only, dates, deletes, an invitation, a narrow
    // window without the hub. Its pictures are looked at.
    #[test]
    #[ignore = "needs a desktop: ONDAERO_TEST_HOME"]
    fn the_tasks_window_explains_itself() {
        use crate::win::shelf::tests::{picture, run_for};
        use crate::win::{App, with_app};
        use serde_json::json;
        use windows::Win32::UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOMOVE, SetWindowPos};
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
        let (mut mine, mut team, mut seen) = (0, 0, 0);
        window(&mut |w| {
            let b = w.board_mut();
            b.online = true;
            b.email_invites = true;
            b.team = Some(planner::TeamCapabilities {
                team: true,
                board_columns: true,
                board_invites: true,
                space_manage: true,
                invite_email: true,
                ..Default::default()
            });
            b.me = ("anna".into(), "Анна".into());
            b.hub_space(&json!({"id": "home", "name": "Личное", "role": "owner"}));
            b.hub_space(&json!({"id": "s", "name": "Пекарня", "role": "owner"}));
            b.hub_space(&json!({"id": "v", "name": "Поставщик", "role": "viewer"}));
            b.hub_list(&json!({"id": "p", "name": "Дом", "space_id": "home", "default": true}));
            b.hub_list(&json!({"id": "b", "name": "Сайт", "space_id": "s"}));
            b.hub_list(&json!({"id": "c", "name": "Рецепты", "space_id": "s"}));
            b.hub_list(&json!({"id": "l", "name": "Поставки муки", "space_id": "v"}));
            let of = |b: &Board, hub: &str| b.lists.iter().find(|l| l.hub == hub).unwrap().id;
            (mine, team, seen) = (of(b, "p"), of(b, "b"), of(b, "l"));
            let due = |ahead| {
                Some(Due {
                    day: today.add(ahead),
                    minute: None,
                })
            };
            b.add("Оплатить аренду", mine, 0, due(-2), false).unwrap();
            b.add("Позвонить мастеру", mine, 0, due(0), false).unwrap();
            for name in ["Заказать муку", "Помыть витрину"] {
                let id = b.add(name, team, 0, None, false).unwrap();
                b.task_mut(id).unwrap().done = true;
            }
            b.add("Обновить меню", team, 0, due(1), false).unwrap();
            // From the hub: a viewer adds none, and one the hub was not told of is let go at the next sync.
            let clock = planner::Clock {
                at_of: &|_| None,
                ms_of: &|_| None,
                today,
            };
            b.hub_task(
                &json!({"id": "k", "list_id": "l", "title": "Мешки по 50 кг",
                        "due_date": today.add(3).key(), "updated_ms": 1}),
                &clock,
            );
            w.go(View::MyDay);
        });
        let hwnd = with_app(|app| app.tasks_window.as_ref().unwrap().hwnd).unwrap();
        let size = |wide: i32, high: i32| unsafe {
            SetWindowPos(hwnd, None, 0, 0, wide, high, SWP_NOMOVE | SWP_NOACTIVATE).unwrap();
        };
        let shot = |name: &str| {
            with_app(App::draw_tasks);
            run_for(500);
            picture(name, hwnd);
        };
        size(1180, 760);
        run_for(400);
        shot("c1-my-day");
        window(&mut |w| {
            assert_eq!(w.board.due_unpicked(today), (1, 1));
            assert!(w.rect_of(Hit::Suggest)[2] > 0.0);
            w.go(View::List(seen));
        });
        with_app(App::draw_tasks);
        window(&mut |w| {
            assert_eq!(w.rect_of(Hit::Quick)[2], 0.0, "no field where none may add");
            let id = w.board.tasks.iter().find(|t| t.list == seen).unwrap().id;
            w.activate(Hit::Check(id), false);
            assert!(!w.board.task(id).unwrap().done && w.toast.is_some());
        });
        shot("c2-view-only");
        // The date: a day pressed, a time typed.
        window(&mut |w| {
            w.go(View::List(mine));
            let id = w
                .board
                .tasks
                .iter()
                .find(|t| t.title == "Позвонить мастеру")
                .unwrap()
                .id;
            w.open_task(id, None);
            w.picker = Some(Picker::new(false, today, None));
            w.over = Some(Over::Picker);
            w.focus = Some(Hit::PickSave);
        });
        shot("c3-date");
        window(&mut |w| {
            w.activate(Hit::PickMonth(true), false);
            w.activate(Hit::PickDate(today.add(9).number()), false);
            w.activate(Hit::PickTime, false);
            for c in "25:00".chars() {
                w.typed(c);
            }
            w.activate(Hit::PickSave, false);
            assert!(
                w.over.is_some() && w.error.is_some(),
                "a wrong time is kept back"
            );
        });
        shot("c4-wrong-time");
        window(&mut |w| {
            w.caret.place(&w.text, 0, false);
            w.caret.place(&w.text, w.text.len(), true);
            for c in "930".chars() {
                w.typed(c);
            }
        });
        shot("c5-time");
        window(&mut |w| {
            w.key(VK_RETURN.0, false, false);
            assert!(w.over.is_none());
            let Side::Task(id) = w.side else { panic!() };
            let due = w.board.task(id).unwrap().due.unwrap();
            assert_eq!((due.day, due.minute), (today.add(9), Some(570)));
            // The arrows go over the days.
            w.picker = Some(Picker::new(false, today, Some(570)));
            w.over = Some(Over::Picker);
            w.key(VK_DOWN.0, false, false);
            w.key(VK_LEFT.0, false, false);
            let day = today.add(6);
            assert_eq!(w.picker.unwrap().day, day);
            assert_eq!(w.focus, Some(Hit::PickDate(day.number())));
            w.key(VK_NEXT.0, false, false);
            w.key(VK_PRIOR.0, false, false);
            assert_eq!(
                w.picker.unwrap().month,
                day.a_month_on(true).a_month_on(false)
            );
            w.picker.as_mut().unwrap().go(day);
            w.focus = Some(Hit::PickDate(day.number()));
        });
        run_for(100);
        window(&mut |w| {
            // The days are one stop of Tab, and Enter on the chosen one keeps it.
            let stops = w.focusable();
            let days = stops.iter().filter(|h| matches!(h, Hit::PickDate(_)));
            assert_eq!(days.count(), 1, "{stops:?}");
            w.key(VK_TAB.0, false, false);
            assert_eq!(w.focus, Some(Hit::PickMinute(-15)));
            w.key(VK_TAB.0, true, false);
            w.key(VK_RETURN.0, false, false);
            assert!(w.over.is_none());
            let Side::Task(id) = w.side else { panic!() };
            let due = w.board.task(id).unwrap().due.unwrap();
            assert_eq!((due.day, due.minute), (today.add(6), Some(570)));
            w.close_over(false);
            w.close_side(false);
            // Clearing asks first, and only then clears.
            w.go(View::List(team));
            w.ask_clear_done(w.view);
            assert_eq!(w.dialog, Some(Dialog::ClearDone(View::List(team))));
            assert_eq!(w.board.tasks_of(team), 3);
        });
        shot("c6-clear");
        window(&mut |w| {
            w.activate(Hit::DialogYes, false);
            assert_eq!(w.board.tasks_of(team), 1);
        });
        shot("c7-undo");
        window(&mut |w| {
            assert!(w.undo());
            w.list_action(team, ListAction::Delete, false);
        });
        shot("c8-delete-list");
        window(&mut |w| {
            w.close_over(false);
            assert!(w.board.list(team).is_some());
            w.open_team(team, false, true);
        });
        shot("c9-invite");
        window(&mut |w| {
            assert_eq!(w.rect_of(Hit::SendInvite)[2], 0.0);
            w.start_edit(Edit::InviteEmail(team), "olga@example.test".into());
        });
        shot("c10-invite-ready");
        window(&mut |w| {
            assert!(w.rect_of(Hit::SendInvite)[2] > 0.0);
            w.close_over(false);
            w.board_mut().online = false;
        });
        size(620, 640);
        run_for(400);
        window(&mut |w| {
            assert!(w.narrow());
            // The lists are in the drawer there, and nowhere before it is opened.
            assert_eq!(w.rect_of(Hit::Nav(View::List(team)))[2], 0.0);
            w.menu_over = true;
            w.hover = Some(Hit::Nav(View::List(team)));
        });
        shot("c11-narrow");
        window(&mut |w| {
            assert!(w.rect_of(Hit::Nav(View::List(team)))[2] > 0.0);
            w.go(View::All);
        });
        shot("c12-narrow-all");
        window(&mut |w| {
            let id = w.board.tasks.iter().find(|t| t.list == team).unwrap().id;
            w.open_task(id, None);
        });
        shot("c13-narrow-task");
        size(1180, 760);
        window(&mut |w| {
            w.close_side(false);
            w.board_mut().online = true;
            w.theme_dark = Some(false);
            w.go(View::MyDay);
        });
        shot("c14-light");
        window(&mut |w| {
            w.picker = Some(Picker::new(false, today, None));
            w.over = Some(Over::Picker);
        });
        shot("c15-light-date");
        window(&mut |w| {
            w.close_over(false);
            w.go(View::List(team));
            w.ask_clear_done(w.view);
        });
        shot("c16-light-clear");
        window(&mut |w| w.activate(Hit::DialogYes, false));
        shot("c17-light-undo");
    }

    // Requires Windows Desktop composition. No live hub or profile writes.
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn render_team_and_settings() -> windows::core::Result<()> {
        use crate::win;
        use serde_json::json;
        unsafe {
            win::RoInitialize(win::RO_INIT_SINGLETHREADED)?;
        }
        let _queue = unsafe {
            win::CreateDispatcherQueueController(win::DispatcherQueueOptions {
                dwSize: size_of::<win::DispatcherQueueOptions>() as u32,
                threadType: win::DQTYPE_THREAD_CURRENT,
                apartmentType: win::DQTAT_COM_STA,
            })?
        };
        let g = Graphics::new(win::Compositor::new()?)?;
        for scale in [1., 1.25, 1.5, 2.] {
            let fonts = nav::Fonts::new(&g, scale)?;
            for symbol in SYMBOLS {
                let text = fonts
                    .list_glyph(&g, symbol.trim(), scale)
                    .unwrap_or_else(|| panic!("{symbol} exceeds the navigation slot at {scale}"));
                assert!(text.width > 0. && text.height <= 34. * scale);
            }
        }
        let hwnd = unsafe { win::main_window_handle()? };
        let root = g.compositor.CreateContainerVisual()?;
        let mut b = Board::empty();
        b.online = true;
        b.email_invites = true;
        b.team = Some(planner::TeamCapabilities {
            team: true,
            board_columns: true,
            board_invites: true,
            space_manage: true,
            invite_email: true,
            ..Default::default()
        });
        b.me = ("owner".into(), "Alex".into());
        b.hub_space(&json!({"id":"home","name":"Home","role":"owner"}));
        b.hub_space(&json!({"id":"s","name":"Studio","role":"owner"}));
        b.hub_list(&json!({"id":"p","name":"Tasks","space_id":"home","default":true}));
        b.hub_list(&json!({"id":"b","name":"Launch","space_id":"s"}));
        let id = b.lists.iter().find(|l| l.hub == "b").unwrap().id;
        for i in 0..24 {
            b.members.push(planner::Member {
                space: if i < 12 { "s" } else { "home" }.into(),
                person: i.to_string(),
                name: format!("Person {i}"),
                role: "editor".into(),
            });
        }
        // Opening from the island must use the hub ID, even for identical titles.
        let first = b.add("Same title", id, 0, None, false).unwrap();
        let second = b.add("Same title", id, 0, None, false).unwrap();
        b.task_mut(first).unwrap().hub = "first".into();
        b.task_mut(second).unwrap().hub = "second".into();
        let mut w = TasksWindow::new(hwnd, &g, b, &root)?;
        let personal = w.board.lists.iter().find(|l| l.hub == "p").unwrap().id;
        w.size = (1440, 900);
        w.go(View::List(personal));
        assert_eq!(w.look(personal), BoardLook::Rows);
        w.draw(&g, false)?;
        let plain = w.rect_of(Hit::Nav(View::List(personal)));
        let nested = w.rect_of(Hit::Nav(View::List(id)));
        let saved = w.board.lists.clone();
        for list in &mut w.board.lists {
            list.name.insert_str(
                0,
                if list.id == personal {
                    "💻 "
                } else {
                    "🚀 "
                },
            );
        }
        w.draw(&g, false)?;
        assert_eq!(w.rect_of(Hit::Nav(View::List(personal))), plain);
        assert_eq!(w.rect_of(Hit::Nav(View::List(id))), nested);
        w.collapsed = true;
        w.draw(&g, false)?;
        // Folded, the page has the rail's room.
        assert_eq!(w.menu_width(), 0.);
        assert_eq!(w.rect_of(Hit::Nav(View::List(id)))[2], 0.);
        assert!(w.rect_of(Hit::Collapse)[2] > 0.);
        w.collapsed = false;
        w.board.lists = saved;
        w.draw(&g, false)?;
        let switches = [BoardLook::Rows, BoardLook::Columns, BoardLook::Calendar];
        let positions = switches.map(|look| w.rect_of(Hit::Look(look)));
        assert!(positions.iter().all(|r| r[2] > 0.0));
        w.activate(Hit::Look(BoardLook::Columns), true);
        assert_eq!(w.board_shown(), Some(personal));
        w.draw(&g, false)?;
        assert_eq!(positions, switches.map(|look| w.rect_of(Hit::Look(look))));
        assert!(w.board.list(personal).unwrap().columns.is_empty());
        w.go(View::List(id));
        assert_eq!(w.look(id), BoardLook::Rows);
        w.go(View::List(personal));
        assert_eq!(w.look(personal), BoardLook::Columns);
        w.activate(Hit::Look(BoardLook::Rows), true);
        assert!(w.board_shown().is_none());
        w.go(View::List(id));
        // Its name is changed where it is read: Enter and a click elsewhere keep it, Esc and no name don't.
        w.draw(&g, false)?;
        assert!(w.rect_of(Hit::HeadName(id))[2] > 0.);
        let name = |w: &TasksWindow| w.board.list(id).unwrap().name.clone();
        for (typed, enter, kept) in [
            ("Launch day", true, "Launch day"),
            ("  Launch ", false, "Launch"),
            ("", false, "Launch"),
        ] {
            w.activate(Hit::HeadName(id), false);
            assert_eq!(w.edit, Some(Edit::HeadName(id)));
            w.text = typed.into();
            w.draw(&g, false)?;
            if enter {
                w.commit();
            } else {
                w.finish_edit(true);
            }
            assert_eq!(name(&w), kept);
            assert!(w.edit.is_none());
        }
        w.activate(Hit::HeadName(id), false);
        w.text = "Not this".into();
        w.key(VK_ESCAPE.0, false, false);
        assert_eq!(name(&w), "Launch");
        // The workspace's, by its owner alone.
        w.activate(Hit::HeadSpace(id), false);
        assert_eq!(w.dialog, Some(Dialog::ManageSpace));
        assert_eq!(w.text, "Studio");
        w.close_over(false);
        assert!(w.space_renamable(personal).is_none());
        let original = w.board.clone();
        for i in 0..8 {
            assert!(w.board.add_column(id, &format!("Column {i}")));
        }
        w.activate(Hit::Look(BoardLook::Columns), true);
        for width in [760, 1024, 1440] {
            w.size = (width, 800);
            w.pan.set(0.);
            w.draw(&g, false)?;
            let strip = w.strip.get();
            assert!(strip.limit > 0.);
            let first = w.rect_of(Hit::Column(0));
            assert!(first[2] > 0.);
            w.pointer(first[0] as i32 + 10, first[1] as i32 + 20, false);
            assert!(w.wheel(120, true, false));
            assert!(w.wheel(-120, false, true));
            w.draw(&g, false)?;
            let thumb = w.rect_of(Hit::Thumb);
            let (x, y) = (thumb[0] as i32 + 2, thumb[1] as i32 + 2);
            w.press(x, y);
            w.pointer(width as i32, y, true);
            w.release(width as i32, y);
            w.draw(&g, false)?;
            assert_eq!(w.pan.get(), strip.limit);
            let last = w.rect_of(Hit::Column(7));
            assert_eq!(last[1], first[1]);
            assert!((last[2] - first[2]).abs() < 0.01);
            assert!(w.key(VK_LEFT.0, false, false));
            assert!(w.pan.get() < strip.limit);
        }
        // A tall column can scroll while a shorter neighbour remains reachable.
        for i in 0..15 {
            w.board
                .add(&format!("Card {i}"), id, 0, None, false)
                .unwrap();
        }
        w.pan.set(0.);
        w.draw(&g, false)?;
        let second_col = w.rect_of(Hit::Column(1));
        assert!(w.wheel(-120, false, false));
        w.draw(&g, false)?;
        assert_eq!(w.pan.get(), 0.);
        assert_eq!(w.rect_of(Hit::Column(1)), second_col);
        assert!(w.wheel(120, false, false));
        // A finger on the page drags it, and not what is under it: as far as it goes itself.
        let w_at = (second_col[0] + 20.0, second_col[1] + 80.0);
        let pan = |begins, by| super::super::touch::Pan {
            begins,
            at: (w_at.0 as i32, w_at.1 as i32),
            by,
        };
        let before = w.scroll;
        assert!(w.finger_pans(w_at.0 as i32, w_at.1 as i32));
        assert!(!w.finger(pan(true, (0, 0))));
        assert!(w.finger(pan(false, (0, -20))));
        assert_eq!(w.scroll, before + 20.0);
        assert!(w.finger(pan(false, (0, 20))));
        assert_eq!((w.scroll, w.edit, w.pressed), (before, None, None));
        // Sideways, a board; its scroll bar goes with the finger itself.
        assert!(w.finger(pan(false, (-30, 0))) && w.pan.get() == 30.0);
        assert!(w.finger(pan(false, (30, 0))) && w.pan.get() == 0.0);
        let thumb = w.rect_of(Hit::Thumb);
        assert!(!w.finger_pans(thumb[0] as i32 + 2, thumb[1] as i32 + 2));
        w.draw(&g, false)?;
        // The gear sets the page in sight, and never opens the app's settings.
        w.activate(Hit::Gear, false);
        assert!(!w.wants_settings);
        w.draw(&g, false)?;
        assert_eq!(w.over, Some(Over::Pop));
        let pick = |w: &TasksWindow, action: PageAction| {
            let found = w.page_actions().iter().position(|(_, a, _)| *a == action);
            Hit::Pop(found.expect("offered"))
        };
        let shown = w.board.shows_done();
        w.activate(pick(&w, PageAction::ShowDone), false);
        // Of this page alone.
        assert_eq!(w.board.shows_done(), !shown);
        w.go(View::All);
        assert_eq!(w.board.shows_done(), shown);
        w.go(View::List(id));
        assert_eq!(w.board.shows_done(), !shown);
        w.set_page_done(shown);
        w.activate(Hit::Gear, false);
        w.activate(pick(&w, PageAction::List(ListAction::Rename)), false);
        assert_eq!(w.edit, Some(Edit::HeadName(id)));
        w.activate(Hit::EditCancel, false);
        // A task is written above the cards and is then the first of them, with the buttons alone.
        w.activate(Hit::QuickColumn(0), false);
        w.draw(&g, false)?;
        let field = w.rect_of(Hit::QuickColumn(0));
        let newest = w.board.tasks.last().unwrap().id;
        assert!(field[2] > 0. && field[1] < w.rect_of(Hit::Row(newest))[1]);
        let click = |w: &mut TasksWindow, hit: Hit| {
            let b = w.rect_of(hit);
            assert!(b[2] > 0., "{hit:?}");
            let (x, y) = ((b[0] + b[2] / 2.) as i32, (b[1] + b[3] / 2.) as i32);
            w.press(x, y);
            w.release(x, y);
        };
        click(&mut w, Hit::EditSave);
        assert!(matches!(w.error, Some((Edit::QuickColumn(0), _))));
        w.text = "On top".into();
        click(&mut w, Hit::QuickColumn(0));
        assert_eq!(w.text, "On top", "a click in the field leaves its words");
        click(&mut w, Hit::EditSave);
        let added = w.board.tasks.last().unwrap().id;
        assert_eq!(w.board.task(added).unwrap().title, "On top");
        w.draw(&g, false)?;
        assert!(w.rect_of(Hit::Row(added))[1] < w.rect_of(Hit::Row(newest))[1]);
        click(&mut w, Hit::EditCancel);
        assert!(w.edit.is_none());
        w.board.tasks.retain(|t| t.id != added);
        // A column, too, by its button; cancelled, there is none.
        let columns = |w: &TasksWindow| w.board.list(id).unwrap().columns.len();
        let had = columns(&w);
        for (end, more) in [(Hit::EditCancel, 0), (Hit::EditSave, 1)] {
            w.activate(Hit::AddColumn, false);
            w.text = "Extra".into();
            w.draw(&g, false)?;
            click(&mut w, end);
            assert_eq!(columns(&w), had + more);
            assert!(w.edit.is_none());
        }
        assert!(w.board.delete_column(id, had).is_some());
        // Two clicks on a column's name rename it; one does not.
        w.pan.set(0.);
        w.draw(&g, false)?;
        let name = w.board.list(id).unwrap().columns[0].name.clone();
        let head = w.rect_of(Hit::ColumnHead(0));
        let (x, y) = (head[0] as i32 + 60, head[1] as i32 + 20);
        w.press(x, y);
        w.release(x, y);
        assert!(w.edit.is_none());
        w.press(x, y);
        w.release(x, y);
        assert_eq!(w.edit, Some(Edit::RenameColumn(0)));
        assert_eq!(w.text, name);
        w.text = "Renamed".into();
        w.draw(&g, false)?;
        click(&mut w, Hit::EditSave);
        assert_eq!(w.board.list(id).unwrap().columns[0].name, "Renamed");
        assert!(w.board.rename_column(id, 0, &name));
        w.pan.set(0.);
        w.draw(&g, false)?;
        // Pinned, the oldest is in sight again.
        w.board.task_mut(first).unwrap().pinned = true;
        w.draw(&g, false)?;
        let was_planned = w.board.task(first).unwrap().my_day;
        for action in [Hit::CardDay(first), Hit::CardDue(first)] {
            w.hover = Some(Hit::RowMenu(first));
            w.draw(&g, false)?;
            let b = w.rect_of(action);
            assert!(b[2] > 1.);
            let x = (b[0] + 12.) as i32;
            let y = (b[1] + 12.) as i32;
            w.press(x, y);
            w.release(x, y);
            if action == Hit::CardDay(first) {
                assert_ne!(w.board.task(first).unwrap().my_day, was_planned);
                assert!(w.board.task(first).unwrap().due.is_none());
            } else {
                assert!(matches!(
                    w.pop.as_ref().map(|p| &p.kind),
                    Some(PopKind::Due)
                ));
                w.pick(1);
                assert_eq!(
                    w.board.task(first).unwrap().due.unwrap().day,
                    now().day.add(1)
                );
                w.close_side(false);
            }
            w.draw(&g, false)?;
        }
        let row = w.rect_of(Hit::Row(first));
        assert!(row[2] > 0.);
        let (rx, ry) = (
            (row[0] + row[2] * 0.5) as i32,
            (row[1] + row[3] * 0.5) as i32,
        );
        w.press(rx, ry);
        let (dx, dy) = (
            (second_col[0] + second_col[2] * 0.5) as i32,
            (second_col[1] + 20.) as i32,
        );
        w.pointer(dx, dy, true);
        w.release(dx, dy);
        assert_eq!(w.board.task(first).unwrap().column, 1);
        w.toast = None;
        w.draw(&g, false)?;
        let head = w.rect_of(Hit::ColumnHead(0));
        assert!(head[2] > 0.);
        let hx = (head[0] + 80.) as i32;
        let hy = (head[1] + 20.) as i32;
        w.press(hx, hy);
        w.pointer(dx, dy, true);
        w.draw(&g, false)?;
        w.release(dx, dy);
        assert_eq!(w.board.list(id).unwrap().columns[1].name, "Column 0");
        assert_eq!(w.board.task(first).unwrap().column, 0);
        assert_eq!(w.board.task(second).unwrap().column, 1);
        w.draw(&g, false)?;
        w.press(hx, hy);
        w.pointer(dx, dy, true);
        w.key(VK_ESCAPE.0, false, false);
        w.release(dx, dy);
        assert_eq!(w.board.list(id).unwrap().columns[1].name, "Column 0");
        // A different device changing a column while the mouse is down cancels our move.
        w.press(hx, hy);
        w.pointer(dx, dy, true);
        assert_eq!(w.column_at(dx as f64, dy as f64), Some(1));
        assert!(w.board.rename_column(id, 1, "Remote edit"));
        w.release(dx, dy);
        assert_eq!(w.board.list(id).unwrap().columns[1].name, "Remote edit");
        w.draw(&g, false)?;
        w.press(hx, hy);
        w.pointer(w.size.0 as i32 - 30, hy, true);
        assert!(w.column_tick());
        assert!(w.pan.get() > 0.);
        w.release(0, 0);
        assert!(!w.column_tick());
        assert_eq!(w.board.list(id).unwrap().columns[1].name, "Remote edit");
        w.board = original;
        w.size = (1440, 900);
        w.go(View::MyDay);
        // A Windows emoji arrives as two WM_CHAR units. Replace only the selected character.
        w.start_edit(Edit::NewWorkspace, "AБC".into());
        w.caret.sync(&w.text, &format!("{:?}", w.edit));
        w.caret.place(&w.text, "A".len(), false);
        w.caret.place(&w.text, "AБ".len(), true);
        for unit in "🚀".encode_utf16() {
            w.typed_unit(unit);
        }
        assert_eq!(w.text, "A🚀C");
        w.typed_unit('!' as u16);
        assert_eq!(w.text, "A🚀!C");
        w.finish_edit(false);

        w.show_hub_task("second");
        assert_eq!(w.view, View::List(id));
        assert_eq!(w.side, Side::Task(second));
        w.draw(&g, false)?;
        w.show_hub_task("first");
        assert_eq!(w.side, Side::Task(first));
        w.activate(Hit::Note, true);
        for c in "Line one".chars() {
            w.typed(c);
        }
        w.key(VK_RETURN.0, false, false);
        assert!(w.pad.as_ref().unwrap().note.text.contains('\n'));
        w.activate(Hit::SubAdd, true);
        assert_eq!(w.board.task(first).unwrap().note, "Line one");
        for title in ["Draft", "Check"] {
            w.text = title.into();
            w.commit();
        }
        w.board.task_mut(first).unwrap().subtasks[0].id = "stable".into();
        w.activate(Hit::SubCheck(0), true);
        w.activate(Hit::SubTitle(0), true);
        w.text = "Renamed".into();
        w.board.task_mut(first).unwrap().subtasks.swap(0, 1);
        w.commit();
        let steps = &w.board.task(first).unwrap().subtasks;
        assert_eq!(steps[0].title, "Check");
        assert_eq!(steps[1].title, "Renamed");
        assert!(steps[1].done);
        w.activate(Hit::CommentAdd, true);
        w.text = "Draft only".into();
        let before = w.board.outbox.len();
        w.activate(Hit::Title, true);
        assert_eq!(w.board.outbox.len(), before);
        w.activate(Hit::CommentAdd, true);
        assert_eq!(w.text, "Draft only");
        w.finish_edit(false);
        w.draw(&g, false)?;
        let personal = w.board.lists.iter().find(|l| l.hub == "p").unwrap().id;
        w.activate(Hit::Nav(View::List(personal)), true);
        assert_eq!(w.side, Side::Nothing);
        assert_eq!(w.focus, Some(Hit::Nav(View::List(personal))));
        assert!(w.opened_from.is_none());
        w.show_hub_task("second");
        assert_eq!(w.side, Side::Task(second));
        w.close_side(false);
        // A click opens a task, another closes it, and two quick ones open it whole either way.
        w.go(View::List(id));
        w.draw(&g, false)?;
        let click = |w: &mut TasksWindow| {
            let r = w.rect_of(Hit::Row(second));
            let (x, y) = ((r[0] + r[2] / 2.) as i32, (r[1] + r[3] / 2.) as i32);
            w.press(x, y);
            w.release(x, y);
        };
        click(&mut w);
        assert!(w.side == Side::Task(second) && !w.expanded);
        w.row_click = None;
        click(&mut w);
        assert!(w.side == Side::Nothing && w.focus == Some(Hit::Row(second)));
        click(&mut w);
        assert!(w.side == Side::Task(second) && w.expanded);
        w.close_side(false);
        // Scoped quick entry must never fall back to the personal list.
        let private = w.board.add("Private", personal, 0, None, false).unwrap();
        w.go(View::All);
        w.activate(Hit::Scope(2), true);
        assert_eq!(w.capture_list(), Some(id));
        let today = now().day;
        assert!(!w.visible_task(w.board.task(private).unwrap(), today));
        assert!(w.visible_task(w.board.task(first).unwrap(), today));
        // What All tasks is narrowed to is its own.
        w.go(View::Next7);
        assert!(w.scope.is_none());
        w.activate(Hit::Scope(2), true);
        w.start_edit(Edit::QuickDay(today.number()), "Team only".into());
        w.commit();
        assert!(
            w.board
                .tasks
                .iter()
                .any(|t| t.title == "Team only" && t.list == id)
        );
        w.finish_edit(false);
        let extra = w.board.add_to_space("s", "Other").unwrap();
        assert_eq!(w.capture_list(), None);
        w.start_edit(Edit::QuickDay(today.number()), "Choose first".into());
        w.commit();
        assert!(!w.board.tasks.iter().any(|t| t.title == "Choose first"));
        w.activate(Hit::Destination(extra), true);
        w.commit();
        assert!(
            w.board
                .tasks
                .iter()
                .any(|t| t.title == "Choose first" && t.list == extra)
        );
        w.finish_edit(false);
        w.board.lists.retain(|l| l.id != extra);
        assert_eq!(w.capture_list(), None);
        w.go(View::All);
        w.activate(Hit::Scope(1), true);
        assert_eq!(w.capture_list(), Some(personal));
        w.activate(Hit::ResetFilters, true);
        w.go(View::List(id));
        w.board.task_mut(first).unwrap().assignees.push("0".into());
        w.activate(Hit::PersonFilter(0), true);
        assert!(w.visible_task(w.board.task(first).unwrap(), today));
        assert!(!w.visible_task(w.board.task(second).unwrap(), today));
        // The filter is this page's: another has none of it, and it is as it was left on coming back.
        w.go(View::All);
        assert!(w.assignee.is_none() && !w.filtered());
        w.tag = Some("ondaero-pc".into());
        w.go(View::List(id));
        assert!(w.assignee.is_some() && w.tag.is_none());
        w.go(View::All);
        assert_eq!(w.tag.as_deref(), Some("ondaero-pc"));
        w.activate(Hit::ResetFilters, true);
        w.go(View::List(id));
        w.activate(Hit::PersonFilter(0), true);
        assert!(w.visible_task(w.board.task(second).unwrap(), today));
        // A state and a tag together; only the tags of this page are offered.
        w.board.task_mut(first).unwrap().tags = vec!["here".into()];
        w.board.task_mut(private).unwrap().tags = vec!["elsewhere".into()];
        let offered = w.filter_options();
        assert!(offered.contains(&Narrow::Tag("here".into())));
        assert!(!offered.contains(&Narrow::Tag("elsewhere".into())));
        // My day of this list, as on the site; All tasks has a page for it.
        assert!(offered.contains(&Narrow::State(Filter::Today)));
        w.view = View::All;
        assert!(!w.filter_options().contains(&Narrow::State(Filter::Today)));
        w.view = View::List(id);
        w.tag = Some("here".into());
        w.filter = Filter::Completed;
        assert!(!w.visible_task(w.board.task(first).unwrap(), today));
        w.filter = Filter::Open;
        assert!(w.visible_task(w.board.task(first).unwrap(), today));
        assert!(!w.visible_task(w.board.task(second).unwrap(), today));
        // What was just added is not left out of sight.
        w.show_added(second);
        assert!(!w.filtered());
        w.activate(Hit::PersonFilter(usize::MAX), true);
        assert!(!w.visible_task(w.board.task(first).unwrap(), today));
        w.board.task_mut(first).unwrap().done = true;
        w.board.task_mut(second).unwrap().done = true;
        w.clear_done(View::List(id));
        assert!(w.board.task(first).is_some() && w.board.task(second).is_none());
        w.activate(Hit::ResetFilters, true);
        w.activate(Hit::InviteBoard(id), true);
        assert!(w.board_only && w.team_adding && w.read_only);
        w.close_over(false);
        assert!(w.undo());
        w.toast = None;
        w.board
            .lists
            .iter_mut()
            .find(|l| l.id == id)
            .unwrap()
            .columns = vec![
            planner::Column {
                hub: "todo".into(),
                name: "To do".into(),
            },
            planner::Column {
                hub: "done".into(),
                name: "Done".into(),
            },
        ];
        w.open_task(first, None);
        w.activate(Hit::StageButton, true);
        w.pick(1);
        assert_eq!(w.board.task(first).unwrap().column, 1);
        w.draw(&g, false)?;
        w.close_side(false);
        w.board
            .lists
            .iter_mut()
            .find(|l| l.id == id)
            .unwrap()
            .columns
            .clear();
        w.board.tasks.clear();
        w.board.outbox.clear();
        w.go(View::List(id));
        let body = g.system_text(14.0, 400.0)?;
        let line = Text::fitted(&g, "Short", &body, 0.0, 120.)?;
        for title in ["Short\nSecond", "Short\r\nSecond", "Short\u{2028}Second"] {
            assert_eq!(
                Text::fitted(&g, title, &body, 0.0, 120.)?.height,
                line.height
            );
            assert!(Text::wrapped(&g, title, &body, 0.0, 120.)?.height > line.height);
        }
        g.resize(&w.surface.borrow(), 1280, 800)?;
        w.size = (1280, 800);
        w.draw(&g, false)?;
        let targets = w.focusable();
        for visible in [
            Hit::SpacesMenu,
            Hit::WorkspaceMenu(0),
            Hit::Nav(View::List(id)),
        ] {
            assert!(targets.contains(&visible), "{visible:?}");
        }
        for hidden in [
            Hit::RefreshInvites,
            Hit::ClaimEmailInvite,
            Hit::People(0),
            Hit::ManageSpace(0),
            Hit::AddPeople(id),
        ] {
            assert!(!targets.contains(&hidden), "{hidden:?}");
        }
        w.activate(Hit::SpacesMenu, true);
        w.draw(&g, false)?;
        assert!(w.rect_of(Hit::Pop(0))[0] >= w.menu_width());
        assert_eq!(
            w.spaces_actions().iter().map(|a| a.1).collect::<Vec<_>>(),
            [
                Hit::NewWorkspace,
                Hit::RefreshInvites,
                Hit::ClaimEmailInvite
            ]
        );
        w.pick(2);
        assert_eq!(w.edit, Some(Edit::ClaimEmailInvite));
        w.finish_edit(false);
        w.activate(Hit::Workspace(0), true);
        w.draw(&g, false)?;
        assert!(!w.focusable().contains(&Hit::Nav(View::List(id))));
        w.activate(Hit::WorkspaceMenu(0), true);
        w.pick(0);
        assert_eq!(w.edit, Some(Edit::NewTeamList(id)));
        assert!(w.space_open_now("s"));
        w.finish_edit(false);
        w.activate(Hit::WorkspaceMenu(0), true);
        w.pick(1);
        assert_eq!(w.over, Some(Over::Team(id)));
        assert!(!w.board_only && !w.team_adding);
        w.draw(&g, false)?;
        w.close_over(true);
        assert_eq!(w.focus, Some(Hit::WorkspaceMenu(0)));
        assert!(w.workspace_actions("removed").is_empty());
        w.activate(Hit::WorkspaceMenu(0), true);
        w.pick(3);
        assert_eq!(w.dialog, Some(Dialog::ManageSpace));
        w.activate(Hit::Symbol(0), true);
        assert_eq!(w.text, "🚀 Studio");
        w.draw(&g, false)?;
        // Handed over only where the hub can, to somebody chosen, once it is understood.
        assert!(!w.may_hand_over("s"));
        w.board.team.as_mut().unwrap().owner_offers = true;
        w.close_over(false);
        w.activate(Hit::WorkspaceMenu(0), true);
        w.pick(4);
        assert_eq!(w.dialog, Some(Dialog::HandOver));
        w.draw(&g, false)?;
        let before = w.board.outbox.len();
        w.dialog_yes();
        w.activate(Hit::DialogPick(1), true);
        w.dialog_yes();
        assert_eq!(
            (w.error.unwrap().1, w.board.outbox.len()),
            ("Tick the box above first", before)
        );
        w.activate(Hit::DialogSure, true);
        w.draw(&g, false)?;
        w.dialog_yes();
        let offer = w.board.outbox.last().unwrap();
        assert_eq!(
            (&offer["op"], &offer["space_id"], &offer["person_id"]),
            (&json!("owner_offer"), &json!("s"), &json!("1"))
        );
        w.team_request = None;
        // The offer that waits is taken back from the same place.
        let asked = w.board.invites.ask_offers();
        let waits = json!([{"id": "o", "space_id": "s", "from_id": "owner", "to_id": "1", "to_name": "Person 1"}]);
        w.board.invites.offers_heard(asked, &waits, "owner");
        w.open_hand_over("s");
        w.draw(&g, false)?;
        w.dialog_yes();
        let back = w.board.outbox.last().unwrap();
        assert_eq!(
            (&back["op"], &back["offer_id"]),
            (&json!("owner_cancel"), &json!("o"))
        );
        w.team_request = None;
        let asked = w.board.invites.ask_offers();
        w.board.invites.offers_heard(asked, &json!([]), "owner");
        w.board.team.as_mut().unwrap().owner_offers = false;
        w.activate(Hit::ManageSpace(0), true);
        w.activate(Hit::PreviewSpace, true);
        let request = w.board.outbox.last().unwrap()["request_id"].clone();
        w.team_result(&json!({"t":"team_result","op":"space_preview","request_id":request,"ok":true,"result":{"space_id":"s","lists":1,"tasks":0,"name":"🚀 Studio","revision":"v1"}}));
        assert_eq!(w.dialog, Some(Dialog::DeleteSpace));
        w.dialog_yes();
        assert_eq!(w.board.outbox.last().unwrap()["op"], "space_preview");
        w.draw(&g, false)?;
        assert_eq!(w.focus, Some(Hit::DialogSure));
        w.key(VK_SPACE.0, false, false);
        assert!(w.dialog_sure);
        w.draw(&g, false)?;
        w.dialog_yes();
        assert_eq!(w.board.outbox.last().unwrap()["name"], "🚀 Studio");
        assert_eq!(w.board.outbox.last().unwrap()["op"], "space_delete");
        assert_eq!(w.board.outbox.last().unwrap()["revision"], "v1");
        w.team_request = None;
        w.board.outbox.clear();
        let mut settings = win::settings_window::SettingsWindow::new(hwnd, &g, &root)?;
        let cfg = crate::settings::Settings::default();
        g.measure(|c| {
            for name in [
                "isle-people",
                "isle-invite",
                "isle-list",
                "isle-board",
                "isle-filter",
                "isle-devices",
                "isle-island",
                "isle-chat",
                "isle-week",
                "isle-mail",
            ] {
                assert!(w.icons.get(c, name).is_some(), "{name}");
            }
        })?;
        for dark in [true, false] {
            nav::set_dark(Some(dark));
            w.theme_dark = Some(dark);
            // The Devices page with an account and its API keys, too.
            crate::panel::note_hub(|n| {
                n.hub = Some("Ondaero".into());
                (n.cloud, n.online, n.keys_asked) = (true, true, true);
                n.keys = Some(vec![crate::cloud::ApiKey {
                    id: "k".into(),
                    name: "Script".into(),
                    write: true,
                    device: "PC".into(),
                    until: "2027-03-18".into(),
                }]);
            });
            for section in crate::panel::SECTIONS {
                settings.show_section(section);
                settings.draw(&g, &cfg, false)?;
            }
            for (width, height) in [(600, 402), (1280, 800)] {
                g.resize(&w.surface.borrow(), width, height)?;
                w.size = (width, height);
                w.draw(&g, false)?;
                assert!(w.focusable().contains(&Hit::BoardTeam(id)));
                w.activate(Hit::BoardTeam(id), true);
                w.draw(&g, false)?;
                assert!(w.focusable().contains(&Hit::TeamTab(true)));
                w.activate(Hit::TeamTab(true), true);
                w.activate(Hit::InviteRole(true), true);
                w.draw(&g, false)?;
                assert!(w.focusable().contains(&Hit::InviteEmail(id)));
                w.activate(Hit::PickPerson(0), true);
                w.draw(&g, false)?;
                assert!(w.focusable().contains(&Hit::SendInvite));
                w.activate(Hit::InviteEmail(id), true);
                w.text = "broken".into();
                w.commit();
                assert!(w.error.is_some());
                w.draw(&g, false)?;
                w.close_over(true);
                assert!(w.text.is_empty() && w.recipient.is_none());
            }
        }
        // Files: an offer is answered by its own number, and one that can run a program only after a second yes.
        use crate::people_files::key;
        use files_view::{Page, Press};
        assert!(!w.focusable().contains(&Hit::Files));
        let offer = |id: &str, name: &str, risky: bool| {
            json!({"id": id, "incoming": true, "from": {"person_id": "3", "name": "Olga"}, "place": "Studio",
                "name": name, "size": 48_000, "executable": risky, "status": "offered"})
        };
        w.board.files.ready = true;
        w.board.files.put(&offer("plain", "plan.pdf", false));
        w.board.files.put(&offer("risky", "setup.exe", true));
        w.board.asks.clear();
        for (width, height) in [(600, 402), (1280, 800)] {
            g.resize(&w.surface.borrow(), width, height)?;
            w.size = (width, height);
            w.draw(&g, false)?;
            // In the person's own menu, over Settings.
            w.activate(Hit::Person, true);
            w.draw(&g, false)?;
            let of = |own| w.own_actions().iter().position(|(_, _, o, _)| *o == own);
            let (files, settings) = (
                of(shell_view::Own::Files).unwrap(),
                of(shell_view::Own::Settings).unwrap(),
            );
            assert!(files < settings && w.rect_of(Hit::Pop(settings))[2] > 0.);
            w.pick(files);
            w.draw(&g, false)?;
            assert!(
                w.focusable()
                    .contains(&Hit::FilesPress(Press::Take(key("risky"))))
            );
            let inside = |r: [f64; 4]| r[0] >= 0. && r[0] + r[2] <= f64::from(width);
            assert!(
                w.targets
                    .borrow()
                    .iter()
                    .skip(w.modal_from.get())
                    .all(|(r, _)| inside(*r))
            );
            w.activate(Hit::FilesPress(Press::Show(Page::People)), true);
            w.draw(&g, false)?;
            assert!(
                w.focusable()
                    .contains(&Hit::FilesPress(Press::To(key("0"))))
            );
            // Copied text to a person (the clipboard itself is not touched here).
            w.board.asks.clear();
            w.files.page = Page::Text;
            w.files.text = "Some copied words ".repeat(60);
            w.draw(&g, false)?;
            assert!(
                w.targets
                    .borrow()
                    .iter()
                    .skip(w.modal_from.get())
                    .all(|(r, _)| inside(*r))
            );
            w.activate(Hit::FilesPress(Press::To(key("0"))), true);
            assert!(matches!(&w.board.asks[0], Ask::OfferText { to, text, .. }
                if to == "0" && text.starts_with("Some copied")));
            assert!(w.files.page == Page::List && w.files.text.is_empty());
            w.draw(&g, false)?;
            w.close_over(true);
        }
        w.board.asks.clear();
        w.activate(Hit::Files, true);
        w.activate(Hit::FilesPress(Press::Take(key("risky"))), true);
        assert_eq!(w.files.page, Page::Risk(key("risky")));
        assert_eq!(w.board.asks, [Ask::Blocks]);
        w.draw(&g, false)?;
        w.activate(Hit::FilesPress(Press::Sure), true);
        assert!(matches!(&w.board.asks[1], Ask::Take { item } if item.id == "risky"));
        w.activate(Hit::FilesPress(Press::Take(key("risky"))), true);
        assert_eq!(w.board.asks.len(), 2);
        w.activate(Hit::FilesPress(Press::Decline(key("plain"))), true);
        assert!(matches!(&w.board.asks[2], Ask::Answer { id, .. } if id == "plain"));
        w.draw(&g, false)?;
        w.activate(Hit::FilesPress(Press::Show(Page::People)), true);
        w.draw(&g, false)?;
        assert!(
            !w.focusable()
                .contains(&Hit::FilesPress(Press::To(key("9"))))
        );
        while w.key(VK_DOWN.0, false, false) {}
        w.draw(&g, false)?;
        assert!(
            w.focusable()
                .contains(&Hit::FilesPress(Press::To(key("9"))))
        );
        w.close_over(true);
        assert!(matches!(w.focus, Some(Hit::Files | Hit::Person)));
        w.board.asks.clear();

        w.activate(Hit::BoardTeam(id), true);
        w.activate(Hit::TeamTab(true), true);
        w.activate(Hit::InviteRole(true), true);
        w.activate(Hit::PickPerson(0), true);
        w.activate(Hit::SendInvite, true);
        let message = w.board.outbox.last().unwrap();
        assert_eq!(message["op"], "board_invite_create");
        assert_eq!(message["list_id"], "b");
        assert!(message.get("space_id").is_none());
        assert_eq!(message["role"], "viewer");
        assert_eq!(message["person_id"], "12");
        w.team_request = None;
        w.activate(Hit::BoardTeam(id), true);
        w.activate(Hit::TeamTab(true), true);
        w.activate(Hit::InviteEmail(id), true);
        w.text = "guest@example.org".into();
        w.activate(Hit::SendInvite, false);
        let scoped = w.board.outbox.last().unwrap();
        assert_eq!(scoped["op"], "board_invite_create");
        assert_eq!(scoped["email"], "guest@example.org");
        assert_eq!(scoped["list_id"], "b");
        assert!(scoped.get("space_id").is_none());
        w.team_request = None;
        w.activate(Hit::AddPeople(id), true);
        w.activate(Hit::InviteEmail(id), true);
        for c in "member@example.invalid".chars() {
            w.typed(c);
        }
        w.activate(Hit::InviteRole(true), false);
        w.draw(&g, false)?;
        w.activate(Hit::SendInvite, false);
        let email = w.board.outbox.last().unwrap();
        assert_eq!(email["op"], "invite_email");
        assert_eq!(email["space_id"], "s");
        assert_eq!(email["role"], "viewer");
        assert_eq!(email["email"], "member@example.invalid");
        assert!(w.over.is_none());
        w.team_request = None;
        for role in ["editor", "viewer"] {
            w.board
                .spaces
                .iter_mut()
                .find(|s| s.id == "s")
                .unwrap()
                .role = role.into();
            let actions = w.workspace_actions("s");
            assert_eq!(
                actions.iter().any(|(_, h)| *h == Hit::NewTeamList(id)),
                role == "editor"
            );
            assert!(actions.iter().any(|(_, h)| *h == Hit::People(0)));
            assert!(
                !actions
                    .iter()
                    .any(|(_, h)| matches!(h, Hit::ManageSpace(_) | Hit::AddPeople(_)))
            );
            w.activate(Hit::BoardTeam(id), true);
            w.draw(&g, false)?;
            let targets = w.focusable();
            assert!(targets.contains(&Hit::TeamTab(false)));
            assert!(!targets.contains(&Hit::TeamTab(true)));
            assert!(!targets.contains(&Hit::InviteEmail(id)));
            w.close_over(true);
        }
        nav::set_dark(None);
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd)?;
        }
        Ok(())
    }

    // Cards of several heights drawn, pressed and dropped between where they are, reached by the wheel and the keys.
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn cards_of_every_height_are_pressed_and_dropped_where_they_are() {
        let (g, hwnd, root, _queue) = hidden();
        let mut w = TasksWindow::new(hwnd, &g, bakery(now().day), &root).unwrap();
        let of = |w: &TasksWindow, hub: &str| w.board.task_by_hub(hub).unwrap();
        let board = w.board.lists.iter().find(|l| l.hub == "b").unwrap().id;
        for scale in [1.0, 1.5] {
            super::super::graphics::pictures::display(Some(scale), false);
            w.size = ((1180.0 * scale) as u32, (760.0 * scale) as u32);
            w.go(View::List(board));
            w.draw(&g, false).unwrap();
            let [tall, bare, last] = ["t1", "t2", "t3"].map(|hub| w.rect_of(Hit::Row(of(&w, hub))));
            assert!(tall[3] > bare[3] + 40.0 * scale);
            // Rows of one block: they touch.
            assert!((bare[1] - tall[1] - tall[3]).abs() < 0.01);
            assert!((last[1] - bare[1] - bare[3]).abs() < 0.01);
            let foot = w.rect_of(Hit::Column(0));
            assert!((foot[1] + foot[3] - last[1] - last[3] - 12.0 * scale).abs() < 0.01);
            // Its first and last pixels are the card's own.
            for (hub, r) in [("t1", tall), ("t2", bare)] {
                for y in [r[1] + 2.0, r[1] + r[3] - 2.0] {
                    let hit = Hit::Row(of(&w, hub));
                    assert_eq!(w.hit_at(r[0] + r[2] / 2.0, y), Some(hit));
                }
                // What it can do shows under the pointer, inside it.
                w.hover = Some(Hit::RowMenu(of(&w, hub)));
                w.draw(&g, false).unwrap();
                let day = w.rect_of(Hit::CardDay(of(&w, hub)));
                assert!(day[2] > 0.0 && day[1] >= r[1] && day[1] + day[3] <= r[1] + r[3]);
            }
        }
        let order = |w: &TasksWindow| -> Vec<String> {
            let tasks = w.board.tasks_in(View::List(board), now().day);
            let first = tasks.iter().filter(|t| t.column == 0);
            first.map(|t| t.hub.clone()).collect()
        };
        // A card let go above, then below, the middle of the tall one.
        let drop = |w: &mut TasksWindow, hub: &str, part: f64| {
            let tall = w.rect_of(Hit::Row(of(w, "t1")));
            let r = w.rect_of(Hit::Row(of(w, hub)));
            let (x, y) = (
                (r[0] + r[2] / 2.0) as i32,
                (tall[1] + tall[3] * part) as i32,
            );
            w.press(x, (r[1] + 4.0) as i32);
            w.pointer(x, y, true);
            w.draw(&g, false).unwrap();
            w.release(x, y);
            w.draw(&g, false).unwrap();
        };
        let was = order(&w);
        assert_eq!(was.len(), 3);
        drop(&mut w, "t3", 0.45);
        assert_eq!(order(&w), ["t3", "t1", "t2"]);
        drop(&mut w, "t3", 0.55);
        assert_eq!(order(&w), ["t1", "t3", "t2"]);
        // The keys take them in the order they are seen in.
        w.focus = Some(Hit::Row(of(&w, "t1")));
        for hub in ["t3", "t2"] {
            w.row_step(true);
            assert_eq!(w.focus, Some(Hit::Row(of(&w, hub))));
        }
        // More than fit: the wheel goes as far as the last one's foot, and no further.
        for i in 0..20 {
            let id = w.board.add(&format!("Card {i}"), board, 0, None, false);
            w.board.task_mut(id.unwrap()).unwrap().tags = vec!["x".into(); i % 2];
        }
        w.draw(&g, false).unwrap();
        while w.wheel(-120, false, false) {
            w.draw(&g, false).unwrap();
        }
        w.draw(&g, false).unwrap();
        let foot = w.rect_of(Hit::Column(0));
        // The column's name and the row that adds stay in sight, over the cards.
        assert!(w.scroll > 0.0);
        let add = w.rect_of(Hit::QuickColumn(0));
        assert!((add[1] - w.rect_of(Hit::QuickColumn(1))[1]).abs() < 0.01);
        assert!(w.rect_of(Hit::ColumnMenu(0))[2] > 1.0 && add[1] < foot[1] + 100.0 * w.scale());
        assert!(
            w.targets
                .borrow()
                .iter()
                .all(|(r, hit)| !matches!(hit, Hit::Row(_)) || r[1] >= add[1] + add[3])
        );
        let scrolled = w.scroll;
        w.activate(Hit::QuickColumn(0), false);
        assert!((w.scroll - scrolled).abs() < 0.01);
        w.finish_edit(false);
        w.draw(&g, false).unwrap();
        let gap = f64::from(w.size.1) - foot[1] - foot[3];
        assert!((gap - 16.0 * w.scale()).abs() < 0.01, "{gap}");
        super::super::graphics::pictures::display(None, false);
    }

    #[test]
    fn a_message_stays_in_the_window_and_a_dialog_s_words_clear_its_buttons() {
        for s in [1.0, 1.25, 1.5, 2.0] {
            let window = 520.0 * s;
            // Longer than the window, beside the menu.
            let (x, wide) = toast_place(56.0 * s, window, window, 900.0 * s, s);
            assert_eq!((x, wide), (16.0 * s, window - 32.0 * s));
            // A short one is in the middle of the page.
            let (x, wide) = toast_place(240.0 * s, 1180.0 * s, 1180.0 * s, 200.0 * s, s);
            assert_eq!((x, wide), (610.0 * s, 200.0 * s));
            for lines in 1..6 {
                let words = f64::from(lines) * 19.0 * s;
                for content in [0.0, 156.0 * s] {
                    let height = dialog_height(23.0 * s, words, content, s);
                    let gap = if content > 0.0 { 12.0 * s } else { 0.0 };
                    let end = (20.0 + 23.0 + 8.0) * s + words + gap + content;
                    assert!(end + 13.9 * s <= height - FOOT * s);
                }
            }
        }
    }

    #[test]
    fn member_paging_handles_resize_and_changes() {
        assert_eq!(team_pages(0, 200., 4), (0, 1, 4));
        assert_eq!(team_pages(4, 168., 0), (0, 1, 4));
        assert_eq!(team_pages(5, 168., 8), (1, 2, 3));
        assert_eq!(team_pages(7, 0., 5), (5, 7, 1));
    }

    #[test]
    fn workspace_invites_skip_self_members_and_duplicate_contacts() {
        let mut board = Board::empty();
        board.me.0 = "me".into();
        for (space, person) in [
            ("a", "me"),
            ("a", "alex"),
            ("b", "alex"),
            ("a", "sam"),
            ("c", "sam"),
            ("c", ""),
        ] {
            board.members.push(planner::Member {
                space: space.into(),
                person: person.into(),
                name: "Same display name".into(),
                role: "editor".into(),
            });
        }
        let people = candidates(&board, "b");
        assert_eq!(people.len(), 1);
        assert_eq!(people[0].person, "sam");
        assert!(candidates(&board, "a").is_empty());
        assert_eq!(member_role("viewer"), "View only");
        assert_eq!(member_role("editor"), "Can edit");
    }

    #[test]
    fn board_keeps_one_row_and_reaches_the_last_column() {
        for scale in [1., 1.25, 1.5, 2.] {
            for space in [240., 320., 535., 536., 820., 1060., 1800.] {
                let width = space * scale;
                for n in [1, 3, 6, 30] {
                    let strip = BoardStrip::new(width, scale, n);
                    let card = strip.pitch - 14. * scale;
                    assert!(card >= width.min(236. * scale) - 0.01 && card <= 396. * scale + 0.01);
                    let end = n as f64 * strip.pitch - 14. * scale - strip.limit;
                    assert!(end <= width + 0.01);
                    if strip.limit > 0. {
                        assert!((end - width).abs() < 0.01);
                        assert!(strip.thumb < strip.track);
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn a_new_task_being_typed_is_kept_by_a_click_elsewhere() -> windows::core::Result<()> {
        use crate::win;
        unsafe {
            win::RoInitialize(win::RO_INIT_SINGLETHREADED)?;
        }
        let _queue = unsafe {
            win::CreateDispatcherQueueController(win::DispatcherQueueOptions {
                dwSize: size_of::<win::DispatcherQueueOptions>() as u32,
                threadType: win::DQTYPE_THREAD_CURRENT,
                apartmentType: win::DQTAT_COM_STA,
            })?
        };
        let g = Graphics::new(win::Compositor::new()?)?;
        let hwnd = unsafe { win::main_window_handle()? };
        let root = g.compositor.CreateContainerVisual()?;
        let mut b = Board::empty();
        b.take_local(None, true, now().day);
        let list = b.lists[0].id;
        let task = b.add("There", list, 0, None, false).unwrap();
        let mut w = TasksWindow::new(hwnd, &g, b, &root)?;
        w.size = (1440, 900);
        w.go(View::List(list));
        w.activate(Hit::Quick, false);
        w.text = "Buy bread".into();
        // A click on a task, then on another page: the words wait where they were typed, and only there.
        w.activate(Hit::Row(task), false);
        assert_eq!(w.draft(Edit::Quick), "Buy bread");
        w.draw(&g, false)?;
        w.go(View::MyDay);
        assert_eq!(w.draft(Edit::Quick), "");
        w.activate(Hit::Quick, false);
        assert_eq!(w.text, "");
        w.go(View::List(list));
        w.activate(Hit::Quick, false);
        assert_eq!(w.text, "Buy bread");
        // The window closed and opened again.
        let b = w.take_board();
        assert!(b.tasks.iter().all(|t| t.title != "Buy bread"));
        let mut w = TasksWindow::new(hwnd, &g, b, &root)?;
        w.go(View::List(list));
        w.activate(Hit::Quick, false);
        assert_eq!(w.text, "Buy bread");
        w.commit();
        assert_eq!(
            w.board
                .tasks
                .iter()
                .filter(|t| t.title == "Buy bread")
                .count(),
            1
        );
        assert_eq!((w.text.as_str(), w.draft(Edit::Quick)), ("", ""));
        // Cancelled: let go.
        w.start_edit(Edit::Quick, "Never mind".into());
        w.key(VK_ESCAPE.0, false, false);
        w.activate(Hit::Quick, false);
        assert_eq!(w.text, "");
        w.finish_edit(false);
        // A day's field and a board's column keep theirs apart.
        w.go(View::Next7);
        let day = now().day.number();
        w.start_edit(Edit::QuickDay(day), "Today's".into());
        w.finish_edit(true);
        assert_eq!(w.draft(Edit::QuickDay(day)), "Today's");
        assert_eq!(w.draft(Edit::QuickDay(day + 1)), "");
        w.board.layouts.insert(list, BoardLook::Columns);
        w.go(View::List(list));
        w.start_edit(Edit::QuickColumn(0), "In a column".into());
        w.finish_edit(true);
        assert_eq!(w.draft(Edit::QuickColumn(0)), "In a column");
        assert_eq!(w.draft(Edit::QuickColumn(1)), "");
        // A step typed and not added waits in its task.
        w.open_task(task, None);
        w.start_edit(Edit::Subtask, "First step".into());
        w.close_side(false);
        assert_eq!(w.draft(Edit::Subtask), "");
        w.open_task(task, None);
        w.draw(&g, false)?;
        assert!(w.board.task(task).unwrap().subtasks.is_empty());
        w.activate(Hit::SubAdd, false);
        assert_eq!(w.text, "First step");
        // A tag, a list's and a column's name wait as well; Esc lets them go.
        w.start_edit(Edit::Tag, "#Дом".into());
        w.finish_edit(true);
        assert!(w.board.task(task).unwrap().tags.is_empty());
        w.start_edit(Edit::Tag, String::new());
        assert_eq!(w.text, "#Дом");
        w.commit();
        assert_eq!(w.board.task(task).unwrap().tags, ["Дом"]);
        w.start_edit(Edit::Tag, "дом".into());
        w.commit();
        assert_eq!(w.board.task(task).unwrap().tags.len(), 1);
        for i in 1..planner::MOST_TAGS {
            w.start_edit(Edit::Tag, format!("t{i}"));
            w.commit();
        }
        w.start_edit(Edit::Tag, "one more".into());
        w.commit();
        assert_eq!((w.text.as_str(), w.toast.is_some()), ("one more", true));
        assert_eq!(w.board.task(task).unwrap().tags.len(), planner::MOST_TAGS);
        w.finish_edit(false);
        w.start_edit(Edit::NewList, "Dacha".into());
        w.finish_edit(true);
        w.start_edit(Edit::NewList, String::new());
        assert_eq!(w.text, "Dacha");
        w.key(VK_ESCAPE.0, false, false);
        w.start_edit(Edit::NewList, String::new());
        assert_eq!(w.text, "");
        // A new name is kept by a click elsewhere, in the menu as in the page's title.
        w.start_edit(Edit::RenameList(list), "Renamed".into());
        w.edit_from = "Before".into();
        w.activate(Hit::Quick, false);
        assert_eq!(w.board.list(list).unwrap().name, "Renamed");
        let board = w.board.lists.iter_mut().find(|l| l.id == list).unwrap();
        board.kind = Kind::Board;
        board.columns = vec![planner::Column {
            hub: "c1".into(),
            name: "First".into(),
        }];
        w.start_edit(Edit::RenameColumn(0), "Later".into());
        w.edit_from = "Before".into();
        w.activate(Hit::Search, false);
        assert_eq!(w.board.list(list).unwrap().columns[0].name, "Later");
        w.over = None;
        // A task's title where it stands: F2 or its menu, Enter keeps it, Esc and an empty one do not.
        w.close_side(false);
        for look in [BoardLook::Columns, BoardLook::Rows] {
            w.board.layouts.insert(list, look);
            w.go(View::List(list));
            w.board.task_mut(task).unwrap().title = "Plain".into();
            w.focus = Some(Hit::Row(task));
            w.key(VK_F2.0, false, false);
            assert_eq!(
                (w.edit, w.text.as_str()),
                (Some(Edit::RowTitle(task)), "Plain")
            );
            w.draw(&g, false)?;
            assert!(w.caret_area().is_some());
            w.typed('!');
            w.key(VK_ESCAPE.0, false, false);
            assert_eq!(w.board.task(task).unwrap().title, "Plain");
            assert_eq!(w.focus, Some(Hit::Row(task)));
            w.row_action(task, RowAction::Rename);
            w.typed('!');
            // Pressed in the field it goes on; the task does not open.
            w.activate(Hit::RowTitle(task), false);
            w.commit();
            assert_eq!(w.board.task(task).unwrap().title, "Plain!");
            assert!(w.edit.is_none() && w.side != Side::Task(task));
            w.rename_row(task);
            w.text.clear();
            w.commit();
            assert_eq!(w.board.task(task).unwrap().title, "Plain!");
        }
        w.board.layouts.insert(list, BoardLook::Calendar);
        w.rename_row(task);
        assert_eq!(w.edit, None);
        w.board.layouts.insert(list, BoardLook::Columns);
        // Words over the limit: the start stays, and it is said until they get shorter.
        w.open_task(task, None);
        w.start_edit(Edit::Title, "a".repeat(planner::TITLE));
        w.toast = None;
        w.typed('b');
        assert_eq!(w.text.len(), planner::TITLE);
        assert!(w.toast.as_ref().is_some_and(|said| said.contains("500")));
        w.draw(&g, false)?;
        assert!(w.caret_area().is_some());
        w.key(0x08, false, false);
        assert!(w.toast.is_none() && w.text.len() < planner::TITLE);
        w.finish_edit(false);
        assert!(w.caret_area().is_none());
        // A comment too, also as the window closes.
        w.start_edit(Edit::Comment, "Not sent".into());
        let b = w.take_board();
        assert_eq!(b.comment_drafts[&task], "Not sent");
        let mut w = TasksWindow::new(hwnd, &g, b, &root)?;
        w.open_task(task, None);
        w.activate(Hit::CommentAdd, false);
        assert_eq!(w.text, "Not sent");
        w.draw(&g, false)?;
        // Search, suggestions and a board's other look leave it as a click elsewhere does.
        w.finish_edit(true);
        w.close_side(false);
        for away in [Hit::Search, Hit::Look(BoardLook::Rows), Hit::Suggest] {
            w.board.layouts.insert(list, BoardLook::Columns);
            w.go(View::List(list));
            w.start_edit(Edit::QuickColumn(0), "Kept".into());
            w.activate(away, false);
            w.over = None;
            w.side = Side::Nothing;
            w.edit = None;
            w.board.layouts.insert(list, BoardLook::Columns);
            assert_eq!(w.draft(Edit::QuickColumn(0)), "Kept", "{away:?}");
        }
        // The N key goes on with it.
        w.key(0x4E, false, false);
        assert_eq!(w.text, "Kept");
        w.finish_edit(false);
        // A title opened and not typed in leaves the name given elsewhere.
        w.open_task(task, None);
        w.activate(Hit::Title, false);
        w.board.task_mut(task).unwrap().title = "Renamed there".into();
        w.finish_edit(true);
        assert_eq!(w.board.task(task).unwrap().title, "Renamed there");
        // A note changed elsewhere while it is typed in here.
        w.board.task_mut(task).unwrap().note = "one\n\ntwo".into();
        w.start_edit(Edit::Note, "one\n\ntwo".into());
        w.note_letter('!');
        w.board.task_mut(task).unwrap().note = "zero\n\none\n\ntwo".into();
        w.meet_note();
        w.note_letter('?');
        w.finish_edit(true);
        assert_eq!(w.board.task(task).unwrap().note, "zero\n\none\n\ntwo!?");
        Ok(())
    }

    /// GDI objects, windows and menus, handles, and the memory only this process has, in bytes.
    fn held() -> [u64; 4] {
        use windows::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        };
        use windows::Win32::System::Threading::{
            GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
            GetProcessHandleCount,
        };
        let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
        let mut handles = 0;
        unsafe {
            let me = GetCurrentProcess();
            GetProcessMemoryInfo(
                me,
                std::ptr::from_mut(&mut memory).cast::<PROCESS_MEMORY_COUNTERS>(),
                size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            )
            .unwrap();
            GetProcessHandleCount(me, &mut handles).unwrap();
            [
                u64::from(GetGuiResources(me, GR_GDIOBJECTS)),
                u64::from(GetGuiResources(me, GR_USEROBJECTS)),
                u64::from(handles),
                memory.PrivateUsage as u64,
            ]
        }
    }

    /// Alone in its process: it counts what the whole process holds.
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn a_day_of_switching_pages_leaves_nothing_behind() {
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
        };
        let (g, hwnd, _root, _queue) = hidden();
        // As the program opens it: its own root each time, gone with the window.
        let open = |board: Board| {
            let root = g.compositor.CreateContainerVisual().unwrap();
            let mut w = TasksWindow::new(hwnd, &g, board, &root).unwrap();
            w.size = (1366, 820);
            (w, root)
        };
        // Windows lets go of what was drawn before as the thread answers its messages.
        let answer = || unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        };
        let (mut w, mut root) = open(bakery(now().day));
        let mut round = |n: usize| {
            let lists: Vec<u32> = w.board.lists.iter().map(|l| l.id).collect();
            let mut views = vec![View::MyDay, View::Next7, View::All, View::Calendar];
            views.extend(lists.iter().map(|id| View::List(*id)));
            for view in views {
                w.go(view);
                w.draw(&g, false).unwrap();
                answer();
            }
            let task = w.board.tasks[n % w.board.tasks.len()].id;
            w.open_task(task, None);
            w.draw(&g, false).unwrap();
            answer();
            w.activate(Hit::ExpandTask, false);
            w.draw(&g, false).unwrap();
            answer();
            w.close_side(false);
            w.activate(Hit::Search, false);
            w.draw(&g, false).unwrap();
            answer();
            w.close_over(false);
            w.theme_dark = Some(n % 2 == 0);
            w.draw(&g, false).unwrap();
            answer();
            // The window closed, and opened again.
            if n % 10 == 9 {
                let board = w.take_board();
                (w, root) = open(board);
                assert_eq!(root.Children().unwrap().Count().unwrap(), 1);
            }
        };
        // What is made once and kept (fonts, pictures, the drivers' own) is made in the first rounds.
        (0..60).for_each(&mut round);
        let before = held();
        (60..180).for_each(&mut round);
        let middle = held();
        (180..300).for_each(&mut round);
        let after = held();
        println!("held {before:?}, {middle:?}, {after:?}");
        for (what, most) in [
            ("GDI", 4),
            ("USER", 4),
            ("handles", 16),
            ("memory", 8 << 20),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(
                after[what] <= middle[what] + most.1,
                "{} grow: {before:?}, {middle:?}, {after:?}",
                most.0
            );
        }
    }
}
