// SPDX-License-Identifier: GPL-3.0-or-later

//! The Tasks window: a planner of its own beside the island, in three zones — the menu of views, lists and the
//! space's boards on the left, the tasks (a list, a board, the calendar) in the middle, the open task on the right.
//! A window of its own, as Settings is, because three zones want room the island's panel doesn't have, it is resized
//! and Alt+Tabbed to like any program, and Esc and Tab work in it as they do in any window. The tasks are the hub's
//! (`planner.rs`, fed by `tasks_hub.rs`): what is changed here goes to the hub and every device, and the hub rings
//! the reminders.

use std::cell::{Cell, RefCell};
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
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_F, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB,
    VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::Result;
use windows_numerics::Vector2;

use super::graphics::Graphics;
use super::icons::Icons;
use super::nav;
use super::paint::{self, Format, Text, color};
use super::settings_window::{Palette, high_contrast, ring};
use crate::calendar::{self, Day};
use crate::planner::{
    self, Ask, At, Board, BoardLook, Due, Filter, Kind, Lang, REPEATS, Remind, Repeat, Subtask,
    Theme, View,
};

/// The window as it first opens, and no smaller (pixels at 96 DPI).
pub const SIZE: (f64, f64) = (1180.0, 760.0);
pub const LEAST: (f64, f64) = (520.0, 460.0);

/// The island's strip at the window's top, over the page and the rail.
const BAR: f64 = 62.0;
const PANEL: f64 = 380.0;
/// The middle never narrower than this beside the open task (else the task comes over it); the menu's measures
/// are the navigation's (`nav.rs`), which Settings shares.
const LEAST_MIDDLE: f64 = 420.0;
const ROW: f64 = 60.0;
const HEAD: f64 = 68.0;
const TOOLS: f64 = 40.0;
const QUICK: f64 = 54.0;
const PAD: f64 = 24.0;
/// The open task's and Suggestions' top, under the page's own buttons.
const PANEL_TOP: f64 = 56.0;
/// Corners, as `design-tokens.json` of Ondaero Web has them: a button's and a field's own, a card's, a dialog's.
const SMALL: f64 = 9.0;
const RADIUS: f64 = 12.0;
const LARGE: f64 = 16.0;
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
        let gap = 16. * s;
        let count = count.max(1) as f64;
        let visible = ((width + gap) / (264. * s + gap)).floor().clamp(1., count);
        let pitch = ((width + gap) / visible).min(396. * s);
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

/// Something on screen a click or a key can reach.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Hit {
    Scope(usize),
    AllPeople,
    PersonFilter(usize),
    Destination(u32),
    Browse(bool, usize),
    ResetFilters,
    InviteBoard(u32),
    HubChat,
    /// Files to and from people: the menu's line, and what its window offers.
    Files,
    FilesPress(files_view::Press),
    HubChatField,
    HubChatSend,
    HubChatCopy,
    /// Behind an overlay: a click there closes it.
    Scrim,
    Collapse,
    Nav(View),
    CreateView,
    ListsHead,
    SpaceHead,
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
    RowMenu(u32),
    CardDay(u32),
    CardDue(u32),
    CardAssign(u32),
    /// A list's ⋯ in the menu, under the pointer: its menu.
    ListMenu(u32),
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
    HeadMenu(u32),
    FilterButton,
    ClearDone,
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
    /// The view in the order made by hand, or by date.
    OwnOrder,
    /// The all-day tasks of a day that did not fit in the calendar.
    CalMore(i64),
    /// An address in the open note.
    NoteLink(usize),
    AssignButton,
    StageButton,
    FileAdd,
    FileOpen(usize),
    FileRemove(usize),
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
    FeedItem(usize),
    FeedClear,
    ToastUndo,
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
    Spaces,
    Workspace(String),
    Remind,
    Due,
    List,
    Repeat,
    Tag,
    Row(u32),
    /// A list's own menu (a right click on it in the menu).
    ListMenu(u32),
    /// A board's column's menu (its header's ⋯, or a right click on it).
    ColumnMenu(usize),
    Filter,
    /// What can be set of the page in sight (the gear).
    Page,
    Stage,
    Assign,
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
    ClearDone,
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

/// Choosing a date and time: for the due date (a time optional) or the reminder.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Picker {
    remind: bool,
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
    EmptyList,
    /// A list and its tasks, for everyone in its space: the one delete that asks first (it can't be undone).
    DeleteList(u32),
    /// The done tasks of a view, all at once.
    ClearDone(View),
    CreateView,
    /// A new task on a day (and at a time) from the calendar: its title asked for.
    NewTask(Due),
    /// A board's column that has tasks: they go to the first other column.
    DeleteColumn(u32, usize),
    /// A board with no columns yet: its first column's name asked for.
    NewColumn(u32),
    /// A task for Claude Code or Codex: which, in what folder, and what it is told.
    Give(u32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Over {
    Team(u32),
    Files,
    HubChat,
    Pop,
    Picker,
    Dialog,
    Search,
    Feed,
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

#[path = "files_view.rs"]
mod files_view;

#[path = "give_view.rs"]
pub(super) mod give_view;

#[path = "drag_view.rs"]
pub(super) mod drag_view;

use drag_view::{Held, Zone};

struct ColumnDrag {
    list: u32,
    from: usize,
    // Invalidate a gesture if another client edited the columns mid-drag.
    original: Vec<planner::Column>,
    active: bool,
}

pub const COLUMN_TIMER: usize = 991;

pub struct TasksWindow {
    hub_chat: hosted_chat::Chat,
    hub_chat_scroll: f64,
    hub_chat_limit: Cell<f64>,
    files: files_view::State,
    give: give_view::State,
    pub hwnd: HWND,
    /// Settings were asked for (the menu's foot): the window shows them instead, once Isle has the click.
    pub wants_settings: bool,
    /// And on its Tasks page (the gear in Tasks' top bar).
    /// Asked for in the page's menu, and kept with the settings: done tasks shown, the view Tasks opens on.
    pub wants_done: Option<bool>,
    pub wants_start: Option<View>,
    visual: SpriteVisual,
    surface: CompositionDrawingSurface,
    size: (u32, u32),
    mica: bool,
    icons: Icons,
    board: Board,
    view: View,
    collapsed: bool,
    /// In a narrow window the menu shows its icons; opened, it comes over the middle.
    menu_over: bool,
    lists_open: bool,
    space_open: bool,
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
    team_invites: Vec<(String, String)>,
    text: String,
    /// The caret and what is selected in `text`, with what Ctrl+Z brings back.
    caret: crate::typing::Caret,
    /// Words under a field that was asked of in vain ("Type a title first").
    error: Option<(Edit, &'static str)>,
    /// A word at the foot of the middle, gone with the next click.
    toast: Option<String>,
    /// Deletes that can be undone a while (the newest shows with its Undo).
    undos: planner::Undos,

    step_id: String,
    /// The hub's id of the column being typed in: its place among the others may change meanwhile.
    edit_column: String,
    filter: Filter,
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
    /// The note as last drawn, its words and its top left: where a click puts the caret.
    note_laid: RefCell<Option<(Text, String, f64, f64)>>,
    /// The note's words are being selected with the pointer.
    selecting: bool,
    column_drag: Option<ColumnDrag>,
    pointer: (f64, f64),
    focus: Option<Hit>,
    ringed: bool,
    scroll: f64,
    pan: Cell<f64>,
    strip: Cell<BoardStrip>,
    strip_top: Cell<f64>,
    /// The cards added since the board was opened: first in their column, under where they were typed.
    fresh: Vec<u32>,
    pan_start: f64,
    menu_scroll: f64,
    /// How far the open task is scrolled, and how far it can be.
    panel_scroll: f64,
    most_panel: Cell<f64>,
    most_scroll: Cell<f64>,
    most_menu: Cell<f64>,
    targets: RefCell<Vec<([f64; 4], Hit)>>,
    /// Where the overlay's own targets start: Tab keeps within them.
    modal_from: Cell<usize>,
    theme_dark: Option<bool>,
    /// A letter that comes after a key Tasks took (N), not typed.
    swallow_char: bool,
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

/// A file picked in Windows' own Open dialog, if one was.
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

fn pick_file(owner: HWND) -> Option<std::path::PathBuf> {
    pick_kind_of_file(owner, None)
}

/// The same, showing only files of a kind: its name and its pattern ("*.exe").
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

fn lang() -> Lang {
    if super::ru::on() { Lang::Ru } else { Lang::En }
}

/// A board's card: the room above its title, and between two of them.
const CARD_TOP: f64 = 10.0;
const CARD_GAP: f64 = 8.0;

/// Where a board's card has what is under its title, from the card's own top, and how tall it is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Card {
    /// Its due date, reminder, tags and people; as `actions` where it has none.
    details: f64,
    actions: f64,
    height: f64,
}

impl Card {
    fn new(title: f64, details: bool, s: f64) -> Self {
        let under = CARD_TOP * s + title + 4.0 * s;
        let actions = under + if details { 26.0 * s } else { 0.0 };
        Self {
            details: under,
            actions,
            height: actions + 36.0 * s,
        }
    }
}

fn has_details(task: &planner::Task) -> bool {
    task.due.is_some()
        || task.remind.is_some()
        || !task.tags.is_empty()
        || !task.assignees.is_empty()
}

/// What cards this tall take in a column, one under another.
fn column_height(cards: impl Iterator<Item = f64>, s: f64) -> f64 {
    cards.map(|card| card + CARD_GAP * s).sum::<f64>() + 4.0 * s
}

/// How tall a dialog is: its title, its words under it, what it asks for, and its buttons.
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

/// The clients store the chosen icon as a prefix. Split for display only.
fn list_symbol(name: &str) -> (Option<&str>, &str) {
    let end = name.find(char::is_whitespace).unwrap_or(name.len());
    let token = &name[..end];
    let mut chars = token.chars();
    // A pasted emoji may include a variation selector, a skin tone or a joined sequence.
    let base = |c: char| matches!(c, '☀'..='➿' | '🀀'..='🫿' | '⌚' | '⌛' | '⏰' | '⭐' | '⭕');
    if !chars.next().is_some_and(base) {
        return (None, name);
    }
    while let Some(c) = chars.next() {
        match c {
            '\u{fe0f}' | '🏻'..='🏿' => (),
            '\u{200d}' if chars.next().is_some_and(base) => (),
            _ => return (None, name),
        }
    }
    (Some(token), name[end..].trim_start())
}

fn tr(words: &str) -> String {
    super::ru::tr(words).into_owned()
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
        let today = now().day;
        let view = board.prefs.start_view;
        let week = planner::week_of(today, board.prefs.week_start);
        let mut window = Self {
            hub_chat: hosted_chat::Chat::default(),
            hub_chat_scroll: 0.0,
            hub_chat_limit: Cell::new(0.0),
            files: files_view::State::default(),
            hwnd,
            wants_settings: false,
            wants_done: None,
            wants_start: None,
            visual,
            surface,
            size: (1, 1),
            mica: false,
            icons: Icons::default(),
            board,
            view,
            collapsed: false,
            menu_over: false,
            lists_open: true,
            space_open: true,
            turned: Default::default(),
            menu_of: None,
            people: None,
            board_only: false,
            inviting: None,
            recipient: None,
            team_page: 0,
            team_adding: false,
            read_only: false,
            wants_devices: false,
            side: Side::Nothing,
            expanded: false,
            row_click: None,
            head_click: None,
            opened_from: None,
            over: None,
            pop: None,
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
            team_invites: Vec::new(),
            text: String::new(),
            caret: crate::typing::Caret::default(),
            error: None,
            toast: None,
            undos: planner::Undos::default(),
            give: give_view::State::default(),

            step_id: String::new(),
            edit_column: String::new(),
            filter: Filter::Everything,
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
            note_laid: RefCell::default(),
            selecting: false,
            column_drag: None,
            pointer: (0.0, 0.0),
            focus: None,
            ringed: false,
            scroll: 0.0,
            pan: Cell::new(0.),
            strip: Cell::default(),
            strip_top: Cell::new(0.),
            fresh: Vec::new(),
            pan_start: 0.,
            menu_scroll: 0.0,
            panel_scroll: 0.0,
            most_panel: Cell::new(0.0),
            most_scroll: Cell::new(0.0),
            most_menu: Cell::new(0.0),
            targets: RefCell::default(),
            modal_from: Cell::new(0),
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
            crate::own_menu::save(&dir, person, self.turned.iter().cloned().collect());
        }
    }

    /// The hub said how the person keeps their menu: the spaces start folded, or as they were left.
    pub fn menu_came(&mut self) {
        let whose = self.board.menu.is_some().then(|| self.board.me.0.clone());
        if self.menu_of == whose {
            return;
        }
        self.turned.clear();
        if let Some(menu) = &self.board.menu
            && menu.remember_open
            && let Some(dir) = super::sync::dir()
        {
            self.turned = crate::own_menu::load(&dir, &self.board.me.0)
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
        f64::from(unsafe { GetDpiForWindow(self.hwnd) }.max(96)) / 96.0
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
            graphics.resize(&self.surface, size.0, size.1)?;
            self.visual.SetSize(Vector2 {
                x: size.0 as f32,
                y: size.1 as f32,
            })?;
        }
        Ok(())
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
            self.toast = Some(tr("Only those who may change these tasks delete them"));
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
        let back = self.board.restore(undo.tasks);
        self.toast = Some(if back == 0 {
            tr("It was deleted meanwhile")
        } else {
            tr("Restored")
        });
        self.arm_undo_timer();
        true
    }

    fn arm_undo_timer(&self) {
        use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
        unsafe {
            let _ = KillTimer(Some(self.hwnd), UNDO_TIMER);
            if let Some(until) = self.undos.next() {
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

    /// How important a task is and whether it is blocked, in words.
    fn mark_words(&self, task: &planner::Task) -> Vec<String> {
        let (priority, blocked) = self.board.marks(task);
        let priority = priority.map(|priority| match priority {
            0 => tr("P0 · critical"),
            1 => tr("P1 · high"),
            2 => tr("P2 · normal"),
            _ => tr("P3 · low"),
        });
        priority
            .into_iter()
            .chain(blocked.then(|| tr("Blocked")))
            .collect()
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

    /// `UNDO_TIMER` came: deletes past their Undo let go (told to the hub); whether anything changed.
    pub(super) fn undo_expired(&mut self) -> bool {
        let ids = self.undos.expire(Instant::now());
        self.board.release(&ids);
        self.arm_undo_timer();
        !ids.is_empty()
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
        let mut actions = Vec::new();
        let writable = self.board.teams() && !id.starts_with("board:");
        if writable && matches!(space.role.as_str(), "owner" | "editor") {
            actions.push((
                "New list",
                anchor.map_or(Hit::EmptyList(i), |l| Hit::NewTeamList(l.id)),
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
        let managed = self.board.team.is_some_and(|v| v.space_manage);
        if managed && writable && space.role == "owner" {
            actions.push(("Manage workspace", Hit::ManageSpace(i)));
            actions.push(("Delete workspace", Hit::DeleteSpace(i)));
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
        if self.board.list_deletable(list) {
            actions.push(ListAction::Delete);
        }
        actions
    }

    /// What can be set of the page in sight: its words, what it does, and whether it is on.
    fn page_actions(&self) -> Vec<(&'static str, PageAction, bool)> {
        let mut actions = Vec::new();
        if self.view == View::Calendar {
            for (n, name) in [(1, "Day"), (3, "3 days"), (7, "Week")] {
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
            self.board.prefs.show_done,
        ));
        if matches!(self.view, View::MyDay | View::Next7 | View::All) {
            actions.push((
                "Open Tasks on this page",
                PageAction::Start,
                self.board.prefs.start_view == self.view,
            ));
        }
        if !matches!(self.view, View::Calendar | View::Next7) {
            actions.push((
                "Filter\u{2026}",
                PageAction::Filter,
                self.filter != Filter::Everything,
            ));
        }
        if let View::List(id) = self.view {
            actions.extend(
                self.list_actions(id)
                    .into_iter()
                    .map(|action| (action.words(), PageAction::List(action), false)),
            );
        } else if matches!(self.view, View::MyDay | View::All)
            && !self.board.completed_in(self.view, now().day).is_empty()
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
        self.over = Some(Over::Dialog);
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

    /// The hub said about lists: a view on a list that is gone goes to My day; a refused delete said.
    pub(super) fn lists_heard(&mut self, refused: Option<&str>) {
        if let View::List(id) = self.view
            && self.board.list(id).is_none()
        {
            self.go(View::MyDay);
        }
        if let Some(Hit::Nav(View::List(id))) = self.focus
            && self.board.list(id).is_none()
        {
            self.focus = Some(Hit::Nav(View::MyDay));
        }
        self.follow_column();
        if let Some(error) = refused {
            let words = match error {
                "forbidden" => "The hub did not delete the list: only its space's editors may",
                "default_list" => "The hub did not delete the list: it is your default list",
                _ => "The hub could not delete the list. It is back as it was.",
            };
            self.toast = Some(tr(words));
            self.board.note(tr(words), None);
        }
    }

    /// The hub's task `hub` shown: its list, the task open on the right.
    pub fn show_hub_task(&mut self, hub: &str) {
        if let Some(id) = self.board.task_by_hub(hub) {
            self.show_task_id(id);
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
        nav::width(self.collapsed || self.narrow(), self.scale())
    }

    /// Whether the menu shows its icons alone (chosen so; a narrow window shows them so anyway).
    pub fn collapsed(&self) -> bool {
        self.collapsed
    }

    /// The menu collapsed or not, as Settings' was (the two halves share one menu).
    pub fn set_collapsed(&mut self, collapsed: bool) {
        self.collapsed = collapsed;
    }

    /// Whether the open task's panel comes over the middle (the window too narrow for both).
    fn full_task(&self) -> bool {
        self.expanded && matches!(self.side, Side::Task(_))
    }

    fn board_dialog(&self) -> bool {
        matches!(self.side, Side::Task(_))
            && self
                .board_shown()
                .is_some_and(|id| self.look(id) == BoardLook::Columns)
    }

    fn panel_width(&self) -> f64 {
        let s = self.scale();
        if !matches!(self.side, Side::Task(_)) {
            return PANEL * s;
        }
        let free = f64::from(self.size.0) - self.menu_width();
        let max = free - LEAST_MIDDLE * s;
        if max < PANEL * s {
            return PANEL * s;
        }
        let share = if matches!(self.view, View::List(_)) {
            0.42
        } else {
            0.56
        };
        (free * share).clamp(PANEL * s, (680. * s).min(max))
    }

    fn panel_over(&self) -> bool {
        let s = self.scale();
        f64::from(self.size.0) - self.menu_width() - PANEL * s < LEAST_MIDDLE * s
    }

    fn side_open(&self) -> bool {
        self.side != Side::Nothing
    }

    /// The menu shows icons alone.
    fn mini(&self) -> bool {
        self.collapsed || self.narrow()
    }

    /// The hub these tasks live on is out of reach.
    fn cut_off(&self) -> bool {
        !self.board.online && !self.board.only_local()
    }

    /// What an icon with no words by it is, for the pointer over it.
    fn tip(&self, hit: Hit) -> Option<String> {
        let words = match hit {
            Hit::Gear if self.narrow() => "Page settings",
            Hit::Bell => "Notifications",
            Hit::Search if self.mini() => "Search",
            Hit::CalStep(false) => "Earlier",
            Hit::CalStep(true) => "Later",
            Hit::RowDelete(_) => "Delete",
            Hit::RowMenu(_) | Hit::HeadMenu(_) => "More",
            Hit::BoardTeam(_) => "Members",
            Hit::InviteBoard(_) => "Invite to board",
            Hit::Look(BoardLook::Rows) => "List",
            Hit::Look(BoardLook::Columns) => "Board",
            Hit::Look(BoardLook::Calendar) => "Calendar",
            Hit::Collapse if self.mini() => "Expand the menu",
            Hit::AppSettings if self.mini() => "Settings",
            Hit::Files if self.mini() => "Files",
            Hit::HubChat if self.mini() => "Hub chat",
            Hit::SpaceHead if self.mini() => "Workspaces",
            Hit::NewList | Hit::NewTeamList(_) | Hit::EmptyList(_) => "New list",
            Hit::ListsHead => "Only you see these lists",
            Hit::Workspace(i) if self.mini() => {
                return self.board.shared_spaces().get(i).map(|s| s.name.clone());
            }
            Hit::Nav(view) if self.mini() => {
                return Some(match view {
                    View::MyDay => tr("My day"),
                    View::Next7 => tr("Next 7 days"),
                    View::All => tr("All tasks"),
                    View::Calendar => tr("Calendar"),
                    View::List(id) => self.board.list(id).map(|l| tr(&l.name))?,
                    View::Custom(id) => self
                        .board
                        .views
                        .iter()
                        .find(|(v, _)| *v == id)
                        .map(|(_, name)| tr(name))?,
                });
            }
            _ => return None,
        };
        Some(tr(words))
    }

    /// The words of the icon under the pointer: beside the menu's, under the others.
    fn draw_tip(&self, p: &Painter) {
        if self.over.is_some() || self.menu_over || self.dragging.is_some() {
            return;
        }
        // The words by keyboard too, as the ring shows where it is.
        let Some(hit) = self.hover.or(p.focus) else {
            return;
        };
        let Some(words) = self.tip(hit) else {
            return;
        };
        let s = p.s;
        let at = self.rect_of(hit);
        // A button that has its words on it needs no others.
        if at[2] <= 0.0 || at[2] > 48.0 * s {
            return;
        }
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let wide = (p.measure(&words, &p.f.small) + 20.0 * s).min(w - 16.0 * s);
        let tall = 26.0 * s;
        let (x, y) = if at[0] + at[2] <= self.menu_width() {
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
        p.fill(r, 6.0 * s, p.ui.text);
        p.text_mid(
            &words,
            &p.f.small,
            r[0] + 10.0 * s,
            r,
            p.ui.background,
            wide - 18.0 * s,
        );
    }

    /// The middle's left and right.
    fn middle(&self) -> (f64, f64) {
        let right = if self.side_open() && !self.panel_over() && !self.board_dialog() {
            f64::from(self.size.0) - self.panel_width()
        } else {
            f64::from(self.size.0)
        };
        (self.menu_width(), right)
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
            View::All => tr("All tasks"),
            View::Calendar => tr("Calendar"),
            View::List(id) => self.board.list(id).map(|l| tr(&l.name)).unwrap_or_default(),
            View::Custom(id) => self
                .board
                .views
                .iter()
                .find(|(v, _)| *v == id)
                .map(|(_, name)| tr(name))
                .unwrap_or_default(),
        }
    }

    // Drawing.

    pub fn draw(&self, graphics: &Graphics, twelve: bool) -> Result<()> {
        let s = self.scale();
        let dark = self.theme_dark.unwrap_or_else(|| self.dark());
        let ui = nav::window_colors(dark);
        let font = |size: f64, weight: f32| graphics.system_text((size * s) as f32, weight);
        let fonts = Fonts {
            nav: nav::Fonts::new(graphics, s)?,
            big: font(22.0, 600.0)?,
            title: font(17.0, 600.0)?,
            head: font(13.0, 600.0)?,
            body: font(14.0, 400.0)?,
            small: font(12.0, 400.0)?,
            tiny: font(11.0, 600.0)?,
        };
        self.strip.set(BoardStrip::default());
        self.targets.borrow_mut().clear();
        self.zones.borrow_mut().clear();
        self.panel_rect.set([0.0; 4]);
        self.note_laid.replace(None);
        self.modal_from.set(0);
        let now = now();
        self.twelve.set(twelve);
        let size = self.size;
        graphics.draw(&self.surface, |context| {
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
                lang: lang(),
                twelve,
                now,
                typing: self.caret.shown(&self.text),
            };
            let (w, h) = (f64::from(size.0), f64::from(size.1));
            p.fill([0.0, 0.0, w, h], 0.0, ui.background);
            if !self.full_task() {
                self.draw_menu(&p, false);
                self.draw_middle(&p);
                self.draw_top_icons(&p);
            }
            match self.side {
                Side::Task(id) => self.draw_panel(&p, id),
                Side::Suggestions => self.draw_suggestions(&p),
                Side::Nothing => {}
            }
            if self.menu_over && self.narrow() {
                p.fill([0.0, 0.0, w, h], 0.0, color(0.0, 0.0, 0.0, 0.3));
                p.hit([0.0, 0.0, w, h], Hit::Scrim);
                self.draw_menu(&p, true);
            }
            if let Some(undo) = self.undos.last(Instant::now()) {
                self.draw_toast(&p, &undo.words, true);
            } else if let Some(words) = &self.toast {
                self.draw_toast(&p, words, false);
            }
            if let Some(over) = self.over {
                self.modal_from.set(self.targets.borrow().len());
                match over {
                    Over::Team(anchor) => self.draw_team(&p, anchor),
                    Over::Pop => self.draw_pop(&p),
                    Over::Picker => self.draw_picker(&p),
                    Over::Dialog => self.draw_dialog(&p),
                    Over::Search => self.draw_search(&p),
                    Over::HubChat => self.draw_hub_chat(&p),
                    Over::Feed => self.draw_feed(&p),
                    Over::Files => self.draw_files(&p),
                }
            }
            self.draw_tip(&p);
            self.draw_drag(&p);
            if let Some(drag) = self.column_drag.as_ref().filter(|d| d.active) {
                self.draw_held(&p, &drag.original[drag.from].name);
            }
        })
    }

    /// The menu: the navigation both halves of the window share (`nav.rs`), with the views, My lists and the
    /// spaces' boards in it, and Settings at its foot.
    fn draw_menu(&self, p: &Painter, over: bool) {
        let s = p.s;
        let ui = p.ui;
        let ink = p.ink();
        let h = f64::from(self.size.1);
        let mini = !over && (self.collapsed || self.narrow());
        let w = if over {
            nav::WIDTH * s
        } else {
            self.menu_width()
        };
        let state = |hit: Hit, selected: bool| nav::State {
            selected,
            hover: p.lit(hit),
            pressed: self.pressed == Some(hit),
            focus: p.focus == Some(hit),
        };
        ink.rail(w, h, false);
        // The collapse button, and whose tasks these are, as the hub knows them.
        ink.header(
            w,
            mini,
            "Tasks",
            &self.board.me.1,
            state(Hit::Collapse, false),
        );
        p.hit(nav::collapse_button(s), Hit::Collapse);
        // Settings stay at the foot; the rest scrolls above them.
        // Files stay in sight at the foot, over Settings: the lists scroll above both.
        let files_h = if self.board.files.ready {
            (nav::ITEM + nav::GAP) * s
        } else {
            0.0
        };
        let mut body = nav::body(w, h, s);
        body[3] = (body[3] - files_h).max(0.0);
        p.clip(body);
        let mut column = nav::Column::new(w, nav::FIRST * s - self.menu_scroll, s);
        let item = |column: &mut nav::Column,
                    icon: &'static str,
                    name: &str,
                    hit: Hit,
                    on: bool,
                    depth: u8,
                    count: Option<usize>| {
            let r = column.item();
            ink.item(
                r,
                nav::Item {
                    icon,
                    words: name,
                    count,
                    menu: false,
                    depth,
                },
                mini,
                state(hit, on),
            );
            p.hit(r, hit);
            r
        };
        let today = p.now.day;
        let count = |view| {
            Some(
                self.board
                    .tasks_in(view, today)
                    .iter()
                    .filter(|t| !t.done)
                    .count(),
            )
        };
        // A list's item, with its menu's ⋯ under the pointer (Tab reaches it when it doesn't show).
        let list_item = |column: &mut nav::Column, list: &planner::List, name: &str, depth: u8| {
            let hit = Hit::Nav(View::List(list.id));
            let menu = Hit::ListMenu(list.id);
            let lit = p.lit(hit) || p.lit(menu) || p.focus == Some(menu);
            let actions = !mini && !self.list_actions(list.id).is_empty();
            let (symbol, words) = list_symbol(&list.name);
            // Icons alone: every list would look the same, so its first letter stands for it.
            let letter: String = list
                .name
                .chars()
                .find(|c| c.is_alphanumeric())
                .map(|c| c.to_uppercase().collect())
                .unwrap_or_default();
            let symbol = symbol.or((mini && !letter.is_empty()).then_some(letter.as_str()));
            let r = column.item();
            ink.item_with_symbol(
                r,
                nav::Item {
                    icon: if list.kind == Kind::Board {
                        "isle-board"
                    } else {
                        list.icon
                    },
                    words: if name == list.name { words } else { name },
                    depth,
                    count: count(View::List(list.id)),
                    menu: actions,
                },
                mini,
                state(hit, self.view == View::List(list.id)),
                symbol,
            );
            p.hit(r, hit);
            if actions {
                let m = [
                    r[0] + r[2] - 32.0 * s,
                    r[1] + 4.0 * s,
                    28.0 * s,
                    r[3] - 8.0 * s,
                ];
                if lit {
                    ink.more(m, state(menu, false));
                    p.hit(m, menu);
                } else {
                    p.hit_hidden(m, menu);
                }
            }
        };
        // A field in the menu (a new list's name, an address), and what was wrong with what was typed in it.
        let field = |column: &mut nav::Column, edit: Edit, hint: &str| {
            let r = column.item();
            p.field(r, &self.text, hint, true);
            if matches!(
                edit,
                Edit::NewList | Edit::NewWorkspace | Edit::NewTeamList(_) | Edit::RenameList(_)
            ) {
                p.symbols(column.item());
            }
            let yes = match edit {
                Edit::RenameList(_) => "Save",
                Edit::ClaimEmailInvite => "Join",
                _ => "Create",
            };
            self.entry_buttons(p, column.item(), yes);
            if let Some((failed, words)) = self.error
                && failed == edit
            {
                let used = p.wrapped(
                    words,
                    &p.f.small,
                    20.0 * s,
                    column.y,
                    w - 30.0 * s,
                    ui.accent_error(),
                );
                column.room(used);
            }
        };
        let note = |column: &mut nav::Column, words: &str| {
            if !mini {
                let used = p.wrapped(
                    words,
                    &p.f.small,
                    20.0 * s,
                    column.y,
                    w - 30.0 * s,
                    ui.secondary,
                );
                column.room(used);
            }
        };
        // Keep navigation and actions separate, including their Tab stops.
        let label =
            |column: &mut nav::Column, name: &str, open: bool, hit: Hit, action: Option<Hit>| {
                // A list is added from its group's own heading.
                let plus = match hit {
                    Hit::Workspace(i) if !mini => self.new_list_in(i),
                    _ => None,
                };
                let mut r = column.label();
                let team = !mini && matches!(hit, Hit::Workspace(_));
                // A space's name says what its folded lists would: that one of them is in sight.
                let space = match hit {
                    Hit::Workspace(i) => self.board.shared_spaces().get(i).copied(),
                    _ => None,
                };
                let here = !open && space.is_some_and(|space| self.space_here(&space.id));
                let pinned = space.is_some_and(|space| self.board.space_pinned(&space.id));
                if team {
                    r[0] += 8. * s;
                    r[2] -= 8. * s;
                }
                let action = action.filter(|_| !mini);
                if action.is_some() {
                    r[2] -= 30.0 * s;
                }
                if plus.is_some() {
                    r[2] -= 30.0 * s;
                }
                if mini {
                    ink.label(r, name, Some(open), true, state(hit, false));
                } else {
                    if p.lit(hit) || here {
                        p.fill(r, nav::RADIUS * s, ui.nav_hover);
                    }
                    if here {
                        let bar = [r[0], r[1] + r[3] / 2.0 - 8.0 * s, 3.0 * s, 16.0 * s];
                        p.fill(bar, 1.5 * s, ui.accent);
                    }
                    let mut room = r[2] - 29.0 * s;
                    if pinned {
                        let at = r[0] + r[2] - 20.0 * s;
                        let top = r[1] + (r[3] - 14.0 * s) / 2.0;
                        ink.icon("isle-pin-fill", at, top, 14.0 * s, ui.secondary);
                        room -= 22.0 * s;
                    }
                    // Folded, it says how much is open in its lists, as each of them would.
                    let left = space.filter(|_| !open).map_or(0, |space| {
                        let lists = self.board.lists.iter().filter(|l| l.space == space.id);
                        lists.filter_map(|l| count(View::List(l.id))).sum::<usize>()
                    });
                    room -= ink.count_room(left);
                    let chevron = if open {
                        "isle-chevron-down-symbolic"
                    } else {
                        "isle-chevron-right-symbolic"
                    };
                    ink.icon(
                        chevron,
                        r[0] + 5.0 * s,
                        r[1] + 6.0 * s,
                        16.0 * s,
                        ui.secondary,
                    );
                    // Whose the lists are, beside the name: one's own under a lock.
                    let own = hit == Hit::ListsHead;
                    if own {
                        room -= 20.0 * s;
                    }
                    let used = ink.words(
                        name,
                        &p.f.nav.head,
                        r[0] + 26.0 * s,
                        r,
                        if hit == Hit::SpaceHead {
                            ui.secondary
                        } else {
                            ui.text
                        },
                        room,
                    );
                    ink.count(left, r[0] + 26.0 * s + used, r, false);
                    if own {
                        let at = r[0] + 32.0 * s + used;
                        let top = r[1] + (r[3] - 14.0 * s) / 2.0;
                        ink.icon("isle-lock", at, top, 14.0 * s, ui.secondary);
                    }
                    p.ring_if(hit, r, nav::RADIUS * s);
                }
                p.hit(r, hit);
                if let Some(button) = plus {
                    let slot = [r[0] + r[2] + 2.0 * s, r[1], 28.0 * s, r[3]];
                    ink.button(slot, "isle-plus-symbolic", state(button, false));
                    p.hit(slot, button);
                    r[2] += 30.0 * s;
                }
                if let Some(button) = action {
                    let slot = [r[0] + r[2] + 2.0 * s, r[1], 28.0 * s, r[3]];
                    if button == Hit::NewList {
                        ink.button(slot, "isle-plus-symbolic", state(button, false));
                    } else {
                        ink.more(slot, state(button, false));
                    }
                    p.hit(slot, button);
                }
            };
        if !mini {
            let search = column.item();
            p.fill(
                search,
                SMALL * s,
                if p.lit(Hit::Search) {
                    ui.nav_hover
                } else {
                    ui.card
                },
            );
            p.stroke(search, SMALL * s, ui.stroke);
            p.icon(
                "isle-search",
                search[0] + 13. * s,
                search[1] + 9. * s,
                16. * s,
                ui.secondary,
            );
            p.text_mid(
                &tr("Search"),
                &p.f.body,
                search[0] + 42. * s,
                search,
                ui.text,
                search[2] - 52. * s,
            );
            p.hit(search, Hit::Search);
            p.ring_if(Hit::Search, search, SMALL * s);
            column.room(10. * s);
        }
        // Above the lists: below them it is out of sight once there are a few.
        if self.cut_off() {
            note(
                &mut column,
                if self.board.lists.is_empty() {
                    "Not connected to the hub yet. Your tasks show here once this computer reaches it."
                } else {
                    "Not connected to the hub. Changes made now are sent once it is back."
                },
            );
            column.room(10. * s);
        }
        for (view, icon, name) in [
            (View::MyDay, "isle-sun-symbolic", "My day"),
            (View::Next7, "isle-week", "Next 7 days"),
            (View::All, "isle-tasks", "All tasks"),
            (View::Calendar, "isle-calendar", "Calendar"),
        ] {
            let n = if view == View::Calendar {
                None
            } else {
                count(view)
            };
            item(
                &mut column,
                icon,
                name,
                Hit::Nav(view),
                self.view == view,
                0,
                n,
            );
        }
        for (id, name) in &self.board.views {
            item(
                &mut column,
                "isle-apps",
                name,
                Hit::Nav(View::Custom(*id)),
                self.view == View::Custom(*id),
                0,
                None,
            );
        }
        item(
            &mut column,
            "isle-plus-symbolic",
            "Create view",
            Hit::CreateView,
            false,
            0,
            None,
        );
        let pinned = self.board.pinned_lists();
        if !pinned.is_empty() {
            let from = column.y;
            let r = column.label();
            if mini {
                p.fill(
                    [r[0] + 8.0 * s, r[1] + r[3] / 2.0, r[2] - 16.0 * s, s],
                    0.0,
                    ui.separator,
                );
            } else {
                let words = tr("Pinned lists");
                ink.words(
                    &words,
                    &p.f.nav.head,
                    r[0] + 5.0 * s,
                    r,
                    ui.secondary,
                    r[2] - 8.0 * s,
                );
            }
            for list in pinned {
                // Lists of two spaces may be named alike: a shared one says whose it is.
                let name = if list.kind == Kind::Board {
                    format!(
                        "{} \u{b7} {}",
                        list.name,
                        self.board.space_name(&list.space)
                    )
                } else {
                    list.name.clone()
                };
                list_item(&mut column, list, &name, 0);
            }
            self.zone(p, [0.0, from, w, column.y - from], Zone::Pinned);
        }
        // My lists, then each space: a label each that folds its lists away.
        label(
            &mut column,
            "My lists",
            self.lists_open,
            Hit::ListsHead,
            Some(Hit::NewList),
        );
        if self.lists_open {
            for list in self.board.lists.iter().filter(|l| l.kind == Kind::Personal) {
                if self.edit == Some(Edit::RenameList(list.id)) && !mini {
                    field(&mut column, Edit::RenameList(list.id), "List name");
                } else {
                    list_item(&mut column, list, &list.name, list.depth);
                }
            }
            if self.edit == Some(Edit::NewList) && !mini {
                field(&mut column, Edit::NewList, "List name");
            } else if mini {
                item(
                    &mut column,
                    "isle-plus-symbolic",
                    "New list",
                    Hit::NewList,
                    false,
                    0,
                    None,
                );
            }
        }
        label(
            &mut column,
            "Shared spaces",
            self.space_open,
            Hit::SpaceHead,
            self.board.teams().then_some(Hit::SpacesMenu),
        );
        if self.space_open {
            if self.board.only_local() {
                item(
                    &mut column,
                    "isle-devices",
                    "Sign in to Ondaero",
                    Hit::ConnectHub,
                    false,
                    0,
                    None,
                );
                note(
                    &mut column,
                    "Sign in to create shared spaces and invite people.",
                );
            } else if self.board.online && !self.board.teams() {
                note(&mut column, "This hub does not support shared spaces.");
            }
            if self.edit == Some(Edit::NewWorkspace) && !mini {
                field(&mut column, Edit::NewWorkspace, "Workspace name");
            } else if self.board.teams() {
                if self.creating_workspace.is_some() {
                    note(&mut column, "Creating workspace…");
                } else if mini || self.board.shared_spaces().is_empty() {
                    item(
                        &mut column,
                        "isle-plus-symbolic",
                        "New workspace",
                        Hit::NewWorkspace,
                        false,
                        0,
                        None,
                    );
                }
            }
            let pending_mail = self
                .team_request
                .as_ref()
                .and_then(|(_, op, _)| mail_pending_label(op));
            if self.board.teams() {
                if let Some(status) = pending_mail {
                    note(&mut column, status);
                }
                if self.edit == Some(Edit::ClaimEmailInvite) && !mini {
                    field(&mut column, Edit::ClaimEmailInvite, "Invitation code");
                }
                for (index, (_, invite)) in self.team_invites.iter().enumerate() {
                    item(
                        &mut column,
                        "isle-plus-symbolic",
                        invite,
                        Hit::AcceptInvite(index),
                        false,
                        0,
                        None,
                    );
                }
            }
            // Each shared space, with its lists.
            for (idx, space) in self.board.shared_spaces().into_iter().enumerate() {
                let open = self.space_open_now(&space.id);
                label(
                    &mut column,
                    &space.name,
                    open,
                    Hit::Workspace(idx),
                    Some(Hit::WorkspaceMenu(idx)),
                );
                if !open {
                    continue;
                }
                let lists = self
                    .board
                    .lists
                    .iter()
                    .filter(|l| l.space == space.id && l.kind == Kind::Board);
                let mut boards = lists.clone();
                let anchor = boards.next();
                let single = boards.next().is_none();
                if anchor.is_none() && self.people.as_ref() == Some(&space.id) && !mini {
                    for m in self.board.members.iter().filter(|m| m.space == space.id) {
                        note(
                            &mut column,
                            &format!("{} · {}", m.name, tr(member_role(&m.role))),
                        );
                    }
                }
                for list in lists {
                    if self.edit == Some(Edit::RenameList(list.id)) && !mini {
                        field(&mut column, Edit::RenameList(list.id), "List name");
                    } else {
                        // The server names the initial board after the space. Keep its real name for editing.
                        let name = if single && list.name == space.name {
                            "Main list"
                        } else {
                            &list.name
                        };
                        list_item(&mut column, list, name, list.depth.saturating_add(1));
                    }
                }
                // A new one goes after the others: its line there, its name typed there.
                let naming = anchor
                    .map(|list| Edit::NewTeamList(list.id))
                    .filter(|edit| self.edit == Some(*edit) && !mini);
                if let Some(edit) = naming {
                    field(&mut column, edit, "List name");
                } else if let Some(add) =
                    self.new_list_in(idx).filter(|_| !mini || anchor.is_none())
                {
                    item(
                        &mut column,
                        "isle-plus-symbolic",
                        "New list",
                        add,
                        false,
                        1,
                        None,
                    );
                }
            }
        }
        if self.board.hub_chat() {
            let y = column.room(18. * s);
            p.fill([16. * s, y + 8. * s, w - 32. * s, s], 0., ui.stroke);
            item(
                &mut column,
                "isle-chat",
                "Hub chat",
                Hit::HubChat,
                false,
                0,
                None,
            );
        }
        p.unclip();
        let (line, foot) = nav::foot(w, h, s);
        ink.separator([line[0], line[1] - files_h, line[2], line[3]]);
        if self.board.files.ready {
            item(
                &mut nav::Column::new(w, foot[1] - files_h, s),
                "isle-send-symbolic",
                "Files",
                Hit::Files,
                false,
                0,
                Some(self.board.files.waiting()).filter(|waiting| *waiting > 0),
            );
        }
        ink.item(
            foot,
            nav::Item {
                icon: "isle-settings",
                words: "Settings",
                count: None,
                menu: false,
                depth: 0,
            },
            mini,
            state(Hit::AppSettings, false),
        );
        p.hit(foot, Hit::AppSettings);
        self.most_menu
            .set((column.y + self.menu_scroll - body[1] - body[3] + 20.0 * s).max(0.0));
    }

    /// How wide the page's own settings' button is: named, but where there is no room its icon alone.
    fn view_button(&self, p: &Painter) -> f64 {
        if self.narrow() {
            36.0 * p.s
        } else {
            p.measure(&tr("View"), &p.f.body) + 48.0 * p.s
        }
    }

    fn draw_top_icons(&self, p: &Painter) {
        let s = p.s;
        let w = f64::from(self.size.0);
        let view = [
            w - 12.0 * s - self.view_button(p),
            12.0 * s,
            self.view_button(p),
            32.0 * s,
        ];
        if self.narrow() {
            p.button_icon(view, "isle-view", Hit::Gear);
        } else {
            p.pill_button(view, "isle-view", "View", Hit::Gear, false);
        }
        let mut x = view[0] - 40.0 * s;
        for (icon, hit) in [("isle-bell", Hit::Bell), ("isle-search", Hit::Search)] {
            if hit == Hit::Search && !self.collapsed && !self.narrow() {
                continue;
            }
            let r = [x, 12.0 * s, 36.0 * s, 32.0 * s];
            p.button_icon(r, icon, hit);
            if hit == Hit::Bell && self.board.unseen() > 0 {
                p.circle(
                    r[0] + 25.0 * s,
                    r[1] + 9.0 * s,
                    4.0 * s,
                    p.ui.accent_error(),
                );
            }
            x -= 40.0 * s;
        }
    }

    fn scoped(&self) -> bool {
        matches!(self.view, View::All | View::Next7)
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

    fn matches_scope(&self, t: &planner::Task) -> bool {
        if self.scoped() && self.scope.is_some() {
            return self
                .board
                .list(t.list)
                .is_some_and(|list| self.includes(list));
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
            .filter(|l| self.includes(l) && self.board.writable(l.id))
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

    // Fixed-height rows keep the content reachable when the task editor narrows the board.
    fn choices(
        &self,
        p: &Painter,
        area: [f64; 4],
        items: &[(String, Hit, bool)],
        destination: bool,
    ) {
        let [mut x, y, width, h] = area;
        let s = p.s;
        let gap = 6. * s;
        let ideal = 146. * s;
        let overflow = width < items.len() as f64 * 104. * s;
        let usable = if overflow { width - 70. * s } else { width };
        let per = if overflow {
            ((usable / ideal) as usize).max(1)
        } else {
            items.len().max(1)
        };
        let last = items.len().saturating_sub(1) / per;
        let page = self.pages[destination as usize].min(last);
        let cell = ((usable + gap) / per as f64 - gap).clamp(36. * s, 210. * s);
        if overflow {
            if page > 0 {
                p.button_icon(
                    [x, y, 30. * s, h],
                    "isle-chevron-left-symbolic",
                    Hit::Browse(destination, page - 1),
                );
            }
            if page < last {
                p.button_icon(
                    [x + width - 30. * s, y, 30. * s, h],
                    "isle-chevron-right-symbolic",
                    Hit::Browse(destination, page + 1),
                );
            }
            x += 35. * s;
        }
        // Each as wide as its words where all of them fit; otherwise alike.
        let own: Vec<f64> = items
            .iter()
            .map(|(name, ..)| (p.measure(name, &p.f.body) + 48. * s).max(72. * s))
            .collect();
        let fit = own.iter().sum::<f64>() + gap * own.len() as f64 - gap <= width;
        for (i, (label, hit, on)) in items.iter().enumerate().skip(page * per).take(per) {
            let cell = if fit && !overflow { own[i] } else { cell };
            let rect = [x, y, cell, h];
            if let Hit::PersonFilter(i) = *hit
                && i != usize::MAX
            {
                p.pill_button(rect, "", "", *hit, *on);
                let avatar = [x + 5. * s, y + 4. * s, 24. * s, 24. * s];
                p.avatar(label, avatar);
                p.text_mid(
                    label,
                    &p.f.small,
                    x + 34. * s,
                    rect,
                    if *on { p.ui.accent } else { p.ui.text },
                    (cell - 40. * s).max(0.),
                );
            } else {
                p.pill_button(rect, "", label, *hit, *on);
            }
            x += cell + gap;
        }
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
            let (fill, ink) = if hit == Hit::EditSave {
                (p.ui.accent, p.ui.on_accent)
            } else if p.lit(hit) {
                (p.ui.nav_on, p.ui.text)
            } else {
                (p.ui.control, p.ui.text)
            };
            p.fill(b, 7.0 * s, fill);
            let size = (h * 0.5).min(14.0 * s);
            p.icon(
                icon,
                b[0] + (h - size) / 2.0,
                y + (h - size) / 2.0,
                size,
                ink,
            );
            p.hit(b, hit);
            p.ring_if(hit, b, 7.0 * s);
        }
    }

    /// How wide a row of `items` needs to be: as its longest name asks, not the whole page.
    fn chips_width(&self, p: &Painter, items: &[(String, Hit, bool)], most: f64) -> f64 {
        let s = p.s;
        let one = items
            .iter()
            .map(|(name, ..)| p.measure(name, &p.f.body) + 46.0 * s)
            .fold(104.0 * s, f64::max);
        (items.len() as f64 * (one + 6.0 * s) - 6.0 * s).min(most)
    }

    fn draw_scopes(&self, p: &Painter, x: f64, mut y: f64, width: f64) -> f64 {
        let s = p.s;
        if self.scoped() {
            let spaces = self.board.shared_spaces();
            if spaces.is_empty() && self.scope.is_none() {
                return y;
            }
            let mut options = vec![
                (tr("Everything"), Hit::Scope(0), self.scope.is_none()),
                (
                    tr("My lists"),
                    Hit::Scope(1),
                    self.scope.as_deref() == Some(""),
                ),
            ];
            for (i, space) in spaces.iter().enumerate() {
                options.push((
                    space.name.clone(),
                    Hit::Scope(i + 2),
                    self.scope.as_ref() == Some(&space.id),
                ));
            }
            self.choices(p, [x, y, width, 32. * s], &options, false);
            y += TOOLS * s;
            if self.scope.as_ref().is_some_and(|id| !id.is_empty()) {
                let current = self.capture_list();
                let options: Vec<_> = self
                    .destinations()
                    .into_iter()
                    .map(|l| {
                        (
                            l.name.clone(),
                            Hit::Destination(l.id),
                            Some(l.id) == current,
                        )
                    })
                    .collect();
                let label = if options.is_empty() {
                    "No writable boards"
                } else {
                    "Add to"
                };
                let w = (p.measure(&tr(label), &p.f.small) + 16. * s).min(width * 0.4);
                p.text_mid(
                    label,
                    &p.f.small,
                    x,
                    [x, y, width, 32. * s],
                    p.ui.secondary,
                    if options.is_empty() { width } else { w },
                );
                if !options.is_empty() {
                    self.choices(p, [x + w, y, width - w, 32. * s], &options, true);
                }
                y += TOOLS * s;
            }
        } else if let View::List(id) = self.view
            && self.board.list(id).is_some_and(|l| l.kind == Kind::Board)
        {
            let mut options = vec![
                (tr("Everyone"), Hit::AllPeople, self.assignee.is_none()),
                (
                    tr("Unassigned"),
                    Hit::PersonFilter(usize::MAX),
                    self.assignee.as_deref() == Some(""),
                ),
            ];
            for (i, m) in self.people(id).into_iter().enumerate() {
                if m.role != "viewer" {
                    options.push((
                        m.name.clone(),
                        Hit::PersonFilter(i),
                        self.assignee.as_ref() == Some(&m.person),
                    ));
                }
            }
            self.choices(
                p,
                [x, y, self.chips_width(p, &options, width), 32. * s],
                &options,
                false,
            );
            y += TOOLS * s;
        }
        y
    }

    /// A list's page title and the line under it, at (`x`, the top): its name pressed to rename it there, its
    /// workspace's (by the owner) for that one's.
    fn draw_head(&self, p: &Painter, id: u32, x: f64, title: &str, sub: &str, most: f64) {
        let s = p.s;
        let ui = p.ui;
        if self.edit == Some(Edit::HeadName(id)) {
            let r = [
                x,
                nav::PAGE_TOP * s - 4.0 * s,
                most.min(460.0 * s),
                34.0 * s,
            ];
            self.entry(p, r, "List name", "Save", Some(Hit::HeadName(id)));
            return;
        }
        let pencil = 15.0 * s;
        let renamable = self.board.list_renamable(id);
        let room = if renamable { most - 30.0 * s } else { most };
        p.ink().title(x, 0.0, title, "", room);
        if renamable {
            let hit = Hit::HeadName(id);
            let end = x + p.measure(title, &p.f.nav.title).min(room);
            let r = [
                x - 6.0 * s,
                nav::PAGE_TOP * s - 2.0 * s,
                end - x + 34.0 * s,
                30.0 * s,
            ];
            if p.lit(hit) {
                // Under the words: drawn again over it.
                p.fill(r, RADIUS * s, ui.nav_hover);
                p.ink().title(x, 0.0, title, "", room);
            }
            p.icon(
                "isle-pencil",
                end + 8.0 * s,
                r[1] + (r[3] - pencil) / 2.0,
                pencil,
                if p.lit(hit) { ui.accent } else { ui.secondary },
            );
            p.hit(r, hit);
            p.ring_if(hit, r, RADIUS * s);
        }
        let y = nav::SUBTITLE_AT * s;
        let space = self
            .board
            .list(id)
            .map(|l| self.board.space_name(&l.space))
            .unwrap_or_default();
        let hit = Hit::HeadSpace(id);
        match sub.strip_prefix(&space) {
            Some(rest) if !space.is_empty() && self.space_renamable(id).is_some() => {
                let wide = p.measure(&space, &p.f.small).min(most * 0.6);
                let r = [x - 4.0 * s, y - 2.0 * s, wide + 22.0 * s, 20.0 * s];
                if p.lit(hit) {
                    p.fill(r, 5.0 * s, ui.nav_hover);
                }
                let ink = if p.lit(hit) { ui.accent } else { ui.secondary };
                p.text(&space, &p.f.small, x, y, ink, wide + 1.0 * s);
                p.icon(
                    "isle-pencil",
                    x + wide + 4.0 * s,
                    y + 2.0 * s,
                    11.0 * s,
                    ink,
                );
                p.hit(r, hit);
                p.ring_if(hit, r, 5.0 * s);
                let after = x + wide + 22.0 * s;
                p.text(
                    rest.trim_start(),
                    &p.f.small,
                    after,
                    y,
                    ui.secondary,
                    (most - (after - x)).max(0.0),
                );
            }
            _ => {
                p.text(sub, &p.f.small, x, y, ui.secondary, most);
            }
        }
    }

    /// A list's tools in one line: how it is shown, as one switch; what is done in it; at the right end who is in it
    /// and the rest in a menu. What does not fit goes on the next line. Where they end.
    fn draw_list_tools(&self, p: &Painter, id: u32, x: f64, top: f64, width: f64) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let h = 32.0 * s;
        let gap = 8.0 * s;
        let look = self.look(id);
        let looks = [
            (BoardLook::Rows, "List", "isle-list"),
            (BoardLook::Columns, "Board", "isle-board"),
            (BoardLook::Calendar, "Calendar", "isle-calendar"),
        ];
        let segment = |name: &str| p.measure(&tr(name), &p.f.body) + 44.0 * s;
        let whole: f64 = looks.iter().map(|(_, name, _)| segment(name)).sum();
        // Too narrow for the words: the icons alone.
        let worded = whole <= width;
        let whole = if worded { whole } else { 3.0 * 40.0 * s };
        p.fill([x, top, whole, h], 9.0 * s, ui.control);
        p.stroke([x, top, whole, h], 9.0 * s, ui.stroke);
        let mut sx = x;
        for (l, name, icon) in looks {
            let wide = if worded { segment(name) } else { 40.0 * s };
            let r = [sx, top, wide, h];
            let hit = Hit::Look(l);
            let inner = [
                r[0] + 3.0 * s,
                r[1] + 3.0 * s,
                r[2] - 6.0 * s,
                r[3] - 6.0 * s,
            ];
            let on = look == l;
            if on {
                p.fill(inner, 7.0 * s, ui.card);
                p.stroke(inner, 7.0 * s, ui.stroke);
            } else if p.lit(hit) {
                p.fill(inner, 7.0 * s, ui.nav_hover);
            }
            let ink = if on { ui.accent } else { ui.text };
            p.icon(icon, sx + 12.0 * s, top + 8.0 * s, 16.0 * s, ink);
            if worded {
                p.text_mid(name, &p.f.body, sx + 34.0 * s, r, ink, wide - 36.0 * s);
            }
            p.hit(r, hit);
            p.ring_if(hit, inner, 7.0 * s);
            sx += wide;
        }

        // (words, icon, what it does, whether it is on)
        type Tool = (String, &'static str, Hit, bool);
        let mut left: Vec<Tool> = Vec::new();
        let mut right: Vec<Tool> = Vec::new();
        if self.assignee.is_some() || self.filter != Filter::Everything {
            left.push((tr("Reset filters"), "", Hit::ResetFilters, false));
        }
        left.insert(
            0,
            (
                filter_name(&self.filter),
                "isle-filter",
                Hit::FilterButton,
                self.filter != Filter::Everything,
            ),
        );
        if look != BoardLook::Calendar && self.board.may_order(View::List(id)) {
            left.push((
                tr("Own order"),
                "isle-order",
                Hit::OwnOrder,
                self.board.by_hand(View::List(id)),
            ));
        }
        if look == BoardLook::Columns && self.board.columns_editable(id) {
            let bare = self.board.list(id).is_some_and(|l| l.columns.is_empty());
            left.push(if bare {
                (
                    tr("Set up columns"),
                    "isle-plus-symbolic",
                    Hit::MakeBoard,
                    false,
                )
            } else {
                (
                    tr("Add column"),
                    "isle-plus-symbolic",
                    Hit::AddColumn,
                    self.edit == Some(Edit::Column),
                )
            });
        }
        if let Some(list) = self.board.list(id)
            && list.kind == Kind::Board
        {
            right.push((tr("Members"), "isle-people", Hit::BoardTeam(id), false));
            if self.board_capable() && self.board.teams() && self.board.role(&list.space) == "owner"
            {
                right.push((
                    tr("Invite to board"),
                    "isle-invite",
                    Hit::InviteBoard(id),
                    false,
                ));
            }
        }
        if !self.list_actions(id).is_empty() {
            right.push(("\u{22EF}".to_owned(), "", Hit::HeadMenu(id), false));
        }
        let wide = |(words, icon, ..): &Tool| {
            if words.is_empty() {
                40.0 * s
            } else {
                (p.measure(words, &p.f.body) + if icon.is_empty() { 24.0 } else { 46.0 } * s)
                    .min(width)
            }
        };
        let (mut tx, mut ty) = (x + whole + 2.0 * gap, top);
        let put = |tool: &Tool, tx: &mut f64, ty: &mut f64| {
            let w = wide(tool);
            if *tx > x && *tx + w > x + width + 0.5 {
                *tx = x;
                *ty += TOOLS * s;
            }
            p.pill_button([*tx, *ty, w, h], tool.1, &tool.0, tool.2, tool.3);
            *tx += w + gap;
        };
        for tool in &left {
            put(tool, &mut tx, &mut ty);
        }
        let long = |right: &[Tool]| right.iter().map(|tool| wide(tool) + gap).sum::<f64>() - gap;
        // Short of room on the line, the right end's say it with their icons alone, the last first.
        for i in (0..right.len()).rev() {
            if tx + long(&right) <= x + width {
                break;
            }
            if !right[i].1.is_empty() {
                right[i].0.clear();
            }
        }
        let rest = long(&right);
        if !right.is_empty() {
            if tx > x && tx + rest > x + width {
                tx = x;
                ty += TOOLS * s;
            } else {
                tx = x + width - rest;
            }
            for tool in &right {
                put(tool, &mut tx, &mut ty);
            }
        }
        ty + TOOLS * s
    }

    fn draw_middle(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let (left, right) = self.middle();
        let mut h = f64::from(self.size.1);
        let room = (right - left - 2.0 * PAD * s).max(80.0 * s);
        // The menu says when the hub is out of reach; with its icons alone, the page does.
        if self.mini() && self.cut_off() {
            h -= 34.0 * s;
            let line = [left, h, right - left, 34.0 * s];
            p.fill(line, 0.0, ui.accent_error_soft());
            p.text_mid(
                if self.board.lists.is_empty() {
                    "No connection to the hub yet. Your tasks show here once it is there."
                } else {
                    "No connection to the hub. Changes are sent once it is back."
                },
                &p.f.small,
                left + PAD * s,
                line,
                ui.text,
                room,
            );
        }
        // List layouts share one toolbar origin, even with a detail panel open.
        let width = if matches!(self.view, View::MyDay | View::All | View::Custom(_)) {
            room.min(820.0 * s)
        } else {
            room
        };
        let x = left + (right - left - width) * 0.5;
        // The title (and the date in My day), then the view's tools.
        let title = self.view_name();
        let top_room = 2.0 * 40.0 * s + self.view_button(p) + 16.0 * s;
        let title_width = (right - x - top_room).max(60.0 * s);
        let sub = match self.view {
            View::MyDay => planner::long_date(p.now.day, p.lang),
            View::Calendar => planner::month_title(self.cal_start, p.lang),
            View::List(id) => match self.board.list(id).map(|l| l.kind) {
                Some(Kind::Board) => {
                    let space = self
                        .board
                        .list(id)
                        .map(|l| self.board.space_name(&l.space))
                        .unwrap_or_default();
                    let people = self.people(id).len();
                    if space == title || space.is_empty() {
                        format!("{} {people}", tr("People:"))
                    } else {
                        format!("{space} • {} {people}", tr("People:"))
                    }
                }
                _ => tr("My lists"),
            },
            _ => String::new(),
        };
        // The page's title as Settings' pages have theirs; a list's is pressed to rename it.
        match self.view {
            View::List(id) => self.draw_head(p, id, x, &title, &sub, title_width),
            _ => p.ink().title(x, 0.0, &title, &sub, title_width),
        }
        let mut top = HEAD * s + 8.0 * s;
        let list = match self.view {
            View::List(id) => Some(id),
            _ => None,
        };
        if let Some(id) = list {
            top = self.draw_list_tools(p, id, x, top + 4.0 * s, width);
        }
        top = self.draw_scopes(p, x, top, width);
        let tools = [x, top, width, 32.0 * s];
        let mut tx = x;
        let mut ty = top;
        let mut tool = |label: &str, icon: &'static str, hit: Hit, on: bool| {
            let width = (p.measure(&tr(label), &p.f.body)
                + if icon.is_empty() { 24.0 } else { 46.0 } * s)
                .min(tools[2]);
            if tx > x && tx + width > x + tools[2] {
                tx = x;
                ty += TOOLS * s;
            }
            let r = [tx, ty, width, tools[3]];
            p.pill_button(r, icon, label, hit, on);
            tx += width + 8.0 * s;
        };
        if list.is_none()
            && (self.assignee.is_some()
                || self.filter != Filter::Everything
                || (self.scoped() && self.scope.is_some()))
        {
            tool("Reset filters", "", Hit::ResetFilters, false);
        }
        match self.view {
            View::MyDay => {
                tool(
                    "Suggestions",
                    "isle-sparkle-symbolic",
                    Hit::Suggest,
                    self.side == Side::Suggestions,
                );
                if self.board.may_order(View::MyDay) {
                    tool(
                        "Own order",
                        "isle-order",
                        Hit::OwnOrder,
                        self.board.by_hand(View::MyDay),
                    );
                }
            }
            View::Calendar => {
                tool("Today", "", Hit::CalToday, false);
                tool("", "isle-chevron-left-symbolic", Hit::CalStep(false), false);
                tool("", "isle-chevron-right-symbolic", Hit::CalStep(true), false);
                for (n, name) in [(1u8, "Day"), (3, "3 days"), (7, "Week")] {
                    tool(name, "", Hit::CalPeriod(n), self.period == n);
                }
                tool("Add", "isle-plus-symbolic", Hit::CalAdd, false);
            }
            View::List(_) => {}
            _ => {
                if self.view == View::All {
                    for (pc, label, tag) in [
                        (true, "PC only", "ondaero-pc"),
                        (false, "Phone only", "ondaero-phone"),
                    ] {
                        tool(
                            label,
                            if pc {
                                "isle-laptop-symbolic"
                            } else {
                                "isle-smartphone-symbolic"
                            },
                            Hit::DeviceFilter(pc),
                            self.filter == Filter::Tag(tag.into()),
                        );
                    }
                }
                let filter = filter_name(&self.filter);
                tool(
                    &filter,
                    "isle-filter",
                    Hit::FilterButton,
                    self.filter != Filter::Everything,
                );
                tool("Clear completed\u{2026}", "", Hit::ClearDone, false);
            }
        }
        top = if list.is_some() {
            top + 6.0 * s
        } else {
            ty + TOOLS * s + 6.0 * s
        };
        let quick = matches!(self.view, View::MyDay | View::All | View::Custom(_))
            || (matches!(self.view, View::List(_)) && self.board_shown().is_none());
        let quick_top = top;
        // A list one may only look at has no field to add in, and says why.
        let closed = match self.view {
            View::List(id) if !self.board.writable(id) => {
                let used = p.wrapped(
                    "You can look at this list but not change it. Ask its owner for the right to edit.",
                    &p.f.small,
                    x + 28.0 * s,
                    top + 4.0 * s,
                    width - 32.0 * s,
                    ui.secondary,
                );
                p.icon(
                    "isle-lock",
                    x + 4.0 * s,
                    top + 4.0 * s,
                    16.0 * s,
                    ui.secondary,
                );
                top += used + 16.0 * s;
                true
            }
            _ => false,
        };
        let quick = quick && !closed;
        // What is wrong with what is typed goes on its own line under the field.
        let wrong = match self.error {
            Some((Edit::Quick, words)) if !self.text.is_empty() => Some(words),
            _ => None,
        };
        if quick {
            top += (QUICK + 10.0 + if wrong.is_some() { WRONG } else { 0.0 }) * s;
        }
        if let Some(id) = self.board_shown()
            && self.look(id) == BoardLook::Columns
            && let Some(list) = self.board.list(id)
        {
            let strip = BoardStrip::new(width, s, list.columns.len());
            self.strip.set(strip);
            self.pan.set(self.pan.get().min(strip.limit));
            if self.edit == Some(Edit::Column) {
                let r = [x, top, width.min(560. * s), 36. * s];
                self.entry(p, r, "Column name", "Create", None);
                p.symbols([x, top + 40. * s, width.min(396. * s), 34. * s]);
                top += 82. * s;
            }
            if strip.limit > 0. {
                self.draw_pan(p, x, top, width);
                top += 40. * s;
            }
        }
        let bottom = h;
        let area = [left, top, right - left, bottom - top];
        if self.strip.get().pitch > 0. {
            p.clip([x, top, width, (bottom - top).max(0.)]);
        } else {
            p.clip(area);
        }
        let used = match self.view {
            View::MyDay | View::All | View::Custom(_) => {
                self.draw_grouped(p, x, top - self.scroll, width)
            }
            View::List(id) => match (self.board_shown(), self.look(id)) {
                (Some(_), BoardLook::Columns) => self.draw_columns(p, id, x, top, bottom),
                (Some(_), BoardLook::Calendar) => {
                    self.draw_calendar(p, x, top, width, bottom, Some(id))
                }
                _ => self.draw_grouped(p, x, top - self.scroll, width),
            },
            View::Next7 => self.draw_week_blocks(p, x, top - self.scroll, width),
            View::Calendar => self.draw_calendar(p, x, top, width, bottom, None),
        };
        p.unclip();
        self.most_scroll
            .set((used - (bottom - top) + 16.0 * s).max(0.0));
        if quick {
            let r = [x, quick_top, width, QUICK * s - 6.0 * s];
            let hint = match self.view {
                View::MyDay => "Add a task to My day",
                _ => "Add a task · tomorrow 09:30 #work @pc",
            };
            let editing = self.edit == Some(Edit::Quick);
            if !editing {
                let draft = self.draft(Edit::Quick);
                p.field(r, draft, hint, false);
                if draft.is_empty() {
                    p.icon(
                        "isle-plus-symbolic",
                        r[0] + 10.0 * s,
                        r[1] + (r[3] - 16.0 * s) / 2.0,
                        16.0 * s,
                        ui.accent,
                    );
                }
            }
            p.hit(r, Hit::Quick);
            if editing {
                self.entry(p, r, hint, "Add", None);
            }
            p.ring_if(Hit::Quick, r, RADIUS * s);
            if let Some(words) = wrong {
                p.wrong(words, [r[0], r[1] + r[3], r[2], WRONG * s]);
            }
        }
    }

    /// My day, All tasks and a list: groups by date, rows; the height used.
    fn draw_grouped(&self, p: &Painter, x: f64, top: f64, width: f64) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let today = p.now.day;
        let mut tasks = self.board.tasks_for_filter(self.view, today, &self.filter);
        tasks.retain(|t| self.matches_scope(t));
        let mut y = top;
        // With nothing in the day and nothing due, the empty page says it once.
        let clear = tasks.is_empty() && self.board.due_unpicked(today) == (0, 0);
        if self.view == View::MyDay && !clear {
            // Today's card: the date big, how many are left.
            // How far the day has gone, once it has tasks.
            let r = [x, y, width, if tasks.is_empty() { 68.0 } else { 78.0 } * s];
            p.fill(r, RADIUS * s, ui.card);
            p.stroke(r, RADIUS * s, ui.stroke);
            p.text(
                &today.day.to_string(),
                &p.f.big,
                x + 20.0 * s,
                y + 17.0 * s,
                ui.accent,
                50.0 * s,
            );
            let left = tasks.iter().filter(|t| !t.done).count();
            let words = match (p.lang, left) {
                (_, 0) if tasks.is_empty() && self.board.due_unpicked(today) != (0, 0) => {
                    tr("Nothing picked for today yet")
                }
                (_, 0) => tr("Nothing left for today"),
                (Lang::En, 1) => "1 task left for today".to_owned(),
                (Lang::En, n) => format!("{n} tasks left for today"),
                (Lang::Ru, n) => format!("{} {n}", tr("Left for today:")),
            };
            p.text(
                &words,
                &p.f.body,
                x + 70.0 * s,
                y + 16.0 * s,
                ui.text,
                r[2] - 90.0 * s,
            );
            p.text(
                "Pick tasks from Suggestions; nothing is added for you.",
                &p.f.small,
                x + 70.0 * s,
                y + 38.0 * s,
                ui.secondary,
                r[2] - 90.0 * s,
            );
            let track = [x + 16. * s, y + 65. * s, width - 32. * s, 4. * s];
            if !tasks.is_empty() {
                p.fill(track, 2. * s, ui.control);
            }
            if tasks.len() > left {
                p.fill(
                    [
                        track[0],
                        track[1],
                        track[2] * (tasks.len() - left) as f64 / tasks.len() as f64,
                        track[3],
                    ],
                    2. * s,
                    ui.accent,
                );
            }
            y += r[3] + 14.0 * s;
            // What is due but not picked: said here, or an empty day reads as a free one.
            let (late, due) = self.board.due_unpicked(today);
            if late + due > 0 && self.side != Side::Suggestions {
                let r = [x, y, width, 44.0 * s];
                p.fill(r, RADIUS * s, ui.card);
                p.stroke(r, RADIUS * s, ui.stroke);
                let bw = p.measure(&tr("Show"), &p.f.body) + 32.0 * s;
                let end = x + width - bw - 20.0 * s;
                let mut at = x + 20.0 * s;
                // Only what is overdue is red: being due today is no trouble yet.
                for (count, words, ink) in [
                    (due, "Also due today:", ui.text),
                    (late, "Overdue tasks:", ui.accent_error()),
                ] {
                    if count == 0 {
                        continue;
                    }
                    let words = format!("{} {count}", tr(words));
                    at += p.text_mid(&words, &p.f.body, at, r, ink, end - at) + 20.0 * s;
                }
                p.pill_button(
                    [x + width - bw - 8.0 * s, y + 7.0 * s, bw, 30.0 * s],
                    "",
                    "Show",
                    Hit::Suggest,
                    true,
                );
                y += r[3] + 14.0 * s;
            }
        }
        if tasks.is_empty() {
            // Not a clear day: the lines above say so.
            if self.view == View::MyDay && self.board.due_unpicked(today) != (0, 0) {
                return y - top;
            }
            let (head, line) = match self.view {
                View::MyDay => (
                    "Your day is clear",
                    "Open Suggestions to pick what to do today, or add a task above.",
                ),
                _ if self.filter != Filter::Everything
                    || self.assignee.is_some()
                    || (self.scoped() && self.scope.is_some()) =>
                {
                    (
                        "Nothing matches the filter",
                        "Choose another filter, or show everything.",
                    )
                }
                View::List(id) if !self.board.writable(id) => ("No tasks here yet", ""),
                _ => ("No tasks here yet", "Type a title above to add one."),
            };
            return y - top
                + p.ink()
                    .empty(x, y + 20.0 * s, width, "isle-tasks", head, line);
        }
        if self.board.by_hand(self.view) {
            // In the order made by hand, dates do not part them.
            let used = self.rows(p, &tasks, [x, y, width, 0.0]) + 18.0 * s;
            self.zone(p, [x, y - 10.0 * s, width, used], Zone::Order);
            return y + used - top;
        }
        let groups = self.board.groups(&tasks, today);
        let names = ["Overdue", "Today", "Tomorrow", "Upcoming", "No date"];
        let one_group = groups.iter().filter(|g| !g.is_empty()).count() == 1;
        let zones = [
            Zone::Overdue,
            Zone::Day(today),
            Zone::Day(today.add(1)),
            Zone::Later,
            Zone::NoDate,
        ];
        for ((group, name), zone) in groups.iter().zip(names).zip(zones) {
            let tasks: Vec<&planner::Task> =
                group.iter().filter_map(|id| self.board.task(*id)).collect();
            if tasks.is_empty() {
                continue;
            }
            let from = y;
            // A heading over the group's card, its rows in it with a hairline between (as Settings' groups).
            let late = zone == Zone::Overdue;
            if !one_group || self.view != View::MyDay || late {
                let count = tasks.len().to_string();
                if late {
                    let line = [x, y + 4.0 * s, width, 20.0 * s];
                    let red = ui.accent_error();
                    p.text_mid(name, &p.f.head, x, line, red, width - 40.0 * s);
                    p.text_right(&count, &p.f.small, x + width, line, red);
                } else {
                    p.ink()
                        .heading(name, x, y + 4.0 * s, width + 4.0 * s, &count);
                }
                y += 30.0 * s;
            }
            y += self.rows(p, &tasks, [x, y, width, 0.0]) + 18.0 * s;
            self.zone(p, [x, from, width, y - from - 10.0 * s], zone);
        }
        y - top
    }

    /// Tasks' rows in one card from `at`'s top left, `at`'s width; the height used.
    fn rows(&self, p: &Painter, tasks: &[&planner::Task], at: [f64; 4]) -> f64 {
        let s = p.s;
        let height = tasks.len() as f64 * ROW * s;
        // Each row is an independent card.
        for (i, task) in tasks.iter().enumerate() {
            let y = at[1] + i as f64 * ROW * s;
            self.row(p, task, [at[0], y, at[2], (ROW - 6.) * s]);
        }
        height
    }

    /// A task's compact row: its circle, its title, and at the right its due time, a bell if it reminds, its list.
    fn row(&self, p: &Painter, task: &planner::Task, r: [f64; 4]) {
        let s = p.s;
        let ui = p.ui;
        let open = self.side == Side::Task(task.id);
        let hit = Hit::Row(task.id);
        let fill = if open {
            ui.nav_on
        } else if p.lit(hit) {
            ui.card_hover
        } else {
            ui.card
        };
        p.fill(r, RADIUS * s, fill);
        p.stroke(r, RADIUS * s, if open { ui.accent } else { ui.stroke });
        p.ring_if(hit, r, RADIUS * s);
        p.hit(r, hit);
        self.check(
            p,
            task.id,
            task.done,
            r[0] + 12.0 * s,
            r[1] + (r[3] - 20.0 * s) / 2.0,
        );
        let mut right = r[0] + r[2] - 10. * s;
        let mut details = Vec::new();
        let late = task
            .due
            .is_some_and(|due| !task.done && due.day < p.now.day);
        if let Some(due) = task.due {
            details.push(planner::due_words(due, p.now.day, p.lang, p.twelve));
        }
        if let Some(remind) = task.remind {
            details.push(format!(
                "{} {}",
                tr("Reminder"),
                planner::at_words(remind.at, p.now.day, p.lang, p.twelve)
            ));
        }
        if task.my_day && self.view != View::MyDay {
            details.push(tr("My day"));
        }
        if !matches!(self.view, View::List(_))
            && let Some(list) = self.board.list(task.list)
        {
            if list.kind == Kind::Board {
                details.insert(
                    0,
                    format!("{} › {}", self.board.space_name(&list.space), list.name),
                );
            } else {
                details.push(tr(&list.name));
            }
        }
        details.extend(self.mark_words(task));
        if let Some((words, _)) = self.holder_words(task) {
            details.push(words);
        }
        if !task.assignees.is_empty() {
            details.push(
                task.assignees
                    .iter()
                    .map(|id| self.board.person_name(id))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        if !task.subtasks.is_empty() {
            details.push(format!(
                "{}/{}",
                task.subtasks.iter().filter(|step| step.done).count(),
                task.subtasks.len()
            ));
        }
        details.extend(task.tags.iter().map(|tag| tag_label(tag)));
        // Under the pointer (or the focus), its menu and its delete; Tab reaches them when they don't show.
        let menu = Hit::RowMenu(task.id);
        let delete = Hit::RowDelete(task.id);
        let mut actions = vec![menu];
        if self.board.task_writable(task.id) {
            actions.push(delete);
        }
        let shown = p.lit(hit) || actions.iter().any(|a| p.lit(*a) || p.focus == Some(*a));
        for action in actions {
            right -= 28.0 * s;
            let m = [right, r[1] + 6.0 * s, 28.0 * s, r[3] - 12.0 * s];
            if shown {
                p.fill(
                    m,
                    SMALL * s,
                    if p.lit(action) { ui.nav_on } else { ui.control },
                );
                if action == menu {
                    p.text_center("\u{22EF}", &p.f.body, m, ui.text);
                } else {
                    p.icon(
                        "isle-trash",
                        m[0] + (m[2] - 16.0 * s) / 2.0,
                        m[1] + (m[3] - 16.0 * s) / 2.0,
                        16.0 * s,
                        if p.lit(action) {
                            ui.accent_error()
                        } else {
                            ui.secondary
                        },
                    );
                }
                p.hit(m, action);
            } else {
                p.hit_hidden(m, action);
            }
            p.ring_if(action, m, SMALL * s);
            right -= 4.0 * s;
        }
        right -= 2.0 * s;
        let tx = r[0] + 44.0 * s;
        let ink = if task.done { ui.secondary } else { ui.text };
        let title_box = if details.is_empty() {
            r
        } else {
            [r[0], r[1] + 4. * s, r[2], 24. * s]
        };
        let room = (right - tx - 4. * s).max(20. * s);
        let tw = p.text_mid(&task.title, &p.f.body, tx, title_box, ink, room);
        if !details.is_empty() {
            p.text(
                &details.join("  ·  "),
                &p.f.small,
                tx,
                r[1] + 29. * s,
                if late {
                    ui.accent_error()
                } else {
                    ui.secondary
                },
                room,
            );
        }
        if task.done {
            p.fill(
                [tx, title_box[1] + title_box[3] * 0.5, tw, s],
                0.,
                ui.secondary,
            );
        }
    }

    fn check(&self, p: &Painter, id: u32, done: bool, x: f64, y: f64) {
        let s = p.s;
        let d = 20.0 * s;
        let r = [x, y, d, d];
        let hit = Hit::Check(id);
        // One that can't be ticked looks it.
        let mine = self.board.task_writable(id);
        let ink = if mine { p.ui.accent } else { p.ui.secondary };
        if done {
            p.circle(x + d / 2.0, y + d / 2.0, d / 2.0, ink);
            p.icon(
                "isle-check-symbolic",
                x + 3.0 * s,
                y + 3.0 * s,
                14.0 * s,
                p.ui.on_accent,
            );
        } else {
            if mine && p.lit(hit) {
                p.circle(x + d / 2.0, y + d / 2.0, d / 2.0, p.ui.nav_hover);
                p.icon(
                    "isle-check-symbolic",
                    x + 3.0 * s,
                    y + 3.0 * s,
                    14.0 * s,
                    p.ui.secondary,
                );
            }
            p.stroke_width(r, d / 2.0, ink, 1.5 * s);
        }
        p.hit([x - 4.0 * s, y - 4.0 * s, d + 8.0 * s, d + 8.0 * s], hit);
        p.ring_if(hit, r, d / 2.0);
    }

    /// Next 7 days: a block a day, each with its own "Add task" that sets the day.
    fn draw_week_blocks(&self, p: &Painter, x: f64, top: f64, width: f64) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let today = p.now.day;
        let mut y = top;
        for n in 0..7 {
            let day = today.add(n);
            let mut tasks = self.board.due_on(day, today);
            tasks.retain(|t| self.visible_task(t, today));
            let name = match n {
                0 => format!(
                    "{} \u{2022} {}",
                    tr("Today"),
                    planner::long_date(day, p.lang)
                ),
                1 => format!(
                    "{} \u{2022} {}",
                    tr("Tomorrow"),
                    planner::long_date(day, p.lang)
                ),
                _ => planner::long_date(day, p.lang),
            };
            let rows = if tasks.is_empty() {
                0.0
            } else {
                tasks.len() as f64 * ROW * s + 4.0 * s
            };
            let number = day.number();
            let wrong = match self.error {
                Some((edit @ Edit::QuickDay(_), words))
                    if edit == Edit::QuickDay(number) && !self.text.is_empty() =>
                {
                    Some(words)
                }
                _ => None,
            };
            let under = if wrong.is_some() { WRONG * s } else { 0.0 };
            let height = 38.0 * s + rows + (ROW + 8.0) * s + under;
            let card = [x, y, width, height];
            p.fill(card, RADIUS * s, ui.card);
            p.stroke(card, RADIUS * s, ui.stroke);
            self.zone(p, card, Zone::Day(day));
            p.text(
                &name,
                &p.f.head,
                x + 14.0 * s,
                y + 12.0 * s,
                if n == 0 { ui.accent } else { ui.text },
                width - 60.0 * s,
            );
            p.text_right(
                &tasks.len().to_string(),
                &p.f.small,
                x + width - 14.0 * s,
                [x, y + 12.0 * s, width, 18.0 * s],
                ui.secondary,
            );
            let mut ry = y + 38.0 * s;
            if !tasks.is_empty() {
                ry += self.rows(p, &tasks, [x + 8.0 * s, ry, width - 16.0 * s, 0.0]) + 4.0 * s;
            }
            let add = [x + 8.0 * s, ry, width - 16.0 * s, ROW * s];
            let hit = Hit::QuickDay(number);
            if self.edit == Some(Edit::QuickDay(number)) {
                p.hit(add, hit);
                self.entry(p, add, "Task title", "Add", None);
                if let Some(words) = wrong {
                    p.wrong(words, [add[0], add[1] + add[3], add[2], WRONG * s]);
                }
            } else {
                if p.lit(hit) {
                    p.fill(add, RADIUS * s, ui.nav_hover);
                }
                p.icon(
                    "isle-plus-symbolic",
                    add[0] + 12.0 * s,
                    add[1] + (add[3] - 16.0 * s) / 2.0,
                    16.0 * s,
                    ui.accent,
                );
                let draft = self.draft(Edit::QuickDay(number));
                p.text_mid(
                    if draft.is_empty() { "Add task" } else { draft },
                    &p.f.body,
                    add[0] + 44.0 * s,
                    add,
                    if draft.is_empty() { ui.accent } else { ui.text },
                    add[2] - 60.0 * s,
                );
            }
            if self.edit != Some(Edit::QuickDay(number)) {
                p.hit(add, hit);
                p.ring_if(hit, add, RADIUS * s);
            }
            y += height + 12.0 * s;
        }
        y - top
    }

    /// A board as columns of cards, an "Add task" under each and "Add column" after them.
    fn draw_pan(&self, p: &Painter, x: f64, y: f64, width: f64) {
        let s = p.s;
        let strip = self.strip.get();
        let offset = self.pan.get();
        for (right, icon, enabled) in [
            (false, "isle-chevron-left-symbolic", offset > 0.),
            (true, "isle-chevron-right-symbolic", offset < strip.limit),
        ] {
            let r = [
                if right { x + width - 32. * s } else { x },
                y,
                32. * s,
                32. * s,
            ];
            if enabled {
                p.fill(r, 8. * s, p.ui.control);
                p.button_icon(r, icon, Hit::Pan(right));
            } else {
                p.icon(icon, r[0] + 7. * s, y + 7. * s, 18. * s, p.ui.secondary);
            }
        }
        let start = x + 42. * s;
        let tx = start + strip.travel() * offset / strip.limit;
        p.fill(
            [start, y + 14. * s, strip.track, 4. * s],
            2. * s,
            p.ui.stroke,
        );
        p.hit([start, y, strip.track, 32. * s], Hit::Track);
        let active = p.lit(Hit::Thumb) || self.pressed == Some(Hit::Thumb);
        p.fill(
            [tx, y + 13. * s, strip.thumb, 6. * s],
            3. * s,
            if active { p.ui.accent } else { p.ui.secondary },
        );
        p.hit([tx, y, strip.thumb, 32. * s], Hit::Thumb);
    }

    fn draw_columns(&self, p: &Painter, id: u32, x: f64, top: f64, bottom: f64) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let today = p.now.day;
        let Some(list) = self.board.list(id) else {
            return 0.0;
        };
        let strip = self.strip.get();
        self.strip_top.set(top);
        let column_width = strip.pitch - 16. * s;
        let mut most: f64 = 0.;
        // A single display column keeps the list usable without writing to the hub.
        let preview = [planner::Column {
            hub: String::new(),
            name: tr("Tasks"),
        }];
        let columns = if list.columns.is_empty() {
            &preview[..]
        } else {
            &list.columns[..]
        };
        let editable = self.board.columns_editable(id) && !list.columns.is_empty();
        let movable =
            editable && self.board.online && self.board.board_columns() && columns.len() > 1;
        let moving = self
            .column_drag
            .as_ref()
            .filter(|d| d.active && d.list == id && d.original == list.columns);
        let destination = moving.and_then(|_| self.column_at(self.pointer.0, self.pointer.1));
        let mut grouped = vec![Vec::new(); columns.len()];
        for task in self
            .board
            .tasks_for_filter(View::List(id), today, &self.filter)
        {
            if self.matches_scope(task)
                && let Some(rows) = grouped.get_mut(task.column)
            {
                rows.push(task);
            }
        }
        for (i, column) in columns.iter().enumerate() {
            let cx = x + i as f64 * strip.pitch - self.pan.get();
            if cx + column_width <= x || cx >= self.middle().1 - PAD * s {
                continue;
            }
            let cards = &mut grouped[i];
            // Those just added first, then the pinned, the dated by date, and the rest, the newest above.
            let by_hand = self.board.by_hand(View::List(id));
            cards.sort_by_key(|t| {
                if by_hand {
                    // Already in the order made by hand.
                    return (t.done, false, false, false, None, std::cmp::Reverse(0));
                }
                let fresh = self.fresh.contains(&t.id);
                let due = t.due.filter(|_| !fresh);
                (
                    t.done,
                    !fresh,
                    !t.pinned && !fresh,
                    due.is_none(),
                    due,
                    std::cmp::Reverse(t.id),
                )
            });
            let adding = self.edit == Some(Edit::QuickColumn(i));
            let add_h = if adding { 84. } else { 44. } * s;
            let header = if self.edit == Some(Edit::RenameColumn(i)) {
                122. * s
            } else {
                44. * s
            };
            // Each as tall as what it holds: two lines of its title at most, its details where it has any.
            let laid: Vec<(Option<Text>, Card)> = cards
                .iter()
                .map(|task| {
                    let title = p.two_lines(&task.title, &p.f.body, column_width - 72. * s);
                    let tall = title.as_ref().map_or(20. * s, |t| t.height);
                    (title, Card::new(tall, has_details(task), s))
                })
                .collect();
            let height = header + add_h + column_height(laid.iter().map(|(_, c)| c.height), s);
            // Short columns stay at the top when their taller neighbour scrolls.
            let top = top - self.scroll.min((height + 16. * s - (bottom - top)).max(0.));
            let col = [cx, top, column_width, height];
            let dropping = destination == Some(i);
            self.zone(p, col, Zone::Column(i));
            p.fill(col, RADIUS * s, if dropping { ui.nav_on } else { ui.card });
            p.stroke(
                col,
                RADIUS * s,
                if dropping { ui.accent } else { ui.stroke },
            );
            if let Some(d) = moving
                && destination == Some(i)
                && i != d.from
            {
                let edge = if i < d.from {
                    cx + 1. * s
                } else {
                    cx + column_width - 4. * s
                };
                p.fill(
                    [edge, top + 10. * s, 3. * s, height - 20. * s],
                    1.5 * s,
                    ui.accent,
                );
            }
            p.hit(col, Hit::Column(i));
            // Its header: the name (a field while it is renamed), and the count; its ⋯ under the pointer.
            let menu = Hit::ColumnMenu(i);
            if self.edit == Some(Edit::RenameColumn(i)) {
                p.field(
                    [
                        cx + 8.0 * s,
                        top + 6.0 * s,
                        column_width - 16.0 * s,
                        32.0 * s,
                    ],
                    &self.text,
                    "Column name",
                    true,
                );
            } else {
                let dot = match i % 3 {
                    1 => color(0.95, 0.67, 0.29, 1.),
                    2 => color(0.15, 0.75, 0.66, 1.),
                    _ => ui.accent,
                };
                if movable {
                    p.hit([cx, top, column_width, header], Hit::ColumnHead(i));
                }
                if movable && (p.lit(Hit::ColumnHead(i)) || moving.is_some_and(|d| d.from == i)) {
                    for dx in [14., 20.] {
                        for dy in [16., 22., 28.] {
                            p.circle(cx + dx * s, top + dy * s, 1.7 * s, dot);
                        }
                    }
                } else {
                    p.circle(cx + 17. * s, top + 22. * s, 4. * s, dot);
                }
                p.text(
                    &column.name,
                    &p.f.head,
                    cx + 29. * s,
                    top + 14. * s,
                    ui.text,
                    column_width - 75. * s,
                );
                let m = [
                    cx + column_width - 40.0 * s,
                    top + 9.0 * s,
                    28.0 * s,
                    26.0 * s,
                ];
                let shown = editable
                    && (p.lit(Hit::Column(i))
                        || p.lit(Hit::ColumnHead(i))
                        || p.lit(menu)
                        || p.focus == Some(menu));
                if shown {
                    p.fill(
                        m,
                        SMALL * s,
                        if p.lit(menu) { ui.nav_on } else { ui.control },
                    );
                    p.text_center("\u{22EF}", &p.f.body, m, ui.text);
                    p.hit(m, menu);
                } else {
                    p.text_right(
                        &cards.len().to_string(),
                        &p.f.small,
                        cx + column_width - 14.0 * s,
                        [cx, top + 14.0 * s, column_width, 18.0 * s],
                        ui.secondary,
                    );
                    if editable {
                        p.hit_hidden(m, menu);
                    }
                }
                if editable {
                    p.ring_if(menu, m, SMALL * s);
                }
            }
            if self.edit == Some(Edit::RenameColumn(i)) {
                p.symbols([cx + 6. * s, top + 42. * s, column_width - 12. * s, 34. * s]);
                let r = [cx + 8. * s, top + 80. * s, column_width - 16. * s, 32. * s];
                self.entry_buttons(p, r, "Save");
            }
            let mut y = top + header;
            // A new task is written above the rest, where it then is.
            let add = [cx + 12.0 * s, y, column_width - 24.0 * s, 36.0 * s];
            p.fill(add, RADIUS * s, ui.control);
            let hit = Hit::QuickColumn(i);
            if adding {
                let hint = match self.error {
                    Some((Edit::QuickColumn(_), words)) => words,
                    _ => "Task title",
                };
                p.field(add, &self.text, hint, true);
                let r = [add[0], add[1] + 40.0 * s, add[2], 34.0 * s];
                self.entry_buttons(p, r, "Add");
            } else {
                if p.lit(hit) {
                    p.fill(add, RADIUS * s, ui.nav_hover);
                }
                p.icon(
                    "isle-plus-symbolic",
                    add[0] + 8.0 * s,
                    add[1] + 10.0 * s,
                    16.0 * s,
                    ui.accent,
                );
                let draft = self.draft(Edit::QuickColumn(i));
                p.text_mid(
                    if draft.is_empty() { "Add task" } else { draft },
                    &p.f.body,
                    add[0] + 32.0 * s,
                    add,
                    if draft.is_empty() { ui.accent } else { ui.text },
                    add[2] - 40.0 * s,
                );
            }
            p.hit(add, hit);
            p.ring_if(hit, add, RADIUS * s);
            y += add_h;
            for (&task, (title, card)) in cards.iter().zip(&laid) {
                let r = [cx + 12.0 * s, y, column_width - 24.0 * s, card.height];
                y += card.height + CARD_GAP * s;
                // Out of sight: nothing to draw, and nothing to press.
                if p.in_clip(r).is_none() {
                    continue;
                }
                let hit = Hit::Row(task.id);
                let open = self.side == Side::Task(task.id);
                p.fill(r, RADIUS * s, if open { ui.nav_on } else { ui.control });
                if p.lit(hit) {
                    p.fill(r, RADIUS * s, ui.card_hover);
                }
                p.stroke(
                    r,
                    RADIUS * s,
                    if self.held_task() == Some(task.id) || open {
                        ui.accent
                    } else {
                        ui.stroke
                    },
                );
                p.hit(r, hit);
                p.ring_if(hit, r, RADIUS * s);
                self.check(p, task.id, task.done, r[0] + 10.0 * s, r[1] + 10.0 * s);
                let ink = if task.done { ui.secondary } else { ui.text };
                if let Some(title) = title {
                    let _ = title.draw(p.c, r[0] + 38.0 * s, r[1] + CARD_TOP * s, ink);
                }
                let details = r[1] + card.details;
                let actions = r[1] + card.actions;
                let mut limit = r[0] + r[2] - 8. * s;
                for person in task.assignees.iter().take(2) {
                    if limit < r[0] + 128. * s {
                        break;
                    }
                    limit -= 24. * s;
                    p.avatar(
                        &self.board.person_name(person),
                        [limit, details, 22. * s, 22. * s],
                    );
                }
                let mut bx = r[0] + 38.0 * s;
                let by = details + 3.0 * s;
                if let Some(due) = task.due {
                    let words = planner::due_words(due, today, p.lang, p.twelve);
                    let late = !task.done && due.day < today;
                    bx += p.text(
                        &words,
                        &p.f.small,
                        bx,
                        by,
                        if late {
                            ui.accent_error()
                        } else {
                            ui.secondary
                        },
                        (limit - bx - 22. * s).max(0.),
                    ) + 8.0 * s;
                }
                if task.remind.is_some() && bx + 16. * s <= limit {
                    p.icon("isle-bell-fill", bx, by, 14.0 * s, ui.accent);
                    bx += 20.0 * s;
                }
                for raw in &task.tags {
                    let tag = &tag_label(raw);
                    let tw = p.measure(tag, &p.f.tiny) + 12.0 * s;
                    if bx + tw > limit {
                        break;
                    }
                    let t = [bx, by - 1.0 * s, tw, 17.0 * s];
                    p.fill(t, 8.0 * s, ui.nav_on);
                    p.text_center(tag, &p.f.tiny, t, ui.secondary);
                    bx += tw + 4.0 * s;
                }
                let writable = self.board.task_writable(task.id);
                let mut x = r[0] + 8. * s;
                for (action, icon, active, available) in [
                    (
                        Hit::CardDay(task.id),
                        "isle-sun-symbolic",
                        task.my_day,
                        self.board.may_plan_my_day(task.id),
                    ),
                    (
                        Hit::CardDue(task.id),
                        "isle-calendar",
                        task.due.is_some(),
                        writable,
                    ),
                    (
                        Hit::CardAssign(task.id),
                        "isle-people",
                        !task.assignees.is_empty(),
                        writable && !self.board.assignable(task.list).is_empty(),
                    ),
                ] {
                    if !available {
                        continue;
                    }
                    let b = [x, actions, 32. * s, 30. * s];
                    if active || p.lit(action) {
                        p.fill(b, 7. * s, ui.nav_on);
                    }
                    p.icon(
                        icon,
                        x + 8. * s,
                        b[1] + 7. * s,
                        16. * s,
                        if active || p.lit(action) {
                            ui.accent
                        } else {
                            ui.secondary
                        },
                    );
                    p.hit(b, action);
                    p.ring_if(action, b, 7. * s);
                    x += 36. * s;
                }
                let held = self.holder_words(task);
                let mut words = self.mark_words(task);
                if let Some((_, icon)) = &held {
                    p.icon(icon, x + 2. * s, actions + 8. * s, 14. * s, ui.accent);
                    x += 18. * s;
                }
                words.extend(held.map(|(words, _)| words));
                if !words.is_empty() {
                    let end = r[0] + r[2] - 44. * s;
                    p.text(
                        &words.join("  ·  "),
                        &p.f.tiny,
                        x + 2. * s,
                        actions + 8. * s,
                        ui.secondary,
                        (end - x - 2. * s).max(0.),
                    );
                }
                let more = Hit::RowMenu(task.id);
                let b = [r[0] + r[2] - 40. * s, actions, 32. * s, 30. * s];
                if p.lit(more) {
                    p.fill(b, 7. * s, ui.nav_on);
                }
                p.text_center("\u{22EF}", &p.f.body, b, ui.secondary);
                p.hit(b, more);
                p.ring_if(more, b, 7. * s);
            }
            most = most.max(height);
        }
        most
    }

    /// The calendar: a grid of days and hours; all-day tasks as solid chips above it, timed ones as blocks in it.
    fn draw_calendar(
        &self,
        p: &Painter,
        x: f64,
        top: f64,
        width: f64,
        bottom: f64,
        only: Option<u32>,
    ) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let today = p.now.day;
        let period = i64::from(self.period);
        let start = self.cal_start;
        let gutter = 52.0 * s;
        let col_w = (width - gutter) / period as f64;
        // Days' names.
        for i in 0..period {
            let day = start.add(i);
            let cx = x + gutter + i as f64 * col_w;
            let name = planner::weekday_short(day, p.lang);
            p.text(
                name,
                &p.f.small,
                cx + 8.0 * s,
                top,
                ui.secondary,
                col_w - 10.0 * s,
            );
            let n = day.day.to_string();
            if day == today {
                p.circle(cx + 22.0 * s, top + 30.0 * s, 13.0 * s, ui.accent);
                p.text_center(
                    &n,
                    &p.f.head,
                    [cx + 9.0 * s, top + 17.0 * s, 26.0 * s, 26.0 * s],
                    ui.on_accent,
                );
            } else {
                p.text_center(
                    &n,
                    &p.f.head,
                    [cx + 9.0 * s, top + 17.0 * s, 26.0 * s, 26.0 * s],
                    ui.text,
                );
            }
        }
        let tasks: Vec<&planner::Task> = self
            .board
            .tasks_for_filter(View::Calendar, today, &self.filter)
            .into_iter()
            .filter(|t| only.is_none_or(|id| t.list == id) && self.matches_scope(t))
            .filter(|t| {
                t.due
                    .is_some_and(|d| d.day >= start && d.day < start.add(period))
            })
            .collect();
        // All day.
        let shown = if period == 1 { 10 } else { 3 };
        let mut band = 0usize;
        for i in 0..period {
            let n = tasks
                .iter()
                .filter(|t| {
                    t.due
                        .is_some_and(|d| d.day == start.add(i) && d.minute.is_none())
                })
                .count();
            band = band.max(if n > shown { shown + 1 } else { n });
        }
        let band_top = top + 50.0 * s;
        let band_h = (band.max(1) as f64) * 26.0 * s + 6.0 * s;
        p.wrapped(
            "All day",
            &p.f.tiny,
            x,
            band_top + 2.0 * s,
            gutter - 4.0 * s,
            ui.secondary,
        );
        p.fill(
            [x + gutter, band_top + band_h - s, width - gutter, s],
            0.0,
            ui.separator,
        );
        for i in 0..period {
            let day = start.add(i);
            let cx = x + gutter + i as f64 * col_w;
            let mut y = band_top + 2.0 * s;
            self.zone(p, [cx, band_top, col_w, band_h], Zone::Slot(day, None));
            let list: Vec<&&planner::Task> = tasks
                .iter()
                .filter(|t| t.due.is_some_and(|d| d.day == day && d.minute.is_none()))
                .collect();
            for (k, task) in list.iter().enumerate() {
                if k == shown {
                    break;
                }
                let r = [cx + 2.0 * s, y, col_w - 4.0 * s, 22.0 * s];
                let hit = Hit::Row(task.id);
                // Solid, filled with the accent: a day's task, no time.
                let mut fill = match (task.done, p.lit(hit)) {
                    (false, _) => ui.accent,
                    (true, false) => ui.control,
                    (true, true) => ui.card_hover,
                };
                if !task.done && p.lit(hit) {
                    fill.a *= 0.85;
                }
                p.fill(r, 11.0 * s, fill);
                let ink = if task.done {
                    ui.secondary
                } else {
                    ui.on_accent
                };
                p.text_mid(
                    &task.title,
                    &p.f.small,
                    r[0] + 10.0 * s,
                    r,
                    ink,
                    r[2] - 14.0 * s,
                );
                p.hit(r, hit);
                p.ring_if(hit, r, 11.0 * s);
                y += 26.0 * s;
            }
            if list.len() > shown {
                // The rest of the day's, a press away.
                let hit = Hit::CalMore(day.number());
                let r = [cx + 2.0 * s, y, col_w - 4.0 * s, 22.0 * s];
                let more = list.len() - shown;
                let words = format!("{} {more}", tr("More tasks:"));
                let words = if p.measure(&words, &p.f.small) > r[2] - 14.0 * s {
                    format!("+{more}")
                } else {
                    words
                };
                p.fill(
                    r,
                    11.0 * s,
                    if p.lit(hit) { ui.nav_hover } else { ui.control },
                );
                p.text_mid(
                    &words,
                    &p.f.small,
                    r[0] + 10.0 * s,
                    r,
                    ui.accent,
                    r[2] - 14.0 * s,
                );
                p.hit(r, hit);
                p.ring_if(hit, r, 11.0 * s);
            }
        }
        // Hours.
        let grid_top = band_top + band_h + 4.0 * s;
        // From 7 to 23, and as far as a task before or after needs.
        let hours = tasks
            .iter()
            .filter_map(|t| t.due.and_then(|d| d.minute))
            .map(|m| m / 60);
        let first = hours.clone().min().unwrap_or(7).min(7);
        let last = if hours.max() >= Some(23) { 24 } else { 23 };
        let hour_h = ((bottom - grid_top - 16.0 * s) / f64::from(last - first)).max(30.0 * s);
        // Room for the first hour's words above its line.
        let gy = grid_top + 8.0 * s - if only.is_none() { self.scroll } else { 0.0 };
        p.clip([x, grid_top, width, bottom - grid_top]);
        for hour in first..=last {
            let y = gy + f64::from(hour - first) * hour_h;
            p.fill([x + gutter, y, width - gutter, s], 0.0, ui.separator);
            p.text(
                &planner::time_words(hour % 24 * 60, p.twelve),
                &p.f.tiny,
                x,
                y - 6.0 * s,
                ui.secondary,
                gutter - 6.0 * s,
            );
            if hour < last {
                for i in 0..period {
                    let cx = x + gutter + i as f64 * col_w;
                    self.zone(
                        p,
                        [cx, y, col_w, hour_h],
                        Zone::Slot(start.add(i), Some(hour)),
                    );
                    p.hit(
                        [cx, y, col_w, hour_h],
                        Hit::CalSlot(start.add(i).number(), hour),
                    );
                    if p.lit(Hit::CalSlot(start.add(i).number(), hour)) {
                        p.fill(
                            [cx + 1.0 * s, y + 1.0 * s, col_w - 2.0 * s, hour_h - 2.0 * s],
                            3.0 * s,
                            ui.nav_hover,
                        );
                    }
                }
            }
        }
        for i in 0..=period {
            let cx = x + gutter + i as f64 * col_w;
            p.fill(
                [cx, gy, s, f64::from(last - first) * hour_h],
                0.0,
                ui.separator,
            );
        }
        for task in &tasks {
            let Some(Due {
                day,
                minute: Some(minute),
            }) = task.due
            else {
                continue;
            };
            let i = day.number() - start.number();
            let cx = x + gutter + i as f64 * col_w;
            let y = gy + (f64::from(minute) / 60.0 - f64::from(first)) * hour_h;
            let r = [
                cx + 3.0 * s,
                y + 1.0 * s,
                col_w - 6.0 * s,
                (hour_h - 2.0 * s).max(26.0 * s),
            ];
            let hit = Hit::Row(task.id);
            // An outlined block with a bar at its left: a task at a time.
            p.fill(r, 4.0 * s, ui.card);
            p.fill(
                r,
                4.0 * s,
                D2D1_COLOR_F {
                    a: 0.16,
                    ..ui.accent
                },
            );
            if p.lit(hit) {
                p.fill(r, 4.0 * s, ui.card_hover);
            }
            p.fill([r[0], r[1], 4.0 * s, r[3]], 2.0 * s, ui.accent);
            let ink = if task.done { ui.secondary } else { ui.text };
            p.text(
                &task.title,
                &p.f.small,
                r[0] + 10.0 * s,
                r[1] + 3.0 * s,
                ink,
                r[2] - 14.0 * s,
            );
            if r[3] > 34.0 * s {
                let mut words = planner::time_words(minute, p.twelve);
                if task.remind.is_some() {
                    words.push_str("  \u{1F514}");
                }
                p.text(
                    &words,
                    &p.f.tiny,
                    r[0] + 10.0 * s,
                    r[1] + 19.0 * s,
                    ui.secondary,
                    r[2] - 14.0 * s,
                );
            }
            p.hit(r, hit);
            p.ring_if(hit, r, SMALL * s);
        }
        // Now: a line across today.
        if today >= start && today < start.add(period) {
            let i = today.number() - start.number();
            let y = gy + (f64::from(p.now.minute) / 60.0 - f64::from(first)) * hour_h;
            let cx = x + gutter + i as f64 * col_w;
            p.fill([cx, y, col_w, 2.0 * s], 1.0 * s, p.ui.accent_error());
            p.circle(cx, y + 1.0 * s, 4.0 * s, p.ui.accent_error());
        }
        p.unclip();
        grid_top - top + 8.0 * s + f64::from(last - first) * hour_h
    }

    /// The right: the open task, all its parts.
    fn draw_panel(&self, p: &Painter, id: u32) {
        let s = p.s;
        let ui = p.ui;
        let Some(task) = self.board.task(id) else {
            return;
        };
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let full = self.full_task();
        let over = full || self.panel_over();
        let width = if full {
            w
        } else if over {
            (PANEL * s).min(w - 24.0 * s)
        } else {
            self.panel_width()
        };
        let left = w - width;
        let top = if full { 0. } else { PANEL_TOP * s };
        if over && !self.board_dialog() {
            p.fill([0.0, 0.0, left, h], 0.0, color(0.0, 0.0, 0.0, 0.25));
            p.hit([0.0, 0.0, left, h], Hit::Scrim);
            p.fill([left, top, width, h - top], 0.0, ui.background);
        }
        let modal = self.board_dialog() && !full;
        let panel = if modal {
            let pw = (w - 48. * s).min(1100. * s);
            let ph = (h - 48. * s).min(880. * s);
            p.fill([0., 0., w, h], 0., color(0., 0., 0., 0.40));
            self.targets.borrow_mut().clear();
            p.hit([0., 0., w, h], Hit::Scrim);
            [(w - pw) / 2., (h - ph) / 2., pw, ph]
        } else if full {
            [0., 0., w, h]
        } else {
            [left + 8.0 * s, top, width - 16.0 * s, h - top - 10.0 * s]
        };
        let radius = if modal { LARGE } else { RADIUS } * s;
        p.fill(panel, radius, ui.card);
        p.stroke(panel, radius, ui.stroke);
        p.hit(panel, Hit::Scrim.not_scrim());
        self.panel_rect.set(panel);
        let margin = if full {
            (w * 0.05).max((w - 1180. * s) / 2.)
        } else {
            16. * s
        };
        let x = panel[0] + margin;
        let inner = panel[2] - 2. * margin;
        let discussion = (modal || full)
            && inner >= 780. * s
            && self
                .board
                .list(task.list)
                .is_some_and(|l| l.kind == Kind::Board);
        let discussion_w = (inner * 0.34).clamp(280. * s, 380. * s);
        let inner = if discussion {
            inner - discussion_w - 40. * s
        } else {
            inner
        };
        let mut y = panel[1] + 12.0 * s - self.panel_scroll;
        let discussion_y = y + 48. * s;
        p.clip(panel);
        let writable = self.board.task_writable(id);
        // Where it is (a button that moves it), and close.
        let list_name = self
            .board
            .list(task.list)
            .map(|l| l.name.clone())
            .unwrap_or_default();
        let place = format!(
            "{} \u{203A} {}",
            match self.board.list(task.list) {
                Some(l) if l.kind == Kind::Board => self.board.space_name(&l.space),
                _ => tr("My lists"),
            },
            tr(&list_name)
        );
        let lw = (p.measure(&place, &p.f.small) + 34.0 * s).min(inner - 90.0 * s);
        let lr = [x - 6.0 * s, y, lw, 28.0 * s];
        if p.lit(Hit::ListButton) {
            p.fill(lr, SMALL * s, ui.nav_hover);
        }
        p.text_mid(
            &place,
            &p.f.small,
            lr[0] + 6.0 * s,
            lr,
            ui.secondary,
            lr[2] - 28.0 * s,
        );
        p.icon(
            "isle-chevron-down-symbolic",
            lr[0] + lr[2] - 20.0 * s,
            lr[1] + 7.0 * s,
            14.0 * s,
            ui.secondary,
        );
        p.hit(lr, Hit::ListButton);
        p.ring_if(Hit::ListButton, lr, SMALL * s);
        p.button_icon(
            [
                panel[0] + panel[2] - 44.0 * s,
                y - 2.0 * s,
                34.0 * s,
                32.0 * s,
            ],
            "isle-close-symbolic",
            Hit::Close,
        );
        let toggle = [panel[0] + panel[2] - 84. * s, y - 2. * s, 34. * s, 32. * s];
        p.fill(
            toggle,
            8. * s,
            if p.lit(Hit::ExpandTask) {
                ui.nav_on
            } else {
                ui.control
            },
        );
        p.text_center(if full { "↙" } else { "↗" }, &p.f.title, toggle, ui.accent);
        p.hit(toggle, Hit::ExpandTask);
        p.ring_if(Hit::ExpandTask, toggle, 8. * s);
        y += if full { 62. * s } else { 38. * s };
        // The circle and the title.
        self.check(p, task.id, task.done, x, y + 4.0 * s);
        let tr_ = [x + 30.0 * s, y - 2.0 * s, inner - 30.0 * s, 32.0 * s];
        if self.edit == Some(Edit::Title) {
            p.field(tr_, &self.text, "Task title", true);
            y += 36.0 * s;
            if let Some((Edit::Title, words)) = self.error {
                p.text(words, &p.f.small, tr_[0], y, ui.accent_error(), tr_[2]);
                y += 18.0 * s;
            }
        } else {
            // Keep the original title intact when editing or syncing a multiline task.
            let (headline, body) = task
                .title
                .trim()
                .split_once('\n')
                .unwrap_or((&task.title, ""));
            let mut used = p.wrapped(
                headline.trim_end(),
                if full { &p.f.big } else { &p.f.title },
                tr_[0],
                y,
                tr_[2],
                if task.done { ui.secondary } else { ui.text },
            );
            if !body.trim().is_empty() {
                used += 8. * s;
                used += p.wrapped(
                    body.trim(),
                    &p.f.body,
                    tr_[0],
                    y + used,
                    tr_[2],
                    if task.done { ui.secondary } else { ui.text },
                );
            }
            p.hit([tr_[0], y, tr_[2], used], Hit::Title);
            p.ring_if(Hit::Title, [tr_[0], y, tr_[2], used], SMALL * s);
            y += used + 10.0 * s;
        }
        if !writable {
            y += p.wrapped(
                "You can only view this space: changes made here are not kept.",
                &p.f.small,
                x,
                y,
                inner,
                ui.secondary,
            ) + 8.0 * s;
        }
        let start = y + 10. * s;
        let split = full && !discussion && inner >= 780. * s;
        let prop_width = if split {
            (inner * 0.32).clamp(300. * s, 364. * s)
        } else {
            inner
        };
        let shared = self
            .board
            .list(task.list)
            .is_some_and(|l| l.kind == Kind::Board);
        let props_end = {
            let x = if split {
                x + inner - prop_width + 14. * s
            } else {
                x
            };
            let inner = if split { prop_width - 28. * s } else { inner };
            if split {
                y = start + 10. * s;
            }
            // What can be set, each a chip as wide as its words, one after another: due and reminder never one.
            let chip = 32. * s;
            let mut cx = x;
            let mut field = |y: &mut f64,
                             icon: &'static str,
                             label: &str,
                             value: &str,
                             set: bool,
                             hit: Hit,
                             clear: Option<Hit>| {
                let text = tr(
                    if set && !value.is_empty() && !matches!(hit, Hit::MyDayButton) {
                        value
                    } else {
                        label
                    },
                );
                let after = if clear.is_some() { 34. } else { 14. } * s;
                let wide = (p.measure(&text, &p.f.small) + 34. * s + after).min(inner);
                if cx > x && cx + wide > x + inner {
                    cx = x;
                    *y += chip + 6. * s;
                }
                let r = [cx, *y, wide, chip];
                p.fill(
                    r,
                    chip / 2.,
                    if p.lit(hit) {
                        ui.nav_hover
                    } else if set {
                        ui.nav_on
                    } else {
                        ui.control
                    },
                );
                p.icon(
                    icon,
                    cx + 11. * s,
                    *y + 8. * s,
                    16. * s,
                    if set { ui.accent } else { ui.secondary },
                );
                p.text_mid(
                    &text,
                    &p.f.small,
                    cx + 33. * s,
                    r,
                    if set { ui.accent } else { ui.text },
                    wide - 33. * s - after + 2. * s,
                );
                p.hit(r, hit);
                p.ring_if(hit, r, chip / 2.);
                if let Some(clear) = clear {
                    p.remove_chip([cx + wide - 29. * s, *y + 4. * s, 24. * s, 24. * s], clear);
                }
                cx += wide + 6. * s;
            };
            let due = task
                .due
                .map(|d| planner::due_words(d, p.now.day, p.lang, p.twelve))
                .unwrap_or_else(|| tr("Add due date"));
            field(
                &mut y,
                "isle-calendar",
                "Due",
                &due,
                task.due.is_some(),
                Hit::DueButton,
                task.due.map(|_| Hit::DueClear),
            );
            let remind = task
                .remind
                .map(|r| planner::exact(r.at, p.lang, p.twelve))
                .unwrap_or_else(|| tr("Off"));
            field(
                &mut y,
                if task.remind.is_some() {
                    "isle-bell-fill"
                } else {
                    "isle-bell"
                },
                "Remind me",
                &remind,
                task.remind.is_some(),
                Hit::RemindButton,
                task.remind.map(|_| Hit::RemindOff),
            );
            if let Some(r) = task.remind {
                field(
                    &mut y,
                    "isle-reset",
                    "Repeat",
                    &tr(r.repeat.name()),
                    r.repeat != Repeat::Never,
                    Hit::RepeatButton,
                    None,
                );
            }
            field(
                &mut y,
                "isle-sun-symbolic",
                if task.my_day {
                    "In My day"
                } else {
                    "Add to My day"
                },
                if task.my_day { "\u{2713}" } else { "" },
                task.my_day,
                Hit::MyDayButton,
                None,
            );
            field(
                &mut y,
                if task.pinned {
                    "isle-pin-fill"
                } else {
                    "isle-pin"
                },
                if task.pinned { "Pinned" } else { "Pin" },
                "",
                task.pinned,
                Hit::PinButton,
                None,
            );
            if let Some(column) = self
                .board
                .list(task.list)
                .and_then(|l| l.columns.get(task.column))
            {
                field(
                    &mut y,
                    "isle-board",
                    "Column",
                    &format!("{}: {}", tr("Column"), column.name),
                    true,
                    Hit::StageButton,
                    None,
                );
            }
            // Who it is for: only where others may change tasks too.
            if shared {
                let names: Vec<String> = task
                    .assignees
                    .iter()
                    .map(|p| self.board.person_name(p))
                    .filter(|n| !n.is_empty())
                    .collect();
                let value = if names.is_empty() {
                    tr("Nobody")
                } else {
                    names.join(", ")
                };
                field(
                    &mut y,
                    "isle-people",
                    "Assigned to",
                    &value,
                    !names.is_empty(),
                    Hit::AssignButton,
                    None,
                );
            }
            if writable {
                for (pc, label, tag, icon) in [
                    (true, "On PC unlock", "ondaero-pc", "isle-laptop-symbolic"),
                    (
                        false,
                        "On phone unlock",
                        "ondaero-phone",
                        "isle-smartphone-symbolic",
                    ),
                ] {
                    let on = task.tags.iter().any(|v| v == tag);
                    field(&mut y, icon, label, "", on, Hit::Device(pc), None);
                }
            }
            y += chip + 10. * s;
            // Tags.
            let mut tx = x;
            for (i, tag) in task.tags.iter().enumerate() {
                if writable && matches!(tag.as_str(), "ondaero-pc" | "ondaero-phone") {
                    continue;
                }
                let tw = (p.measure(tag, &p.f.small) + 34.0 * s).min(inner);
                if tx + tw > x + inner {
                    tx = x;
                    y += 30.0 * s;
                }
                let t = [tx, y, tw, 24.0 * s];
                p.fill(t, 12.0 * s, ui.nav_on);
                p.text_mid(tag, &p.f.small, tx + 10.0 * s, t, ui.text, tw - 30.0 * s);
                if writable {
                    p.remove_chip(
                        [tx + tw - 24.0 * s, y + 2.0 * s, 20.0 * s, 20.0 * s],
                        Hit::TagRemove(i),
                    );
                }
                tx += tw + 6.0 * s;
            }
            if tx
                + if self.edit == Some(Edit::Tag) {
                    200.
                } else {
                    140.
                } * s
                > x + inner
            {
                tx = x;
                y += 30. * s;
            }
            if self.edit == Some(Edit::Tag) {
                let t = [tx, y, (200.0 * s).min(x + inner - tx), 28.0 * s];
                self.entry(p, t, "Tag", "Add", None);
                tx += 206.0 * s;
            } else {
                let label = tr("+ Tag");
                let tw = p.measure(&label, &p.f.small) + 20.0 * s;
                let t = [tx, y, tw, 24.0 * s];
                if p.lit(Hit::TagAdd) {
                    p.fill(t, 12.0 * s, ui.nav_hover);
                }
                p.stroke(t, 12.0 * s, ui.stroke);
                p.text_center(&label, &p.f.small, t, ui.secondary);
                p.hit(t, Hit::TagAdd);
                p.ring_if(Hit::TagAdd, t, 12.0 * s);
            }
            let _ = tx;
            y += 36.0 * s;
            y
        };
        let inner = if split {
            inner - prop_width - 32. * s
        } else {
            inner
        };
        if split {
            y = start;
            p.stroke(
                [
                    x + inner + 32. * s,
                    start,
                    prop_width,
                    (props_end - start).max(1.),
                ],
                14. * s,
                ui.stroke,
            );
        }
        let section = |x: f64, y: &mut f64, width: f64, icon, label: &str, divide: bool| {
            if divide {
                p.fill([x, *y, width, s], 0., ui.stroke);
                *y += 12. * s;
            }
            p.icon(icon, x, *y + s, 16. * s, ui.accent);
            p.text(label, &p.f.head, x + 24. * s, *y, ui.text, width - 24. * s);
        };
        // The note: words on the card itself, typed where they are pressed and kept as they are typed.
        let active = self.edit == Some(Edit::Note);
        let blank = !active && task.note.is_empty();
        let note = if active {
            self.text.clone()
        } else if blank {
            tr("Add a note")
        } else {
            task.note.clone()
        };
        let layout = Text::wrapped(p.g, &note, &p.f.body, 0., inner.max(10.)).ok();
        let minimum = if full {
            (h * 0.22).clamp(120. * s, 280. * s)
        } else if active {
            96. * s
        } else {
            40. * s
        };
        let height = minimum.max(layout.as_ref().map_or(0., |l| l.height) + 20. * s);
        let nr = [x - 10. * s, y, inner + 20. * s, height];
        if active || p.lit(Hit::Note) {
            p.fill(nr, 10. * s, ui.control);
        }
        p.hit(nr, Hit::Note);
        let (nx, ny) = (x, y + 10. * s);
        if let Some(layout) = &layout {
            if active {
                let (caret, anchor) = p.typing_in(&note, true);
                p.selection(layout, &note, caret, anchor, nx, ny);
            }
            let _ = layout.draw(p.c, nx, ny, if blank { ui.secondary } else { ui.text });
            // An address opens with a click; while the note is typed in, it is words like the others.
            if !active && !blank {
                for (i, link) in planner::links_in(&note).into_iter().enumerate() {
                    for b in super::field::parts(layout, &note, link) {
                        let r = [
                            nx + f64::from(b.left),
                            ny + f64::from(b.top),
                            f64::from(b.width),
                            f64::from(b.height),
                        ];
                        p.fill(
                            r,
                            0.,
                            if p.lit(Hit::Note) {
                                ui.control
                            } else {
                                ui.card
                            },
                        );
                        p.clip_inner(r, || {
                            let _ = layout.draw(p.c, nx, ny, ui.accent);
                        });
                        p.fill([r[0], r[1] + r[3] - 2. * s, r[2], s], 0., ui.accent);
                        p.hit(r, Hit::NoteLink(i));
                        p.ring_if(Hit::NoteLink(i), r, 3. * s);
                    }
                }
            }
        }
        if active {
            // The caret, where it is in the note (on the first line while it is empty).
            let (caret, _) = p.typing_in(&note, true);
            let (cx, top, line) = match &layout {
                // After a line break: the start of the new line, under the one before.
                Some(t) if note[..caret].ends_with('\n') => {
                    let (_, top) = super::field::point_of(t, &note, caret - 1);
                    let line = super::field::line_at(t, &note, caret - 1);
                    (0.0, top + line, line)
                }
                Some(t) if !note.is_empty() => {
                    let (cx, top) = super::field::point_of(t, &note, caret);
                    (cx, top, super::field::line_at(t, &note, caret))
                }
                _ => (0.0, 0.0, 0.0),
            };
            let line = if line > 0.0 { line } else { 20. * s };
            p.fill([nx + cx, ny + top, 1.5 * s, line], 0.0, ui.text);
            if note.is_empty() {
                p.text(
                    "Add a note",
                    &p.f.body,
                    nx + 3. * s,
                    ny,
                    ui.secondary,
                    inner,
                );
            }
        }
        if let Some(layout) = layout {
            let words = if blank { String::new() } else { note };
            self.note_laid.replace(Some((layout, words, nx, ny)));
        }
        p.ring_if(Hit::Note, nr, 10. * s);
        y += height + 4. * s;
        if active {
            p.text("Saved as you type", &p.f.small, x, y, ui.secondary, inner);
            y += 18. * s;
        }
        y += 10. * s;
        // What is not on the task yet is one press away, and takes no room of its own.
        let step_draft = self.draft(Edit::Subtask);
        let steps =
            !task.subtasks.is_empty() || self.edit == Some(Edit::Subtask) || !step_draft.is_empty();
        let files = !task.attachments.is_empty();
        if writable && (!steps || (!files && self.board.online)) {
            let mut bx = x;
            for (label, icon, hit, shown) in [
                ("Add subtask", "isle-plus-symbolic", Hit::SubAdd, !steps),
                (
                    "Add file",
                    "isle-file",
                    Hit::FileAdd,
                    !files && self.board.online,
                ),
            ] {
                if !shown {
                    continue;
                }
                let wide = (p.measure(&tr(label), &p.f.body) + 46. * s).min(inner);
                if bx > x && bx + wide > x + inner {
                    bx = x;
                    y += 40. * s;
                }
                p.pill_button([bx, y, wide, 34. * s], icon, label, hit, false);
                bx += wide + 8. * s;
            }
            y += 46. * s;
        }
        // Subtasks: how many done, a bar, each with its circle, then a field.
        if steps {
            let done = task.subtasks.iter().filter(|s| s.done).count();
            section(
                x,
                &mut y,
                inner,
                "isle-check-symbolic",
                &format!("{} {}/{}", tr("Subtasks"), done, task.subtasks.len()),
                true,
            );
            y += 22.0 * s;
            p.fill([x, y, inner, 3.0 * s], 1.5 * s, ui.control);
            if !task.subtasks.is_empty() {
                p.fill(
                    [
                        x,
                        y,
                        inner * done as f64 / task.subtasks.len() as f64,
                        3.0 * s,
                    ],
                    1.5 * s,
                    ui.accent,
                );
            }
            y += 10.0 * s;
            for (i, sub) in task.subtasks.iter().enumerate() {
                let r = [x - 6.0 * s, y, inner + 12.0 * s, 30.0 * s];
                let hit = Hit::SubCheck(i);
                if p.lit(hit) {
                    p.fill(r, SMALL * s, ui.nav_hover);
                }
                // Under the pointer: it can be dragged to another place.
                if writable && task.subtasks.len() > 1 && (p.lit(hit) || p.lit(Hit::SubTitle(i))) {
                    for dx in [-12., -7.] {
                        for dy in [10., 15., 20.] {
                            p.circle(x + dx * s, y + dy * s, 1.3 * s, ui.secondary);
                        }
                    }
                }
                let d = 16.0 * s;
                if sub.done {
                    p.circle(x + d / 2.0, y + 15.0 * s, d / 2.0, ui.accent);
                    p.icon(
                        "isle-check-symbolic",
                        x + 2.0 * s,
                        y + 9.0 * s,
                        12.0 * s,
                        ui.on_accent,
                    );
                } else {
                    p.stroke_width([x, y + 7.0 * s, d, d], d / 2.0, ui.secondary, 1.5 * s);
                }
                let title = [x + 22. * s, y, inner - 54. * s, 30. * s];
                if self.edit == Some(Edit::RenameStep(i)) && self.step_id == sub.id {
                    self.entry(p, title, "Subtask", "Save", None);
                } else {
                    let tw = p.text_mid(
                        &sub.title,
                        &p.f.body,
                        x + 26. * s,
                        r,
                        if sub.done { ui.secondary } else { ui.text },
                        inner - 62. * s,
                    );
                    if sub.done {
                        p.fill([x + 26. * s, y + 15. * s, tw, s], 0., ui.secondary);
                    }
                }
                if writable {
                    let check = [r[0], y, 28. * s, r[3]];
                    p.hit(check, hit);
                    p.ring_if(hit, check, 4. * s);
                    if self.edit != Some(Edit::RenameStep(i)) || self.step_id != sub.id {
                        p.hit(title, Hit::SubTitle(i));
                        p.ring_if(Hit::SubTitle(i), title, 4. * s);
                    }
                    p.remove_button(
                        [r[0] + r[2] - 30.0 * s, y + 3.0 * s, 26.0 * s, 24.0 * s],
                        Hit::SubRemove(i),
                    );
                }
                y += 30.0 * s;
            }
            if writable && task.subtasks.len() < 100 {
                let sr = [x - 6.0 * s, y, inner + 12.0 * s, 30.0 * s];
                if self.edit == Some(Edit::Subtask) {
                    p.hit(sr, Hit::SubAdd);
                    self.entry(p, sr, "Subtask", "Add", None);
                } else {
                    if p.lit(Hit::SubAdd) {
                        p.fill(sr, SMALL * s, ui.nav_hover);
                    }
                    p.icon("isle-plus-symbolic", x, y + 7.0 * s, 16.0 * s, ui.accent);
                    let words = if step_draft.is_empty() {
                        "Add subtask"
                    } else {
                        step_draft
                    };
                    p.text_mid(words, &p.f.body, x + 26.0 * s, sr, ui.accent, inner);
                }
                if self.edit != Some(Edit::Subtask) {
                    p.hit(sr, Hit::SubAdd);
                    p.ring_if(Hit::SubAdd, sr, SMALL * s);
                }
                y += 40.0 * s;
            } else {
                y += 12. * s;
            }
        }
        y = self.draw_given(p, id, x, y, inner);
        // Files: each opens on a click; those who may change the task put and take them.
        if files {
            section(
                x,
                &mut y,
                inner,
                "isle-file",
                &format!("{} {}", tr("Files"), task.attachments.len()),
                true,
            );
            y += 24.0 * s;
            for (i, file) in task.attachments.iter().enumerate() {
                let r = [x - 6.0 * s, y, inner + 12.0 * s, 30.0 * s];
                let hit = Hit::FileOpen(i);
                if p.lit(hit) {
                    p.fill(r, SMALL * s, ui.nav_hover);
                }
                p.icon(
                    if file.mime.starts_with("image/") {
                        "isle-image"
                    } else {
                        "isle-file"
                    },
                    x,
                    y + 6.0 * s,
                    18.0 * s,
                    ui.secondary,
                );
                let size = size_words(file.size);
                let sw = p.measure(&size, &p.f.small);
                let room = inner - 30.0 * s - sw - if writable { 44.0 } else { 12.0 } * s;
                p.text_mid(
                    &file.name,
                    &p.f.body,
                    x + 26.0 * s,
                    r,
                    ui.text,
                    room.max(40.0 * s),
                );
                let right = r[0] + r[2] - if writable { 40.0 } else { 10.0 } * s;
                p.text_mid(&size, &p.f.small, right - sw, r, ui.secondary, sw + 2.0 * s);
                p.hit(r, hit);
                p.ring_if(hit, r, SMALL * s);
                if writable {
                    p.remove_button(
                        [r[0] + r[2] - 34.0 * s, y + 3.0 * s, 28.0 * s, 24.0 * s],
                        Hit::FileRemove(i),
                    );
                }
                y += 30.0 * s;
            }
            if writable && self.board.online {
                let fr = [x - 6.0 * s, y, inner + 12.0 * s, 30.0 * s];
                if p.lit(Hit::FileAdd) {
                    p.fill(fr, SMALL * s, ui.nav_hover);
                }
                p.icon("isle-plus-symbolic", x, y + 7.0 * s, 16.0 * s, ui.accent);
                p.text_mid("Add file", &p.f.body, x + 26.0 * s, fr, ui.accent, inner);
                p.hit(fr, Hit::FileAdd);
                p.ring_if(Hit::FileAdd, fr, SMALL * s);
                y += 30.0 * s;
            }
        }
        // Comments: where the space is shared, or there are some already (an assistant's word).
        let mut discussion_end = 0.0_f64;
        if shared || self.board.comments.get(&id).is_some_and(|c| !c.is_empty()) {
            let (x, inner, mut y) = if discussion {
                let start = x + inner + 40. * s;
                p.fill(
                    [start - 20. * s, panel[1] + 48. * s, s, panel[3] - 62. * s],
                    0.,
                    ui.separator,
                );
                (start, discussion_w, discussion_y)
            } else {
                (x, inner, y + 14. * s)
            };
            section(x, &mut y, inner, "isle-chat", "Comments", !discussion);
            y += 24.0 * s;
            let none = Vec::new();
            let comments = self.board.comments.get(&id).unwrap_or(&none);
            if comments.is_empty() {
                y += p.wrapped("No comments yet", &p.f.small, x, y, inner, ui.secondary) + 10. * s;
            }
            for (i, comment) in comments.iter().enumerate() {
                let mine = comment.by == self.board.me.0;
                let when = at_of_ms(comment.created_ms)
                    .map(|at| planner::at_words(at, p.now.day, p.lang, p.twelve))
                    .unwrap_or_default();
                let who = if comment.by_name.is_empty() {
                    self.board.person_name(&comment.by)
                } else {
                    comment.by_name.clone()
                };
                // An assistant wrote it with that account: its name first, on a square instead of a face.
                let who = match &comment.agent {
                    Some(agent) => {
                        let r = [x, y, 26. * s, 26. * s];
                        p.fill(r, 7. * s, color(0.34, 0.36, 0.42, 1.));
                        p.icon(
                            agent.icon(),
                            x + 5. * s,
                            y + 5. * s,
                            16. * s,
                            color(1., 1., 1., 1.),
                        );
                        let mark = tr(if agent.ai { "AI" } else { "API key" });
                        format!("{} ({mark}) \u{2022} {who}", agent.name)
                    }
                    None => {
                        p.avatar(&who, [x, y, 26. * s, 26. * s]);
                        who
                    }
                };
                let x = x + 34. * s;
                let inner = inner - 34. * s;
                p.text(
                    &format!("{who} \u{2022} {when}"),
                    &p.f.small,
                    x,
                    y,
                    ui.secondary,
                    inner - 34.0 * s,
                );
                if mine {
                    p.remove_button(
                        [x + inner - 26.0 * s, y - 4.0 * s, 26.0 * s, 22.0 * s],
                        Hit::CommentRemove(i),
                    );
                }
                y += 18.0 * s;
                y += p.wrapped(&comment.text, &p.f.body, x, y, inner, ui.text) + 10.0 * s;
            }
            if writable && self.board.online {
                let cr = [x - 6.0 * s, y, inner + 12.0 * s, 32.0 * s];
                p.fill(cr, 10. * s, ui.control);
                if self.edit == Some(Edit::Comment) {
                    p.hit(cr, Hit::CommentAdd);
                    self.entry(p, cr, "Write a comment", "Send", None);
                } else {
                    if p.lit(Hit::CommentAdd) {
                        p.fill(cr, SMALL * s, ui.nav_hover);
                    }
                    p.icon("isle-text", x, y + 8.0 * s, 16.0 * s, ui.accent);
                    p.text_mid(
                        self.board
                            .comment_drafts
                            .get(&id)
                            .map_or("Write a comment", String::as_str),
                        &p.f.body,
                        x + 26.0 * s,
                        cr,
                        ui.accent,
                        inner,
                    );
                }
                if self.edit != Some(Edit::Comment) {
                    p.hit(cr, Hit::CommentAdd);
                    p.ring_if(Hit::CommentAdd, cr, SMALL * s);
                }
                y += 34.0 * s;
            }
            discussion_end = y;
        }
        if !discussion {
            y = y.max(discussion_end);
        }
        // Done and delete at the end.
        y += 10. * s;
        p.fill([x, y, inner, s], 0., ui.stroke);
        y += 12. * s;
        let half = (inner - 8.0 * s) / 2.0;
        p.pill_button(
            [x, y, half, 34.0 * s],
            "isle-check-symbolic",
            if task.done {
                "Mark as not done"
            } else {
                "Mark as done"
            },
            Hit::Done,
            !task.done,
        );
        if writable {
            p.pill_button(
                [x + half + 8.0 * s, y, half, 34.0 * s],
                "isle-trash",
                "Delete",
                Hit::Delete,
                false,
            );
        }
        y = (y + 50. * s)
            .max(props_end + 16. * s)
            .max(discussion_end + 16. * s);
        p.unclip();
        let overflow = (y + self.panel_scroll - panel[1] - panel[3]).max(0.);
        self.most_panel.set(overflow);
        if overflow > 0. && panel[3] > 64. * s {
            let track = panel[3] - 24. * s;
            let thumb = (track * panel[3] / (panel[3] + overflow)).max(32. * s);
            let offset = (track - thumb) * (self.panel_scroll / overflow).min(1.);
            p.fill(
                [
                    panel[0] + panel[2] - 7. * s,
                    panel[1] + 12. * s + offset,
                    3. * s,
                    thumb,
                ],
                1.5 * s,
                ui.secondary,
            );
        }
    }

    fn draw_suggestions(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let over = self.panel_over();
        let width = if over {
            (PANEL * s).min(w - 24.0 * s)
        } else {
            PANEL * s
        };
        let left = w - width;
        let top = PANEL_TOP * s;
        if over {
            p.fill([0.0, 0.0, left, h], 0.0, color(0.0, 0.0, 0.0, 0.25));
            p.hit([0.0, 0.0, left, h], Hit::Scrim);
            p.fill([left, top, width, h - top], 0.0, ui.background);
        }
        let panel = [left + 8.0 * s, top, width - 16.0 * s, h - top - 10.0 * s];
        p.fill(panel, RADIUS * s, ui.card);
        p.stroke(panel, RADIUS * s, ui.stroke);
        let x = panel[0] + 16.0 * s;
        let inner = panel[2] - 32.0 * s;
        let mut y = panel[1] + 14.0 * s;
        p.icon("isle-sparkle-symbolic", x, y + 2.0 * s, 18.0 * s, ui.accent);
        p.text(
            "Suggestions",
            &p.f.head,
            x + 26.0 * s,
            y + 2.0 * s,
            ui.text,
            inner - 70.0 * s,
        );
        p.button_icon(
            [
                panel[0] + panel[2] - 44.0 * s,
                y - 4.0 * s,
                34.0 * s,
                32.0 * s,
            ],
            "isle-close-symbolic",
            Hit::Close,
        );
        y += 30.0 * s;
        y += p.wrapped(
            "Overdue, due today and soon. Press + to add one to My day; nothing is added by itself.",
            &p.f.small,
            x,
            y,
            inner,
            ui.secondary,
        ) + 10.0 * s;
        let today = p.now.day;
        let found = self.board.suggestions(today);
        if found.is_empty() {
            p.wrapped(
                "Nothing to suggest right now.",
                &p.f.body,
                x,
                y + 10.0 * s,
                inner,
                ui.secondary,
            );
            return;
        }
        for task in found {
            let r = [x - 6.0 * s, y, inner + 12.0 * s, 52.0 * s];
            p.fill(r, RADIUS * s, ui.control);
            let hit = Hit::Row(task.id);
            if p.lit(hit) {
                p.fill(r, RADIUS * s, ui.card_hover);
            }
            p.hit(r, hit);
            p.ring_if(hit, r, RADIUS * s);
            let list = self
                .board
                .list(task.list)
                .map(|l| tr(&l.name))
                .unwrap_or_default();
            let due = task
                .due
                .map(|d| planner::due_words(d, today, p.lang, p.twelve))
                .unwrap_or_default();
            let late = task.due.is_some_and(|d| d.day < today);
            let dw = p.measure(&due, &p.f.small);
            p.text(
                &list,
                &p.f.tiny,
                x + 4.0 * s,
                y + 7.0 * s,
                ui.secondary,
                inner - 60.0 * s,
            );
            p.text(
                &task.title,
                &p.f.body,
                x + 4.0 * s,
                y + 22.0 * s,
                ui.text,
                inner - 60.0 * s - dw,
            );
            p.text(
                &due,
                &p.f.small,
                x + inner - 44.0 * s - dw,
                y + 24.0 * s,
                if late {
                    ui.accent_error()
                } else {
                    ui.secondary
                },
                dw + 2.0 * s,
            );
            let add = [x + inner - 34.0 * s, y + 12.0 * s, 32.0 * s, 28.0 * s];
            let hit = Hit::SuggestAdd(task.id);
            p.fill(
                add,
                14.0 * s,
                if p.lit(hit) { ui.accent } else { ui.nav_on },
            );
            p.icon(
                "isle-plus-symbolic",
                add[0] + 8.0 * s,
                add[1] + 6.0 * s,
                16.0 * s,
                if p.lit(hit) { ui.on_accent } else { ui.accent },
            );
            p.hit(add, hit);
            p.ring_if(hit, add, 14.0 * s);
            y += 58.0 * s;
        }
    }

    fn draw_toast(&self, p: &Painter, words: &str, undo: bool) {
        let s = p.s;
        let ui = p.ui;
        let (left, right) = self.middle();
        let words = tr(words);
        let tw = p.measure(&words, &p.f.body);
        let u = p.measure(&tr("Undo"), &p.f.head) + 28.0 * s;
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let around = if undo { u + 32.0 * s } else { 32.0 * s };
        let (x, width) = toast_place(left, right, w, tw + around, s);
        let r = [x, h - QUICK * s - 64.0 * s, width, 38.0 * s];
        p.fill(r, 19.0 * s, ui.text);
        p.text_mid(
            &words,
            &p.f.body,
            r[0] + 16.0 * s,
            r,
            ui.background,
            width - around + 2.0 * s,
        );
        if undo {
            let u = [r[0] + r[2] - u - 5.0 * s, r[1] + 5.0 * s, u, 28.0 * s];
            if p.lit(Hit::ToastUndo) {
                p.fill(u, 15.0 * s, paint::color(0.5, 0.5, 0.5, 0.25));
            }
            // The words' own colour: the accent hardly shows on this ground.
            p.stroke(u, 15.0 * s, ui.secondary);
            p.text_center("Undo", &p.f.head, u, ui.background);
            p.hit(u, Hit::ToastUndo);
            p.ring_if(Hit::ToastUndo, u, 15.0 * s);
        }
    }

    fn filter_options(&self) -> impl Iterator<Item = Filter> {
        [
            Filter::Everything,
            Filter::Open,
            Filter::Completed,
            Filter::Overdue,
            Filter::NoDate,
        ]
        .into_iter()
        .chain(self.board.tags().into_iter().map(Filter::Tag))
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
                .board
                .lists
                .iter()
                .map(|l| {
                    let indent = if l.kind == Kind::Board {
                        "    ".repeat(usize::from(l.depth) + 1)
                    } else {
                        String::new()
                    };
                    (
                        format!("{indent}{}", tr(&l.name)),
                        String::new(),
                        task.is_some_and(|t| t.list == l.id),
                    )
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
            PopKind::Row(id) => {
                let task = self.board.task(*id);
                let done = task.is_some_and(|t| t.done);
                let my_day = task.is_some_and(|t| t.my_day);
                let board = task
                    .and_then(|t| self.board.list(t.list))
                    .is_some_and(|l| l.kind == Kind::Board);
                let mut items = vec![
                    (
                        tr(if done {
                            "Mark as not done"
                        } else {
                            "Mark as done"
                        }),
                        String::new(),
                        false,
                    ),
                    (
                        tr(if my_day {
                            "Remove from My day"
                        } else {
                            "Add to My day"
                        }),
                        String::new(),
                        false,
                    ),
                    (tr("Due today"), String::new(), false),
                    (tr("Due tomorrow"), String::new(), false),
                    (tr("Remind me this evening"), String::new(), false),
                    (tr("Open"), String::new(), false),
                    (
                        tr("On PC unlock"),
                        String::new(),
                        task.is_some_and(|t| t.tags.iter().any(|x| x == "ondaero-pc")),
                    ),
                    (
                        tr("On phone unlock"),
                        String::new(),
                        task.is_some_and(|t| t.tags.iter().any(|x| x == "ondaero-phone")),
                    ),
                ];
                if board {
                    items.push((tr("Move to the next column"), String::new(), false));
                    items.push((tr("Move to the previous column"), String::new(), false));
                }
                items.push((tr("Delete"), "Del".to_owned(), false));
                items
            }
            PopKind::ColumnMenu(column) => {
                let mut items = Vec::new();
                if let Some(list) = self.board_shown()
                    && self.board.columns_editable(list)
                {
                    items.push((tr("Rename column"), String::new(), false));
                    if self.board.column_deletable(list, *column) {
                        items.push((tr("Delete column\u{2026}"), String::new(), false));
                    }
                }
                items
            }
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
            PopKind::Page => self
                .page_actions()
                .into_iter()
                .map(|(words, _, on)| (tr(words), String::new(), on))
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
            PopKind::Filter => self
                .filter_options()
                .map(|option| {
                    let label = if option == Filter::Everything {
                        tr("Everything")
                    } else {
                        filter_name(&option)
                    };
                    (label, String::new(), option == self.filter)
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
            PopKind::Due => Some("Due"),
            PopKind::List => Some("Move to"),
            PopKind::Repeat => Some("Repeat"),
            PopKind::Tag => Some("Tags"),
            PopKind::Filter => Some("Filter"),
            PopKind::Page => Some("This page"),
            PopKind::Stage => Some("Column"),
            PopKind::Assign => Some("Assigned to"),
            PopKind::Spaces
            | PopKind::Workspace(_)
            | PopKind::Row(_)
            | PopKind::ListMenu(_)
            | PopKind::ColumnMenu(_) => None,
        };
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
            + 56.0 * s;
        let width = width.min(w - 16.0 * s);
        let item_h = 34.0 * s;
        let height =
            items.len() as f64 * item_h + 12.0 * s + if title.is_some() { 30.0 * s } else { 0.0 };
        let mut x = (pop.under[0] + pop.under[2] - width).max(8.0 * s);
        if pop.under[0] + width < w - 8.0 * s && matches!(pop.kind, PopKind::Filter) {
            x = pop.under[0];
        }
        let mut y = pop.under[1] + pop.under[3] + 4.0 * s;
        if y + height > h - 8.0 * s {
            y = (pop.under[1] - height - 4.0 * s).max(8.0 * s);
        }
        // Open navigation menus beside the rail, leaving the team names visible.
        let sidebar = match pop.kind {
            PopKind::Spaces | PopKind::Workspace(_) => true,
            // A list's opens from its tools too.
            PopKind::ListMenu(_) => pop.under[0] < self.menu_width(),
            _ => false,
        };
        if sidebar {
            let rail = if self.menu_over && self.narrow() {
                nav::WIDTH * s
            } else {
                self.menu_width()
            };
            if rail + width + 16. * s <= w {
                x = rail + 8. * s;
                y = (pop.under[1] - 6. * s).clamp(8. * s, (h - height - 8. * s).max(8. * s));
            }
        }
        let box_ = [x, y, width, height];
        p.fill(box_, RADIUS * s, ui.card);
        p.stroke(box_, RADIUS * s, ui.stroke);
        p.hit(box_, Hit::Scrim.not_scrim());
        let mut iy = y + 6.0 * s;
        if let Some(title) = title {
            p.text(
                title,
                &p.f.head,
                x + 14.0 * s,
                iy + 6.0 * s,
                ui.secondary,
                width - 28.0 * s,
            );
            iy += 30.0 * s;
        }
        let space_actions = if matches!(pop.kind, PopKind::Spaces) {
            self.spaces_actions()
        } else {
            Vec::new()
        };
        for (i, (name, detail, on)) in items.iter().enumerate() {
            let r = [x + 4.0 * s, iy, width - 8.0 * s, item_h];
            let hit = Hit::Pop(i);
            if p.lit(hit) || p.focus == Some(hit) {
                p.fill(r, 7.0 * s, ui.nav_hover);
            }
            if let Some((_, action)) = space_actions.get(i) {
                let icon = match action {
                    Hit::NewWorkspace => "isle-plus-symbolic",
                    Hit::RefreshInvites => "isle-invite",
                    Hit::FoldAll => "isle-chevron-right-symbolic",
                    // A tick once it is on, as the other menus have it.
                    Hit::KeepOpen if *on => "isle-check-symbolic",
                    Hit::KeepOpen => "",
                    _ => "isle-mail",
                };
                if !icon.is_empty() {
                    p.icon(icon, r[0] + 8. * s, r[1] + 9. * s, 16. * s, ui.secondary);
                }
            } else if *on {
                p.icon(
                    "isle-check-symbolic",
                    r[0] + 8.0 * s,
                    r[1] + 9.0 * s,
                    16.0 * s,
                    ui.accent,
                );
            }
            p.text_mid(
                name,
                &p.f.body,
                r[0] + 32.0 * s,
                r,
                ui.text,
                r[2] - 40.0 * s,
            );
            if !detail.is_empty() {
                p.text_right(detail, &p.f.small, r[0] + r[2] - 10.0 * s, r, ui.accent);
            }
            p.hit(r, hit);
            p.ring_if(hit, r, 7.0 * s);
            iy += item_h;
        }
    }

    /// A box in the middle of the window, over a dimmed window; its rect.
    fn modal(&self, p: &Painter, width: f64, height: f64, at_top: bool) -> [f64; 4] {
        let s = p.s;
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        p.fill([0.0, 0.0, w, h], 0.0, color(0.0, 0.0, 0.0, 0.32));
        p.hit([0.0, 0.0, w, h], Hit::Scrim);
        let width = width.min(w - 24.0 * s);
        let height = height.min(h - 24.0 * s);
        let y = if at_top { 56.0 * s } else { (h - height) / 2.0 };
        let r = [(w - width) / 2.0, y, width, height];
        p.fill(r, LARGE * s, p.ui.card);
        p.stroke(r, LARGE * s, p.ui.stroke);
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
        }
    }

    fn draw_team(&self, p: &Painter, anchor: u32) {
        let s = p.s;
        let ui = p.ui;
        let r = self.modal(p, 490. * s, 538. * s, false);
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
                ui.secondary,
                w - 40. * s,
            );
            return;
        };
        p.icon("isle-people", x, y + 5. * s, 22. * s, ui.accent);
        let workspace_name = self.board.space_name(space);
        p.text_mid(
            if self.board_only {
                &self.board.list(anchor).unwrap().name
            } else {
                &workspace_name
            },
            &p.f.head,
            x + 32. * s,
            [x, y, w, 32. * s],
            ui.text,
            w - 72. * s,
        );
        y += 38. * s;
        y += p.wrapped(
            if !self.board_only {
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
            ui.secondary,
        ) + 14. * s;
        let owner = self.board.role(space) == "owner" && self.board.teams();
        let owner = owner && (!self.board_only || self.board_capable());
        let adding = owner && self.team_adding;
        let half = (w - 8. * s) / 2.;
        let members = if self.board_only {
            self.people(anchor)
        } else {
            self.board
                .members
                .iter()
                .filter(|m| m.space == space)
                .collect()
        };
        let count = format!("{} · {}", tr("Members"), members.len());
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
                p.wrapped("Waiting for the hub…", &p.f.body, x, y, w, ui.secondary);
                return;
            }
            if !self.can_address() && contacts.is_empty() {
                y += p.wrapped(
                    "No contacts from other spaces. Email invitations are disabled on this hub.",
                    &p.f.body,
                    x,
                    y,
                    w,
                    ui.secondary,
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
                ui.secondary,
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
                    y += p.wrapped(err, &p.f.small, x, y, w, ui.accent_error()) + 4. * s;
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
            p.text(&line, &p.f.small, x, end + 4. * s, ui.secondary, w);
            let send = [x, end + 26. * s, w, 40. * s];
            if recipient.is_some() {
                p.main_button(
                    send,
                    "isle-send-symbolic",
                    "Send invitation",
                    Hit::SendInvite,
                );
            } else {
                p.fill(send, 9. * s, ui.control);
                p.stroke(send, 9. * s, ui.stroke);
                p.text_center("Send invitation", &p.f.body, send, ui.secondary);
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
            p.text("From other spaces", &p.f.small, x, y, ui.secondary, w);
            y += 24. * s;
        }
        let rows = if adding { contacts } else { members };
        let (page, pages, per) = team_pages(rows.len(), (end - y) / s, self.team_page);
        let start = page * per;
        for (i, m) in rows.iter().enumerate().skip(start).take(per) {
            let line = [x, y, w, 40. * s];
            let chosen = adding && self.recipient.as_ref() == Some(&m.person);
            let hit = Hit::PickPerson(i);
            if adding {
                if chosen || p.lit(hit) {
                    p.fill(line, 8. * s, if chosen { ui.nav_on } else { ui.nav_hover });
                }
                p.hit(line, hit);
                p.ring_if(hit, line, 8. * s);
            }
            let label = if adding {
                self.board.space_name(&m.space)
            } else if self.board_only {
                format!(
                    "{} · {}",
                    tr(if m.space.starts_with("board:") {
                        "Board only"
                    } else {
                        "Entire team"
                    }),
                    tr(member_role(&m.role))
                )
            } else {
                tr(member_role(&m.role))
            };
            let mut line = line;
            if !adding && self.board.files.ready && m.person != self.board.me.0 {
                // The person's own send button, at the row's end.
                p.button_icon(
                    [x + w - 32. * s, y + 4. * s, 32. * s, 32. * s],
                    "isle-send-symbolic",
                    Hit::FilesPress(files_view::Press::To(crate::people_files::key(&m.person))),
                );
                line[2] -= 38. * s;
            }
            let w = line[2];
            let right = (p.measure(&label, &p.f.small) + 8. * s).min(w * 0.44);
            p.icon(
                if chosen {
                    "isle-check-symbolic"
                } else {
                    "isle-people"
                },
                x + 6. * s,
                y + 11. * s,
                18. * s,
                if chosen { ui.accent } else { ui.secondary },
            );
            p.text_mid(
                &m.name,
                &p.f.body,
                x + 34. * s,
                line,
                ui.text,
                w - 44. * s - right,
            );
            p.text_mid(&label, &p.f.small, x + w - right, line, ui.secondary, right);
            y += 42. * s;
        }
        if pages > 1 {
            let row = [x, end - 32. * s, w, 32. * s];
            if page > 0 {
                p.button_icon(
                    [x, row[1], 36. * s, row[3]],
                    "isle-chevron-left-symbolic",
                    Hit::TeamPage(page - 1),
                );
            }
            if page + 1 < pages {
                p.button_icon(
                    [x + w - 36. * s, row[1], 36. * s, row[3]],
                    "isle-chevron-right-symbolic",
                    Hit::TeamPage(page + 1),
                );
            }
            let n = format!("{} / {}", page + 1, pages);
            p.text_mid(
                &n,
                &p.f.small,
                x + (w - p.measure(&n, &p.f.small)) / 2.,
                row,
                ui.secondary,
                w,
            );
        }
    }

    fn draw_picker(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let Some(pick) = self.picker else {
            return;
        };
        let r = self.modal(p, 380.0 * s, 410.0 * s, false);
        let x = r[0] + 20.0 * s;
        let inner = r[2] - 40.0 * s;
        let mut y = r[1] + 14.0 * s;
        p.text(
            if pick.remind { "Remind me" } else { "Due" },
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
                ui.secondary,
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
            let hit = Hit::PickDate(day.number());
            let chosen = *day == pick.day;
            if chosen {
                p.fill(at, 7.0 * s, ui.accent);
            } else if p.lit(hit) {
                p.fill(at, 7.0 * s, ui.nav_hover);
            }
            if *day == p.now.day && !chosen {
                p.stroke(at, 7.0 * s, ui.accent);
            }
            p.text_center(
                &day.day.to_string(),
                &p.f.body,
                at,
                if chosen {
                    ui.on_accent
                } else if day.month == pick.month.month {
                    ui.text
                } else {
                    ui.secondary
                },
            );
            p.hit(at, hit);
            p.ring_if(hit, at, 7.0 * s);
        }
        y += 6.0 * line + 8.0 * s;
        // The time: typed, or by quarters of an hour.
        p.text("Time", &p.f.small, x, y + 8.0 * s, ui.secondary, 54.0 * s);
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
            p.fill(field, RADIUS * s, ui.control);
            p.stroke(field, RADIUS * s, ui.stroke);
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
        if let Some((Edit::PickTime, words)) = self.error {
            p.text(words, &p.f.head, x, y, ui.accent_error(), inner);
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
            Dialog::ClearDone(view) => (
                tr("Clear completed tasks?"),
                format!(
                    "\u{201C}{}\u{201D}. {} {}.\n{}",
                    match view {
                        View::List(id) => {
                            self.board.list(id).map(|l| tr(&l.name)).unwrap_or_default()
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
                tr("Create a view"),
                tr("A view gathers tasks from every list. Pick how it is organized."),
                "Create",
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
                        short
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
        let content = match dialog {
            Dialog::DeleteSpace => 42.0 * s + wrong_h,
            Dialog::ManageSpace => 118.0 * s + wrong_h,
            Dialog::EmptyList => 80.0 * s + wrong_h,
            Dialog::CreateView => 3.0 * 52.0 * s,
            Dialog::NewTask(_) => 60.0 * s + wrong_h,
            Dialog::NewColumn(_) => 76.0 * s + wrong_h,
            Dialog::Give(_) => 370.0 * s,
            Dialog::DeleteList(_) | Dialog::ClearDone(_) | Dialog::DeleteColumn(..) => 0.0,
        };
        let height = dialog_height(title_h, line_h, content, s);
        let r = self.modal(p, wide, height, false);
        let x = r[0] + 22.0 * s;
        let mut y = r[1] + 20.0 * s;
        y += p.wrapped(&title, &p.f.title, x, y, inner, ui.text) + 8.0 * s;
        y += p.wrapped(&line, &p.f.body, x, y, inner, ui.secondary) + 12.0 * s;
        let say = |y: f64| {
            if let Some(words) = wrong {
                p.wrapped(words, &p.f.small, x, y, inner, ui.accent_error());
            }
        };
        match dialog {
            Dialog::CreateView => {
                for (i, (name, about)) in [
                    (
                        "By due date",
                        "Today, tomorrow, later and no date, from every list",
                    ),
                    (
                        "By list and board",
                        "Every list and board, one after another",
                    ),
                    ("Completed tasks", "What was done, newest first"),
                ]
                .iter()
                .enumerate()
                {
                    let c = [x, y, inner, 46.0 * s];
                    let on = self.dialog_pick == i;
                    p.fill(c, RADIUS * s, if on { ui.nav_on } else { ui.control });
                    if on {
                        p.stroke(c, RADIUS * s, ui.accent);
                    }
                    p.text(
                        name,
                        &p.f.body,
                        x + 12.0 * s,
                        y + 5.0 * s,
                        ui.text,
                        inner - 24.0 * s,
                    );
                    p.text(
                        about,
                        &p.f.small,
                        x + 12.0 * s,
                        y + 25.0 * s,
                        ui.secondary,
                        inner - 24.0 * s,
                    );
                    p.hit(c, Hit::DialogPick(i));
                    p.ring_if(Hit::DialogPick(i), c, RADIUS * s);
                    y += 52.0 * s;
                }
            }
            Dialog::NewTask(_) => {
                let f = [x, y, inner, 36.0 * s];
                p.field(f, &self.text, "Task title", self.edit == Some(Edit::Dialog));
                p.hit(f, Hit::DialogField);
                say(y + 40.0 * s);
                let list = self
                    .board
                    .first_list()
                    .and_then(|l| self.board.list(l))
                    .map(|l| tr(&l.name))
                    .unwrap_or_default();
                p.text(
                    &format!("{} \u{ab}{}\u{bb}", tr("Goes to"), list),
                    &p.f.small,
                    x,
                    y + 40.0 * s + wrong_h,
                    ui.secondary,
                    inner,
                );
            }
            Dialog::Give(id) => {
                self.draw_give(p, id, x, y, inner, r[1] + r[3] - FOOT * s);
            }
            Dialog::DeleteSpace => {
                let r = [x, y, inner, 36. * s];
                if p.lit(Hit::DialogSure) {
                    p.fill(r, RADIUS * s, ui.card_hover);
                }
                let b = [x + 8. * s, y + 9. * s, 18. * s, 18. * s];
                if self.dialog_sure {
                    p.fill(b, 5. * s, ui.accent);
                    p.icon(
                        "isle-check-symbolic",
                        b[0] + 2. * s,
                        b[1] + 2. * s,
                        14. * s,
                        ui.on_accent,
                    );
                } else {
                    p.stroke_width(b, 5. * s, ui.accent, 1.5 * s);
                }
                let left = x + 36. * s;
                p.text_mid(
                    &tr("I understand, delete it for everyone"),
                    &p.f.body,
                    left,
                    r,
                    ui.text,
                    x + inner - left - 8. * s,
                );
                p.hit(r, Hit::DialogSure);
                p.ring_if(Hit::DialogSure, r, RADIUS * s);
                say(y + 42. * s);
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
        p.pill_button(
            [x + inner - bw - no - 8.0 * s, foot, no, 34.0 * s],
            "",
            "Cancel",
            Hit::DialogNo,
            false,
        );
        let b = [x + inner - bw, foot, bw, 34.0 * s];
        match dialog {
            // Not sure yet: the button is there, and says what is to be ticked first.
            Dialog::DeleteSpace if !self.dialog_sure => {
                p.pill_button(b, "", yes, Hit::DialogYes, false);
            }
            Dialog::DeleteSpace
            | Dialog::DeleteList(_)
            | Dialog::DeleteColumn(..)
            | Dialog::ClearDone(_) => p.grave_button(b, yes, Hit::DialogYes),
            _ => p.main_button(b, "", yes, Hit::DialogYes),
        }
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
        let text_top = r[1]
            + 50.0 * s
            + p.wrapped(status, &p.f.small, x, r[1] + 43.0 * s, inner, ui.secondary);
        let area = [x, text_top, inner, (foot - 36.0 * s - text_top).max(0.0)];
        let mut y = text_top - self.hub_chat_scroll;
        p.clip(area);
        for (user, words) in self.hub_chat.messages.iter().rev() {
            p.text(
                if *user { "You" } else { "Hub assistant" },
                &p.f.head,
                x,
                y,
                ui.text,
                inner,
            );
            y += 22.0 * s;
            y += p.wrapped(words, &p.f.body, x, y, inner, ui.text) + 12.0 * s;
        }
        p.unclip();
        self.hub_chat_limit
            .set((y + self.hub_chat_scroll - text_top - area[3]).max(0.0));
        if self.hub_chat.messages.iter().any(|(user, _)| !*user) {
            p.pill_button(
                [x, foot - 34.0 * s, 118.0 * s, 28.0 * s],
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

    fn draw_search(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let today = p.now.day;
        let found = self.board.search(&self.text);
        // Lists and boards first, a few of them: the tasks keep room.
        let lists = self.board.search_lists(&self.text);
        let lists = &lists[..lists.len().min(if found.is_empty() { 8 } else { 3 })];
        let rows = (lists.len() + found.len()).clamp(1, 8) as f64;
        let r = self.modal(p, 560.0 * s, 120.0 * s + rows * 48.0 * s, true);
        let x = r[0] + 16.0 * s;
        let inner = r[2] - 32.0 * s;
        let f = [x, r[1] + 16.0 * s, inner, 38.0 * s];
        p.field(
            f,
            &self.text,
            "Search lists, tasks, notes and tags",
            self.edit == Some(Edit::Search),
        );
        p.icon(
            "isle-search",
            f[0] + f[2] - 28.0 * s,
            f[1] + 10.0 * s,
            18.0 * s,
            ui.secondary,
        );
        p.hit(f, Hit::SearchField);
        let mut y = f[1] + 50.0 * s;
        if self.text.trim().is_empty() {
            p.wrapped(
                "Type to search. Enter opens the first result, Esc closes.",
                &p.f.body,
                x,
                y + 8.0 * s,
                inner,
                ui.secondary,
            );
            return;
        }
        if found.is_empty() && lists.is_empty() {
            p.text("No results", &p.f.head, x, y + 8.0 * s, ui.text, inner);
            p.text(
                "Try other words, or look in Completed.",
                &p.f.small,
                x,
                y + 28.0 * s,
                ui.secondary,
                inner,
            );
            return;
        }
        for list in lists {
            let row = [x - 6.0 * s, y, inner + 12.0 * s, 44.0 * s];
            let hit = Hit::FoundList(list.id);
            if p.lit(hit) {
                p.fill(row, SMALL * s, ui.nav_hover);
            }
            let board = list.kind == Kind::Board;
            let icon = if board { "isle-board" } else { list.icon };
            p.icon(icon, x, y + 13.0 * s, 18.0 * s, ui.secondary);
            let words = inner - 28.0 * s;
            let name = tr(&list.name);
            p.text(&name, &p.f.body, x + 28.0 * s, y + 4.0 * s, ui.text, words);
            let sub = if board {
                self.board.space_name(&list.space)
            } else {
                tr("My lists")
            };
            let under = y + 24.0 * s;
            p.text(&sub, &p.f.small, x + 28.0 * s, under, ui.secondary, words);
            p.hit(row, hit);
            p.ring_if(hit, row, SMALL * s);
            y += 48.0 * s;
        }
        for task in found.into_iter().take(8 - lists.len()) {
            let row = [x - 6.0 * s, y, inner + 12.0 * s, 44.0 * s];
            let hit = Hit::Found(task.id);
            if p.lit(hit) {
                p.fill(row, SMALL * s, ui.nav_hover);
            }
            let list = self.board.list(task.list);
            if let Some(l) = list {
                p.icon(l.icon, x, y + 13.0 * s, 18.0 * s, ui.secondary);
            }
            let ink = if task.done { ui.secondary } else { ui.text };
            p.text(
                &task.title,
                &p.f.body,
                x + 28.0 * s,
                y + 4.0 * s,
                ink,
                inner - 180.0 * s,
            );
            let mut sub = list.map(|l| tr(&l.name)).unwrap_or_default();
            if task.done {
                sub = format!("{sub} \u{2022} {}", tr("Completed"));
            }
            p.text(
                &sub,
                &p.f.small,
                x + 28.0 * s,
                y + 24.0 * s,
                ui.secondary,
                inner - 180.0 * s,
            );
            if let Some(due) = task.due {
                p.text_right(
                    &planner::due_words(due, today, p.lang, p.twelve),
                    &p.f.small,
                    x + inner,
                    row,
                    ui.secondary,
                );
            }
            p.hit(row, hit);
            p.ring_if(hit, row, SMALL * s);
            y += 48.0 * s;
        }
    }

    fn draw_feed(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        p.hit([0.0, 0.0, w, h], Hit::Scrim);
        let width = (360.0 * s).min(w - 16.0 * s);
        let rows = self.board.feed.len().clamp(1, 8) as f64;
        let r = [
            w - width - 12.0 * s,
            50.0 * s,
            width,
            92.0 * s + rows * 52.0 * s,
        ];
        p.fill(r, RADIUS * s, ui.card);
        p.stroke(r, RADIUS * s, ui.stroke);
        p.hit(r, Hit::Scrim.not_scrim());
        let x = r[0] + 16.0 * s;
        let inner = r[2] - 32.0 * s;
        let mut y = r[1] + 14.0 * s;
        p.text("Notifications", &p.f.head, x, y, ui.text, inner * 0.5);
        if !self.board.feed.is_empty() {
            let bw = (p.measure(&tr("Clear all"), &p.f.body) + 24.0 * s).max(80.0 * s);
            let c = [x + inner - bw, y - 6.0 * s, bw, 28.0 * s];
            p.pill_button(c, "", "Clear all", Hit::FeedClear, false);
        }
        y += 26.0 * s;
        p.wrapped(
            "What happened in this window. A preview: nothing here reaches your phone or Windows.",
            &p.f.small,
            x,
            y,
            inner,
            ui.secondary,
        );
        y += 40.0 * s;
        if self.board.feed.is_empty() {
            p.text(
                "Nothing new",
                &p.f.body,
                x,
                y + 10.0 * s,
                ui.secondary,
                inner,
            );
            return;
        }
        for (i, note) in self.board.feed.iter().take(8).enumerate() {
            let row = [x - 6.0 * s, y, inner + 12.0 * s, 48.0 * s];
            let hit = Hit::FeedItem(i);
            if p.lit(hit) {
                p.fill(row, SMALL * s, ui.nav_hover);
            }
            if !note.seen {
                p.circle(x + 3.0 * s, y + 24.0 * s, 4.0 * s, ui.accent);
            }
            p.wrapped(
                &note.text,
                &p.f.small,
                x + 14.0 * s,
                y + 6.0 * s,
                inner - 14.0 * s,
                ui.text,
            );
            p.hit(row, hit);
            p.ring_if(hit, row, SMALL * s);
            y += 52.0 * s;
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
        if strip.pitch <= 0. || self.over.is_some() || self.menu_over || self.side_open() {
            return None;
        }
        let (left, right) = self.middle();
        let start = left + PAD * self.scale();
        let top = self.strip_top.get();
        if x < start || x >= right - PAD * self.scale() || y < top || y >= f64::from(self.size.1) {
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
        let (left, right) = self.middle();
        if x < left || x > right || y < 0. || y > f64::from(self.size.1) {
            return false;
        }
        let edge = (PAD + 32.) * self.scale();
        let amount = if x < left + edge {
            -12.
        } else if x > right - edge {
            12.
        } else {
            return false;
        };
        self.pan_to(self.pan.get() + amount * self.scale())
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
        if column || task {
            self.pressed = None;
            self.row_click = None;
        }
        column || task
    }

    pub fn column_cursor(&self) -> bool {
        self.column_drag.is_some() || matches!(self.hover, Some(Hit::ColumnHead(_)))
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
        if held && self.pressed == Some(Hit::Thumb) {
            let strip = self.strip.get();
            return self
                .pan_to(self.pan_start + (x - self.press_at.0) * strip.limit / strip.travel());
        }
        if held && self.selecting {
            if let Some(at) = self.note_at(x, y) {
                self.caret.place(&self.text, at, true);
            }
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
        changed
    }

    pub fn leave(&mut self) -> bool {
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
            && !self.side_open()
        {
            self.column_drag = Some(ColumnDrag {
                list,
                from,
                original: board.columns.clone(),
                active: false,
            });
        }
        self.press_at = (x, y);
        self.pan_start = self.pan.get();
        self.ringed = false;
        // The note is typed in where it is pressed, and selected by going on with the button held.
        self.selecting = false;
        if self.pressed == Some(Hit::Note)
            && let Side::Task(id) = self.side
            && self.board.task_writable(id)
            && self.over.is_none()
        {
            let at = self.note_at(x, y);
            self.activate(Hit::Note, false);
            self.focus = Some(Hit::Note);
            self.caret.sync(&self.text, &format!("{:?}", self.edit));
            let at = at.unwrap_or(self.text.len());
            self.caret.place(&self.text, at, false);
            self.selecting = true;
        }
    }

    /// Where in the open note's words (`x`, `y`) is.
    fn note_at(&self, x: f64, y: f64) -> Option<usize> {
        let laid = self.note_laid.borrow();
        let (text, words, left, top) = laid.as_ref()?;
        super::field::byte_under(text, words, x - left, y - top)
    }

    /// The note kept as it is so far, while it is typed.
    pub fn keep_note(&mut self) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(self.hwnd), NOTE_TIMER);
        }
        if self.edit == Some(Edit::Note)
            && let Side::Task(id) = self.side
            && self.board.task_writable(id)
            && let Some(task) = self.board.task_mut(id)
        {
            task.note = self.text.trim_end().to_owned();
        }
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
                let pitch = self.strip.get().pitch;
                let (left, right) = self.middle();
                let start = to as f64 * pitch;
                let last =
                    start + pitch - 16. * self.scale() - (right - left - 2. * PAD * self.scale());
                self.pan_to(self.pan.get().max(last).min(start));
            }
            return;
        }
        if std::mem::take(&mut self.selecting) {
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
            if let Hit::Row(id) = hit {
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
            Hit::SpaceHead | Hit::SpacesMenu if self.board.teams() => {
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
        if self.over == Some(Over::HubChat) {
            let before = self.hub_chat_scroll;
            self.hub_chat_scroll = (before - step).clamp(0.0, self.hub_chat_limit.get());
            return before != self.hub_chat_scroll;
        }
        if self.over == Some(Over::Files) {
            return self.files_wheel(step);
        }
        if self.over == Some(Over::Dialog) && matches!(self.dialog, Some(Dialog::Give(_))) {
            return self.give_wheel(step);
        }
        if self.over.is_some() {
            return false;
        }
        let rail_width = if self.menu_over && self.narrow() {
            nav::WIDTH * self.scale()
        } else {
            self.menu_width()
        };
        if !self.full_task() && !self.board_dialog() && self.pointer.0 < rail_width {
            let before = self.menu_scroll;
            self.menu_scroll = (self.menu_scroll - step).clamp(0.0, self.most_menu.get());
            return before != self.menu_scroll;
        }

        if let Side::Task(_) = self.side
            && (self.full_task()
                || self.board_dialog()
                || self.pointer.0 >= f64::from(self.size.0) - self.panel_width())
        {
            let before = self.panel_scroll;
            self.panel_scroll = (self.panel_scroll - step).clamp(0.0, self.most_panel.get());
            return before != self.panel_scroll;
        }
        if self.strip.get().limit > 0.
            && !self.menu_over
            && (sideways
                || shift
                || self.most_scroll.get() <= 0.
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

    fn go(&mut self, view: View) {
        self.cancel_drag();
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
        self.assignee = None;
        self.pages = [0; 2];
        self.view = view;
        self.pan.set(0.);
        self.scroll = 0.0;
        self.filter = Filter::Everything;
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

    /// Settings' Theme and Tasks page as they are now: the window light or dark, its week, its morning hour.
    pub fn set_prefs(&mut self, prefs: planner::Prefs) {
        if prefs == self.board.prefs {
            return;
        }
        self.board.prefs = prefs;
        self.cal_start = self.period_start(now().day);
        self.theme();
    }

    fn period_start(&self, day: Day) -> Day {
        if self.period == 7 {
            planner::week_of(day, self.board.prefs.week_start)
        } else {
            day
        }
    }

    fn open_task(&mut self, id: u32, from: Option<Hit>) {
        self.finish_edit(true);
        if self.side != Side::Task(id) {
            self.panel_scroll = 0.0;
            // Its comments, asked of the hub (they are not sent with the tasks).
            if let Some(task) = self.board.task(id).filter(|t| !t.hub.is_empty()) {
                let ask = serde_json::json!({"t": "comments", "task_id": task.hub});
                self.board.outbox.push(ask);
            }
        }
        self.expanded = false;
        self.side = Side::Task(id);
        self.opened_from = from;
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
        self.over = Some(Over::Pop);
        self.focus = Some(Hit::Pop(0));
    }

    fn close_over(&mut self, keyboard: bool) {
        let from = self.pop.take().and_then(|p| p.from);
        let remind = self.picker.is_some_and(|p| p.remind);
        let was = self.over.take();
        if matches!(was, Some(Over::Team(_))) {
            self.inviting = None;
            self.recipient = None;
            if matches!(self.edit, Some(Edit::InviteEmail(_))) {
                self.finish_edit(false);
            }
        }
        self.picker = None;
        self.dialog = None;
        if matches!(
            self.edit,
            Some(Edit::Search | Edit::Dialog | Edit::HubChat | Edit::PickTime)
        ) {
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
            Some(Over::Picker) => Some(if remind {
                Hit::RemindButton
            } else {
                Hit::DueButton
            }),
            Some(Over::Search) => Some(Hit::Search),
            Some(Over::HubChat) => Some(Hit::HubChat),
            Some(Over::Files) => Some(Hit::Files),
            Some(Over::Feed) => Some(Hit::Bell),
            _ => self.focus,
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

    fn start_edit(&mut self, edit: Edit, text: String) {
        self.finish_edit(true);
        self.edit = Some(edit);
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
    fn draft_place(&self, edit: Edit) -> Option<String> {
        match edit {
            Edit::Quick => Some(format!("{:?}", self.view)),
            Edit::QuickDay(day) => Some(format!("{:?} day {day}", self.view)),
            Edit::QuickColumn(i) => {
                let list = self.board.list(self.board_shown()?)?;
                let column = list.columns.get(i).map_or("", |c| c.hub.as_str());
                Some(if column.is_empty() {
                    format!("list {} column {i}", list.id)
                } else {
                    format!("list {} column {column}", list.id)
                })
            }
            Edit::Subtask => match self.side {
                Side::Task(id) => Some(format!("step of {id}")),
                _ => None,
            },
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
        if !keep {
            return;
        }
        let task = match self.side {
            Side::Task(id) => Some(id),
            _ => None,
        };
        if matches!(edit, Edit::Title | Edit::Note)
            && !task.is_some_and(|id| self.board.task_writable(id))
        {
            return;
        }
        match edit {
            // A click elsewhere keeps a name typed in the title, as one in a task's does.
            Edit::HeadName(id) => {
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
            Edit::Note => {
                if let Some(t) = task.and_then(|id| self.board.task_mut(id)) {
                    t.note = text.trim_end().to_owned();
                }
            }
            // Only Enter or Add adds a task or a step. A click elsewhere keeps its words in the field.
            Edit::Quick | Edit::QuickDay(_) | Edit::QuickColumn(_) | Edit::Subtask => {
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
            let note = match op {
                Some("invite_email" | "invite_create" | "board_invite_create") => {
                    "No reply from the hub. Check the invitation before sending it again."
                }
                _ => "No reply from the hub. Try again later.",
            };
            self.toast = Some(tr(note));
            changed = true;
        }
        if self
            .creating_workspace
            .as_ref()
            .is_some_and(|(_, since)| since.elapsed() >= TEAM_WAIT)
        {
            self.creating_workspace = None;
            self.toast = Some(tr(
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
        match message["t"].as_str() {
            Some("offline") => {
                self.team_request = None;
                self.team_invites.clear();
                self.inviting = None;
                self.recipient = None;
                if matches!(self.edit, Some(Edit::InviteEmail(_))) {
                    self.finish_edit(false);
                }
            }
            Some("team_invites_changed") => {
                self.request_team("invites_list", serde_json::json!({}));
            }
            _ => {}
        }
        if let Some((id, op, _)) = &self.team_request
            && message["request_id"].as_str() == Some(id)
            && message["op"].as_str() == Some(*op)
        {
            let op = *op;
            self.team_request = None;
            let note = if message["ok"] != true {
                match (op, message["error"].as_str()) {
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
                    "space_rename" => Some("Workspace renamed"),
                    "invites_list" => {
                        self.team_invites = message["result"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|invite| {
                                Some((
                                    invite["id"].as_str()?.to_owned(),
                                    format!(
                                        "{} · {} · {}",
                                        super::ru::tr(if invite["list_id"].is_string() {
                                            "Accept board invitation"
                                        } else {
                                            "Accept invitation"
                                        }),
                                        super::ru::tr(member_role(
                                            invite["role"].as_str().unwrap_or("")
                                        )),
                                        invite["space_name"].as_str()?
                                    ),
                                ))
                            })
                            .collect();
                        if self.team_invites.is_empty() {
                            Some("No pending invitations.")
                        } else {
                            None
                        }
                    }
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
                    "invite_accept" => {
                        self.team_invites.clear();
                        self.request_team("invites_list", serde_json::json!({}));
                        Some(
                            if message["result"]["space_id"]
                                .as_str()
                                .is_some_and(|s| s.starts_with("board:"))
                            {
                                "Board invitation accepted."
                            } else {
                                "Workspace invitation accepted."
                            },
                        )
                    }
                    _ => None,
                }
            };
            if let Some(note) = note {
                self.toast = Some(tr(note));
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
                self.toast = Some(tr(note));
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
                        let name = self
                            .board
                            .list(list)
                            .map(|l| tr(&l.name))
                            .unwrap_or_default();
                        self.toast = Some(format!("{} {name}", tr("Added to")));
                        if matches!(self.view, View::List(_) | View::All) && !self.panel_over() {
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
                    if let Some(list) = self.board.lists.iter_mut().find(|l| l.id == id) {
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
            Edit::Note => self.finish_edit(true),
            Edit::RenameStep(i) => {
                self.finish_edit(true);
                self.focus = Some(Hit::SubTitle(i));
            }
            Edit::Subtask => {
                if !task.is_some_and(|id| {
                    self.board.task_writable(id)
                        && self.board.task(id).is_some_and(|t| t.subtasks.len() < 100)
                }) {
                    self.finish_edit(false);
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
                let tag = self.text.trim().to_owned();
                if !tag.is_empty()
                    && let Some(t) = task.and_then(|id| self.board.task_mut(id))
                    && !t.tags.contains(&tag)
                {
                    t.tags.push(tag);
                }
                self.edit = None;
                self.text.clear();
                self.focus = Some(Hit::TagAdd);
            }
            Edit::HubChat => self.submit_hub_chat(),
            Edit::Search => {
                if let Some(first) = self.board.search_lists(&self.text).first().map(|l| l.id) {
                    self.activate(Hit::FoundList(first), true);
                } else if let Some(first) = self.board.search(&self.text).first().map(|t| t.id) {
                    self.found(first);
                }
            }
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

    /// A search result picked: its list shown, the task open in it.
    fn found(&mut self, id: u32) {
        let list = self.board.task(id).map(|t| t.list);
        self.close_over(false);
        if let Some(list) = list {
            self.go(View::List(list));
        }
        self.open_task(id, Some(Hit::Search));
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
                    self.close_over(false);
                }else{self.error=Some((Edit::Dialog,"Try again later"));}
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
            }
            Dialog::CreateView => {
                let name = ["By due date", "By list and board", "Completed tasks"]
                    [self.dialog_pick.min(2)];
                let id = self.board.add_view(name);
                self.close_over(false);
                self.go(View::Custom(id));
                self.toast = Some(tr("View created"));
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
    }

    fn set_remind(&mut self, at: At) {
        if let Side::Task(id) = self.side
            && let Some(task) = self.board.task_mut(id)
        {
            let repeat = task.remind.map(|r| r.repeat).unwrap_or_default();
            task.remind = Some(Remind { at, repeat });
            let title = task.title.clone();
            let when = planner::exact(at, lang(), self.twelve.get());
            self.board.note(
                format!(
                    "{} \u{201C}{}\u{201D}: {when}. {}",
                    tr("Reminder set for"),
                    tr(&title),
                    tr("The hub reminds you on your devices.")
                ),
                Some(id),
            );
        }
    }

    fn set_due(&mut self, due: Option<Due>) {
        if let Side::Task(id) = self.side
            && let Some(task) = self.board.task_mut(id)
        {
            task.due = due;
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
                self.board.move_pinned_list(id, action == ListAction::Up);
            }
            ListAction::Delete => {
                self.dialog = Some(Dialog::DeleteList(id));
                self.over = Some(Over::Dialog);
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
        self.close_over(false);
        self.focus = pop.from;
        match pop.kind {
            PopKind::Remind => {
                let evening = planner::this_evening(now);
                let mut i = index;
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
                if let (Some(task), Some(list)) = (task, self.board.lists.get(index).map(|l| l.id))
                {
                    self.board.move_to(task.id, list);
                    let name = self
                        .board
                        .list(list)
                        .map(|l| tr(&l.name))
                        .unwrap_or_default();
                    self.toast = Some(format!("{} {name}", tr("Moved to")));
                }
            }
            PopKind::Repeat => {
                if let Side::Task(id) = self.side
                    && let Some(r) = self.board.task_mut(id).and_then(|t| t.remind.as_mut())
                {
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
                }
            }
            PopKind::Filter => {
                let filter = self.filter_options().nth(index).unwrap_or_default();
                self.filter = filter;
                self.scroll = 0.0;
            }
            PopKind::Row(id) => self.quick_action(id, index),
            PopKind::ColumnMenu(column) => {
                if let Some(list) = self.board_shown() {
                    match index {
                        0 => {
                            let name = self
                                .board
                                .list(list)
                                .and_then(|l| l.columns.get(column))
                                .map(|c| c.name.clone())
                                .unwrap_or_default();
                            self.start_edit(Edit::RenameColumn(column), name);
                        }
                        1 => {
                            self.deleting_column = self
                                .board
                                .list(list)
                                .and_then(|l| l.columns.get(column))
                                .map(|c| c.hub.clone());
                            self.dialog = Some(Dialog::DeleteColumn(list, column));
                            self.over = Some(Over::Dialog);
                            self.focus = Some(Hit::DialogNo);
                        }

                        _ => {}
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
            PopKind::Page => match self.page_actions().get(index).map(|(_, action, _)| *action) {
                Some(PageAction::ShowDone) => self.wants_done = Some(!self.board.prefs.show_done),
                Some(PageAction::Start) => self.wants_start = Some(self.view),
                Some(PageAction::Suggestions) => self.activate(Hit::Suggest, keyboard),
                Some(PageAction::Period(n)) => self.activate(Hit::CalPeriod(n), keyboard),
                Some(PageAction::Filter) => self.open_pop(PopKind::Filter, pop.under, pop.from),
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
                    && let Some(t) = self.board.task_mut(task.id)
                {
                    t.column = index;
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

    /// A row's quick action, from its menu.
    fn quick_action(&mut self, id: u32, index: usize) {
        if index == 1 {
            self.change_my_day(id, None);
            return;
        }
        let today = now().day;
        let board = self
            .board
            .task(id)
            .and_then(|t| self.board.list(t.list))
            .is_some_and(|l| l.kind == Kind::Board);
        let Some(task) = self.board.task_mut(id) else {
            return;
        };
        match (index, board) {
            (0, _) => task.done = !task.done,
            (2, _) => {
                task.due = Some(Due {
                    day: today,
                    minute: task.due.and_then(|d| d.minute),
                })
            }
            (3, _) => {
                task.due = Some(Due {
                    day: today.add(1),
                    minute: task.due.and_then(|d| d.minute),
                })
            }
            (4, _) => {
                let at = planner::this_evening(now())
                    .unwrap_or(planner::tomorrow_morning(now(), 9 * 60));
                let repeat = task.remind.map(|r| r.repeat).unwrap_or_default();
                task.remind = Some(Remind { at, repeat });
                let words = planner::exact(at, lang(), self.twelve.get());
                self.toast = Some(format!("{} {words}", tr("Reminder saved:")));
            }
            (5, _) => self.open_task(id, Some(Hit::Row(id))),
            (6 | 7, _) => {
                if !task.toggle_device(if index == 6 {
                    "ondaero-pc"
                } else {
                    "ondaero-phone"
                }) {
                    self.toast = Some(tr("Remove a tag first"));
                }
            }
            (8, true) => {
                self.board.shift(id, true);
            }
            (9, true) => {
                self.board.shift(id, false);
            }
            (8, false) | (10, true) => self.delete_tasks(&[id], "Task deleted"),
            _ => {}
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
            )
        {
            self.toast = Some(tr(
                "This list is view only: its tasks can't be ticked or changed. Ask its owner for the right to edit.",
            ));
            return;
        }
        if !matches!(hit, Hit::ToastUndo) {
            self.toast = None;
        }
        match hit {
            Hit::Scrim => {
                if self.over.is_some() {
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
            Hit::ListMenu(id) | Hit::HeadMenu(id) => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::ListMenu(id), under, Some(hit));
            }
            Hit::CreateView => {
                self.dialog = Some(Dialog::CreateView);
                self.dialog_pick = 0;
                self.over = Some(Over::Dialog);
                self.focus = Some(Hit::DialogPick(0));
            }
            Hit::ListsHead => self.lists_open = !self.lists_open,
            Hit::SpaceHead => self.space_open = !self.space_open,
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
                    self.over = Some(Over::Dialog);
                    self.focus = Some(Hit::DialogField);
                }
            }
            // What it holds is asked of the hub first; its answer opens the question.
            Hit::DeleteSpace(i) => {
                self.activate(Hit::ManageSpace(i), keyboard);
                self.activate(Hit::PreviewSpace, keyboard);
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
            Hit::TeamPage(page) => self.team_page = page,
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
                self.space_open = true;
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
                self.space_open = true;
                self.request_team("invites_list", serde_json::json!({}));
            }
            Hit::AcceptInvite(index) => {
                if let Some((id, _)) = self.team_invites.get(index) {
                    self.request_team("invite_accept", serde_json::json!({"invite_id":id}));
                }
            }
            Hit::NewWorkspace => {
                self.space_open = true;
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
                self.edit = Some(Edit::HubChat);
                self.focus = Some(Hit::HubChatField);
                self.text.clear();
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
                self.over = Some(Over::Search);
                self.edit = Some(Edit::Search);
                self.text.clear();
                self.focus = Some(Hit::SearchField);
            }
            Hit::Files => self.open_files(),
            Hit::FilesPress(press) => self.files_press(press, keyboard),
            Hit::Bell => {
                self.over = Some(Over::Feed);
                self.focus = Some(Hit::FeedClear);
            }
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
                // Where it is typed is at the column's top.
                self.scroll = 0.;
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
            Hit::Thumb => {}
            Hit::AddColumn => match self.view {
                View::List(_) if self.board_shown().is_some() => {
                    self.start_edit(Edit::Column, String::new());
                }
                View::List(id) if self.board.columns_editable(id) => {
                    self.dialog = Some(Dialog::NewColumn(id));
                    self.edit = Some(Edit::Dialog);
                    self.text.clear();
                    self.over = Some(Over::Dialog);
                }
                _ => {}
            },
            Hit::ColumnMenu(i) => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::ColumnMenu(i), under, Some(hit));
            }

            Hit::Column(_) | Hit::ColumnHead(_) => {}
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
                        self.toast = Some(format!(
                            "{} \u{201C}{}\u{201D}",
                            tr("Completed"),
                            tr(&title)
                        ));
                    }
                }
            }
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
            Hit::AllPeople | Hit::ResetFilters | Hit::Scope(_) | Hit::PersonFilter(_) => {
                if matches!(self.side, Side::Task(_)) {
                    self.close_side(false);
                }
                match hit {
                    Hit::AllPeople => self.assignee = None,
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
                    _ => {
                        if self.scoped() {
                            self.scope = None;
                            self.destination = None;
                        }
                        self.assignee = None;
                        self.filter = Filter::Everything;
                        self.pages = [0; 2];
                    }
                }
                self.scroll = 0.;
            }
            Hit::DeviceFilter(pc) => {
                let filter = Filter::Tag(if pc { "ondaero-pc" } else { "ondaero-phone" }.into());
                self.finish_edit(true);
                self.filter = if self.filter == filter {
                    Filter::Everything
                } else {
                    filter
                };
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
            Hit::ClearDone => self.ask_clear_done(self.view),
            Hit::CalToday => self.cal_start = self.period_start(today),
            Hit::CalStep(forward) => {
                let step = i64::from(self.period);
                self.cal_start = self.cal_start.add(if forward { step } else { -step });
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
                self.period = n;
                self.cal_start =
                    self.period_start(if n == 7 { self.cal_start.add(3) } else { today });
            }
            Hit::CalAdd => {
                self.dialog = Some(Dialog::NewTask(Due {
                    day: today,
                    minute: None,
                }));
                self.edit = Some(Edit::Dialog);
                self.text.clear();
                self.over = Some(Over::Dialog);
            }
            Hit::CalSlot(n, hour) => {
                self.dialog = Some(Dialog::NewTask(Due {
                    day: Day::from_number(n),
                    minute: Some(hour * 60),
                }));
                self.edit = Some(Edit::Dialog);
                self.text.clear();
                self.over = Some(Over::Dialog);
            }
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
            Hit::PinButton => {
                if let Side::Task(id) = self.side
                    && let Some(task) = self.board.task_mut(id)
                {
                    task.pinned = !task.pinned;
                }
            }
            Hit::OwnOrder => {
                let on = !self.board.by_hand(self.view);
                self.board
                    .set_by_hand(self.view, on, super::tasks_hub::new_id());
                self.toast = Some(tr(if on {
                    "Your own order: drag the tasks to where you want them"
                } else {
                    "Sorted by date again"
                }));
            }
            Hit::NoteLink(i) => {
                if let Side::Task(id) = self.side
                    && let Some(task) = self.board.task(id)
                    && let Some(link) = planner::links_in(&task.note).into_iter().nth(i)
                {
                    super::notifications::open_link(&task.note[link]);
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
                if let Side::Task(id) = self.side
                    && let Some(path) = pick_file(self.hwnd)
                    && let Some(task) = self.board.task(id).map(|t| t.hub.clone())
                {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    self.board.asks.push(Ask::Upload { task, path });
                    self.toast = Some(format!("{} \u{201C}{name}\u{201D}\u{2026}", tr("Sending")));
                }
            }
            Hit::FileOpen(i) => {
                if let Side::Task(id) = self.side
                    && let Some(file) = self.board.task(id).and_then(|t| t.attachments.get(i))
                {
                    let (id, name) = (file.id.clone(), file.name.clone());
                    self.toast = Some(format!("{} \u{201C}{name}\u{201D}\u{2026}", tr("Opening")));
                    self.board.asks.push(Ask::Open { id, name });
                }
            }
            Hit::FileRemove(i) => {
                if let Side::Task(id) = self.side
                    && let Some(file) = self.board.task(id).and_then(|t| t.attachments.get(i))
                {
                    let id = file.id.clone();
                    self.board.asks.push(Ask::Remove { id });
                }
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
                    && let Some(comment) = self
                        .board
                        .comments
                        .get(&id)
                        .and_then(|c| c.get(i))
                        .map(|c| c.id.clone())
                    && let Some(message) = self.board.uncomment(id, &comment)
                {
                    self.board.outbox.push(message);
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
                    if pick.remind {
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
            Hit::DialogPick(i) => self.dialog_pick = i,
            Hit::DialogField => self.edit = Some(Edit::Dialog),
            Hit::Given(press) => self.given(press),
            Hit::SearchField => self.edit = Some(Edit::Search),
            Hit::Found(id) => self.found(id),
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
        }
        if matches!(hit, Hit::Bell) {
            for note in &mut self.board.feed {
                note.seen = true;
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
        if c.is_control() {
            return;
        }
        self.caret.sync(&self.text, &format!("{:?}", self.edit));
        let lines = self.edit == Some(Edit::Note);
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
    }

    /// The words typed changed.
    fn retyped(&mut self) {
        self.error = None;
        if self.edit == Some(Edit::Note) {
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::SetTimer(
                    Some(self.hwnd),
                    NOTE_TIMER,
                    900,
                    None,
                );
            }
        } else if self.edit == Some(Edit::Search) {
            self.focus = Some(Hit::SearchField);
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
            Some(Edit::Note) => 60_000,
            Some(Edit::RenameStep(_) | Edit::Subtask | Edit::Title) => 500,
            Some(Edit::Comment) => 1000,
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
            self.toast = Some(format!("{} {count}", tr("Subtasks added:")));
            return true;
        }
        let lines = self.edit == Some(Edit::Note);
        let most = self.most();
        match super::field::press_in(self.hwnd, &mut self.caret, &mut self.text, key, lines, most) {
            Some(changed) => {
                if changed {
                    self.retyped();
                }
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
            } else if self.over.is_some() {
                self.close_over(true);
            } else if let Some(edit) = self.edit {
                self.finish_edit(matches!(edit, Edit::Note));
                self.focus = Some(match edit {
                    Edit::Title => Hit::Title,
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
            } else {
                return false;
            }
            return true;
        }
        // A long list of people or files goes by with the arrows; Tab stops on what is in sight.
        if self.over == Some(Over::Files) && (key == VK_DOWN.0 || key == VK_UP.0) {
            let step = 96.0 * self.scale();
            return self.files_wheel(if key == VK_UP.0 { step } else { -step });
        }
        // Files copied in Explorer go onto the open task.
        if self.over.is_none()
            && super::field::pasting(self.hwnd, key)
            && let Side::Task(id) = self.side
            && let Some(files) = super::shelf::clipboard::copied_files(self.hwnd)
            && self.attach(id, files)
        {
            return true;
        }
        if control && (key == VK_DOWN.0 || key == VK_UP.0) && self.edit.is_none() {
            self.ringed = true;
            if self.over.is_none() && self.step_place(key == VK_DOWN.0) {
                return true;
            }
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
        if self.edit.is_some() {
            if self.field_key(key) {
                return true;
            }
            if key == VK_RETURN.0 {
                if self.edit == Some(Edit::Note) && !control {
                    self.caret.sync(&self.text, &format!("{:?}", self.edit));
                    let most = self.most();
                    if self.caret.insert(&mut self.text, "\n", true, most, false) {
                        self.retyped();
                    }
                } else {
                    self.commit();
                }
                return true;
            }
            if key == VK_TAB.0 {
                self.finish_edit(true);
            } else if key == VK_DOWN.0 && self.edit == Some(Edit::Search) {
                self.edit = None;
                self.focus_step(true);
                return true;
            } else {
                return key == VK_BACK.0
                    || key == VK_DELETE.0
                    || key == VK_LEFT.0
                    || key == VK_RIGHT.0;
            }
        }
        self.ringed = true;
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
            pick.go(pick.day.add(step));
            return true;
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
                    && let Hit::Row(id) = focus
                {
                    self.activate(Hit::Check(id), true);
                } else {
                    self.activate(focus, true);
                }
                true
            }
            k if k == VK_DOWN.0 || k == VK_UP.0 => {
                self.row_step(k == VK_DOWN.0);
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
            k if (k == VK_LEFT.0 || k == VK_RIGHT.0) && control => {
                if let Some(Hit::Row(id)) = self.focus
                    && self.board_shown().is_some()
                {
                    self.board.shift(id, k == VK_RIGHT.0);
                    if let Some(task) = self.board.task(id) {
                        let strip = self.strip.get();
                        let start = task.column as f64 * strip.pitch;
                        let (left, right) = self.middle();
                        let last = start + strip.pitch
                            - 16. * self.scale()
                            - (right - left - 2. * PAD * self.scale());
                        self.pan_to(self.pan.get().max(last).min(start));
                        self.focus = Some(Hit::Row(id));
                    }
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
                    | Hit::SpaceHead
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
                    // N: a new task where this view takes one.
                    match self.view {
                        View::Next7 => self.activate(Hit::QuickDay(now().day.number()), true),
                        View::Calendar => self.activate(Hit::CalAdd, true),
                        View::List(_) if self.board_shown().is_some() => {
                            self.activate(Hit::QuickColumn(0), true)
                        }
                        _ => self.activate(Hit::Quick, true),
                    }
                    // The N itself isn't typed.
                    self.text.clear();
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
        for (_, hit) in
            self.targets
                .borrow()
                .iter()
                .skip(if self.over.is_some() { from } else { 0 })
        {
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
            (None, true) => 0,
            (None, false) => all.len() - 1,
            (Some(i), true) => (i + 1) % all.len(),
            (Some(i), false) => (i + all.len() - 1) % all.len(),
        };
        self.focus = Some(all[next]);
        self.ringed = true;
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
        let next = match (at, down) {
            (None, _) => 0,
            (Some(i), true) => (i + 1).min(rows.len() - 1),
            (Some(i), false) => i.saturating_sub(1),
        };
        self.focus = Some(rows[next]);
        if let Hit::DialogPick(i) = rows[next] {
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
            Some(Hit::Quick | Hit::Title | Hit::Note | Hit::SearchField | Hit::DialogField)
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

fn filter_name(filter: &Filter) -> String {
    match filter {
        Filter::Everything => tr("Filter"),
        Filter::Open => tr("Not done"),
        Filter::Completed => tr("Completed only"),
        Filter::Overdue => tr("Overdue"),
        Filter::NoDate => tr("No date"),
        Filter::Tag(tag) => tag_label(tag),
    }
}

impl Hit {
    /// The card under an overlay's items: it keeps clicks from the scrim beneath, and is nothing itself.
    const fn not_scrim(self) -> Hit {
        Hit::Column(usize::MAX)
    }
}

trait Errors {
    fn accent_error(&self) -> D2D1_COLOR_F;
    fn accent_error_soft(&self) -> D2D1_COLOR_F;
}

impl Errors for Palette {
    fn accent_error(&self) -> D2D1_COLOR_F {
        if self.background.r < 0.5 {
            color(1.0, 0.45, 0.42, 1.0)
        } else {
            color(0.77, 0.16, 0.11, 1.0)
        }
    }
    fn accent_error_soft(&self) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            a: 0.15,
            ..self.accent_error()
        }
    }
}

struct Fonts {
    /// The parts both halves draw alike.
    nav: nav::Fonts,
    big: Format,
    title: Format,
    head: Format,
    body: Format,
    small: Format,
    tiny: Format,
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
    lang: Lang,
    twelve: bool,
    now: At,
    /// The caret and the other end of what is selected in the words typed (`TasksWindow::text`).
    typing: (usize, usize),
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

    /// `words` wrapped at `width`, two lines at most: what is left of them is cut short with "…".
    fn two_lines(&self, words: &str, font: &Format, width: f64) -> Option<Text> {
        use windows::Win32::Graphics::DirectWrite::{
            DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
        };
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        let line = Text::new(self.g, &words, font, 0.0).ok()?.height;
        let text = Text::wrapped(self.g, &words, font, 0.0, width.max(10.0)).ok()?;
        if text.height <= 2.5 * line {
            return Some(text);
        }
        let height = 2.0 * line;
        unsafe {
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                ..Default::default()
            };
            let sign = self.g.write.CreateEllipsisTrimmingSign(font).ok()?;
            text.layout.SetMaxHeight(height as f32).ok()?;
            text.layout.SetTrimming(&trimming, &sign).ok()?;
        }
        Some(Text { height, ..text })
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
    }

    fn unclip(&self) {
        unsafe { self.c.PopAxisAlignedClip() };
        self.clip.set(None);
    }

    /// What is wrong with what was typed, on its line `r` under the field.
    fn wrong(&self, words: &str, r: [f64; 4]) {
        let x = r[0] + 12.0 * self.s;
        self.text_mid(
            words,
            &self.f.small,
            x,
            r,
            self.ui.accent_error(),
            r[2] - 24.0 * self.s,
        );
    }

    fn button_icon(&self, r: [f64; 4], icon: &'static str, hit: Hit) {
        if self.lit(hit) {
            self.fill(r, SMALL * self.s, self.ui.nav_hover);
        }
        let size = 18.0 * self.s;
        self.icon(
            icon,
            r[0] + (r[2] - size) / 2.0,
            r[1] + (r[3] - size) / 2.0,
            size,
            self.ui.text,
        );
        self.hit(r, hit);
        self.ring_if(hit, r, SMALL * self.s);
    }

    /// A remove control (a subtask, a file, a comment): a bin, red under the pointer.
    fn remove_button(&self, r: [f64; 4], hit: Hit) {
        let s = self.s;
        let lit = self.lit(hit) || self.focus == Some(hit);
        if lit {
            self.fill(r, SMALL * s, self.ui.accent_error_soft());
        }
        let size = 16.0 * s;
        self.icon(
            "isle-trash",
            r[0] + (r[2] - size) / 2.0,
            r[1] + (r[3] - size) / 2.0,
            size,
            if lit {
                self.ui.accent_error()
            } else {
                self.ui.secondary
            },
        );
        self.hit(r, hit);
        self.ring_if(hit, r, SMALL * s);
    }

    /// A tag's remove control: its ×, red under the pointer.
    fn remove_chip(&self, r: [f64; 4], hit: Hit) {
        let s = self.s;
        let lit = self.lit(hit) || self.focus == Some(hit);
        if lit {
            self.fill(r, r[3] / 2.0, self.ui.accent_error_soft());
        }
        let size = 12.0 * s;
        self.icon(
            "isle-close-symbolic",
            r[0] + (r[2] - size) / 2.0,
            r[1] + (r[3] - size) / 2.0,
            size,
            if lit {
                self.ui.accent_error()
            } else {
                self.ui.secondary
            },
        );
        self.hit(r, hit);
        self.ring_if(hit, r, r[3] / 2.0);
    }

    /// A button with an icon and words: filled with the accent when `on`.
    fn avatar(&self, name: &str, r: [f64; 4]) {
        let initials: String = name
            .split_whitespace()
            .filter_map(|w| w.chars().next())
            .take(2)
            .collect::<String>()
            .to_uppercase();
        let colors = [
            (0.31, 0.32, 0.75),
            (0.06, 0.47, 0.46),
            (0.63, 0.27, 0.55),
            (0.13, 0.42, 0.71),
            (0.65, 0.34, 0.08),
        ];
        let (red, green, blue) = colors[name
            .bytes()
            .fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize))
            % colors.len()];
        self.fill(r, r[3] / 2., color(red, green, blue, 1.));
        self.text_center(&initials, &self.f.tiny, r, color(1., 1., 1., 1.));
    }

    fn pill_button(&self, r: [f64; 4], icon: &'static str, label: &str, hit: Hit, on: bool) {
        self.pill_button_of(r, icon, label, hit, on, hit == Hit::Delete);
    }

    /// The same, `grave` (red) for one that deletes.
    /// The one thing to do here: the whole button in the accent, without an icon where `icon` is empty.
    fn main_button(&self, r: [f64; 4], icon: &'static str, label: &str, hit: Hit) {
        let s = self.s;
        let mut fill = self.ui.accent;
        if self.lit(hit) {
            fill.a *= 0.85;
        }
        self.fill(r, SMALL * s, fill);
        let label = tr(label);
        let ink = self.ui.on_accent;
        if icon.is_empty() {
            self.text_center(&label, &self.f.body, r, ink);
            self.hit(r, hit);
            self.ring_if(hit, r, SMALL * s);
            return;
        }
        let wide = self.measure(&label, &self.f.body) + 24.0 * s;
        let x = r[0] + ((r[2] - wide) / 2.0).max(8.0 * s);
        self.icon(icon, x, r[1] + (r[3] - 16.0 * s) / 2.0, 16.0 * s, ink);
        self.text_mid(
            &label,
            &self.f.body,
            x + 24.0 * s,
            r,
            ink,
            r[0] + r[2] - x - 30.0 * s,
        );
        self.hit(r, hit);
        self.ring_if(hit, r, SMALL * s);
    }

    /// What can't be taken back lightly: the whole button red.
    fn grave_button(&self, r: [f64; 4], label: &str, hit: Hit) {
        let s = self.s;
        let mut fill = self.ui.accent_error();
        if self.lit(hit) {
            fill.a *= 0.85;
        }
        self.fill(r, SMALL * s, fill);
        self.text_center(label, &self.f.body, r, self.ui.background);
        self.hit(r, hit);
        self.ring_if(hit, r, SMALL * s);
    }

    fn pill_button_of(
        &self,
        r: [f64; 4],
        icon: &'static str,
        label: &str,
        hit: Hit,
        on: bool,
        grave: bool,
    ) {
        let s = self.s;
        let ui = self.ui;
        self.fill(r, SMALL * s, if on { ui.nav_on } else { ui.card });
        if self.lit(hit) {
            self.fill(r, SMALL * s, ui.card_hover);
        }
        self.stroke(r, SMALL * s, ui.stroke);
        let ink = if grave {
            ui.accent_error()
        } else if on {
            ui.accent
        } else {
            ui.text
        };
        let label = tr(label);
        let tw = if label.is_empty() {
            0.0
        } else {
            self.measure(&label, &self.f.body)
        };
        let iw = if icon.is_empty() { 0.0 } else { 16.0 * s };
        let gap = if icon.is_empty() || label.is_empty() {
            0.0
        } else {
            8.0 * s
        };
        let mut x = r[0] + ((r[2] - tw - iw - gap) / 2.0).max(8.0 * s);
        if !icon.is_empty() {
            self.icon(
                icon,
                x,
                r[1] + (r[3] - 16.0 * s) / 2.0,
                16.0 * s,
                if grave { ink } else { ui.accent },
            );
            x += iw + gap;
        }
        if !label.is_empty() {
            self.text_mid(&label, &self.f.body, x, r, ink, r[0] + r[2] - x - 6.0 * s);
        }
        self.hit(r, hit);
        self.ring_if(hit, r, SMALL * s);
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
        self.fill(r, RADIUS * s, ui.control);
        // Typed in, its whole outline is the accent's: a line along the bottom would stick out past the round corners.
        if active {
            self.stroke_width(r, RADIUS * s, ui.accent, 1.5 * s);
        } else {
            self.stroke(r, RADIUS * s, ui.stroke);
        }
        let x = r[0]
            + if active || !text.is_empty() {
                12.0
            } else {
                34.0
            } * s;
        if text.is_empty() {
            self.text_mid(
                hint,
                &self.f.body,
                x,
                r,
                ui.secondary,
                r[2] - (x - r[0]) - 10.0 * s,
            );
            if active {
                self.fill(
                    [x - 1.0 * s, r[1] + 8.0 * s, 1.5 * s, r[3] - 16.0 * s],
                    0.0,
                    ui.text,
                );
            }
        } else if let Ok(t) = Text::new(self.g, text, &self.f.body, 0.0) {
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
                self.fill([cx, r[1] + 8.0 * s, 1.5 * s, r[3] - 16.0 * s], 0.0, ui.text);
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
    }
}

/// Where Ondaero's window first opens, before a place kept puts it back (`settings_window::show`): as big as Tasks
/// is made, in the middle of the work area of the display the pointer is on, whole inside it.
pub fn first_place() -> (i32, i32, i32, i32) {
    super::settings_window::first_place_of(SIZE)
}

#[cfg(test)]
mod layout_tests {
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

    // Tasks' pages, its card and its dialogs in Russian, light and dark, at 100 and 150 %: pictures to be looked at,
    // no window shown.
    #[test]
    #[ignore = "draws pictures: ONDAERO_PICTURES"]
    fn every_page_of_tasks_is_drawn_to_a_file() {
        use super::super::graphics::pictures;
        let dir = std::path::PathBuf::from(std::env::var_os("ONDAERO_PICTURES").unwrap());
        super::super::ru::choose(crate::settings::Language::Russian);
        let (g, hwnd, root, _queue) = hidden();
        let today = now().day;
        for (shade, dark, scale, wide, high) in [
            ("dark", true, 1.0, 1180.0, 760.0),
            ("light", false, 1.0, 1180.0, 760.0),
            ("dark", true, 1.5, 1180.0, 760.0),
            ("light", false, 1.5, 1180.0, 760.0),
            ("narrow", false, 1.0, 560.0, 640.0),
        ] {
            pictures::display(Some(scale), false);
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
            };
            w.space_open = true;
            w.open_space("s", true);
            w.go(View::MyDay);
            shot(&mut w, "01-my-day-none-picked");
            for hub in ["p1", "p5"] {
                let id = task(&w, hub);
                w.board.task_mut(id).unwrap().my_day = true;
            }
            w.hover = Some(Hit::Row(task(&w, "p1")));
            shot(&mut w, "02-my-day");
            w.side = Side::Suggestions;
            shot(&mut w, "03-suggestions");
            w.go(View::All);
            shot(&mut w, "04-all");
            let personal = list(&w, "p");
            w.go(View::List(personal));
            w.start_edit(Edit::Quick, "#".into());
            w.error = Some((Edit::Quick, "Type a title first"));
            shot(&mut w, "05-list-wrong");
            w.finish_edit(false);
            w.focus = Some(Hit::HeadMenu(personal));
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
            w.close_side(false);
            w.period = 7;
            w.go(View::Calendar);
            w.cal_start = today.add(-3);
            w.hover = Some(Hit::Row(task(&w, "p1")));
            shot(&mut w, "13-calendar");
            w.hover = None;
            w.go(View::List(board));
            w.list_action(board, ListAction::Delete, false);
            w.focus = None;
            shot(&mut w, "14-delete-list");
            w.close_over(false);
            w.activate(Hit::ClearDone, false);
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
            w.board.feed = vec![planner::Note {
                text: "Ольга поручила вам задачу \u{ab}Ответить поставщику муки\u{bb}".into(),
                task: None,
                seen: false,
            }];
            w.over = Some(Over::Feed);
            shot(&mut w, "24-feed");
            w.close_over(false);
            w.activate(Hit::Search, false);
            w.text = "по".into();
            w.hover = Some(Hit::Found(task(&w, "p4")));
            shot(&mut w, "25-search");
            w.close_over(false);
        }
        pictures::display(None, false);
        assert!(!pictures::contrast());
        nav::set_dark(None);
        super::super::ru::choose(crate::settings::Language::System);
    }

    #[test]
    fn list_icons_do_not_repeat_in_navigation_text() {
        for prefix in SYMBOLS {
            let name = format!("{prefix}Список");
            assert_eq!(list_symbol(&name), (Some(prefix.trim()), "Список"));
        }
        for name in ["", "Tasks", "Work 💻", "A team", "📌text", "🔥🔥 Срочно"] {
            assert_eq!(list_symbol(name), (None, name));
        }
        assert_eq!(list_symbol("👩🏽‍💻  Dev"), (Some("👩🏽‍💻"), "Dev"));
        assert_eq!(list_symbol("❤️ Дом"), (Some("❤️"), "Дом"));
        assert_eq!(list_symbol("🚀"), (Some("🚀"), ""));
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
            assert_eq!(w.picker.unwrap().day, today.add(6));
            w.close_over(false);
            w.close_side(false);
            // Clearing asks first, and only then clears.
            w.go(View::List(team));
            w.activate(Hit::ClearDone, false);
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
            w.hover = Some(Hit::Nav(View::List(team)));
        });
        shot("c11-narrow");
        window(&mut |w| w.go(View::All));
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
            w.activate(Hit::ClearDone, false);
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
        assert!(w.rect_of(Hit::Nav(View::List(id)))[2] > 0.);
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
        let shown = w.board.prefs.show_done;
        w.activate(pick(&w, PageAction::ShowDone), false);
        assert_eq!(w.wants_done.take(), Some(!shown));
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
            let b = w.rect_of(action);
            assert!(b[2] > 0.);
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
        w.text = "Line one".into();
        w.key(VK_RETURN.0, false, false);
        assert!(w.text.contains('\n'));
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
        w.go(View::Next7);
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
        w.activate(Hit::PersonFilter(0), true);
        assert!(w.visible_task(w.board.task(second).unwrap(), today));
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
        g.resize(&w.surface, 1280, 800)?;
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
        w.activate(Hit::SpaceHead, true);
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
        assert!(w.space_open);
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
                g.resize(&w.surface, width, height)?;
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
            g.resize(&w.surface, width, height)?;
            w.size = (width, height);
            w.draw(&g, false)?;
            let (files, settings) = (w.rect_of(Hit::Files), w.rect_of(Hit::AppSettings));
            assert!(files[3] > 0. && files[1] + files[3] < settings[1]);
            assert!(
                settings[1] - files[1] < 40. * w.scale(),
                "right over Settings"
            );
            w.activate(Hit::Files, true);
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
        assert_eq!(w.focus, Some(Hit::Files));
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

    #[test]
    fn a_card_is_as_tall_as_what_it_holds() {
        for s in [1.0, 1.25, 1.5, 2.0] {
            let line = 19.0 * s;
            let bare = Card::new(line, false, s);
            let full = Card::new(line, true, s);
            let long = Card::new(2.0 * line, true, s);
            assert!((full.height - bare.height - 26.0 * s).abs() < 0.01);
            assert!((long.height - full.height - line).abs() < 0.01);
            assert_eq!(bare.details, bare.actions);
            for card in [bare, full, long] {
                // The title and the 30 px buttons, none over another, room under the last.
                assert!(card.details >= CARD_TOP * s + line);
                assert!((card.height - card.actions - 36.0 * s).abs() < 0.01);
            }
            assert!(full.actions - full.details >= 22.0 * s);
            let all = column_height([bare, full, long].iter().map(|c| c.height), s);
            let each = bare.height + full.height + long.height;
            assert!((all - each - 28.0 * s).abs() < 0.01);
            assert_eq!(column_height(std::iter::empty(), s), 4.0 * s);
        }
        let mut board = Board::empty();
        board.take_local(None, true, now().day);
        let list = board.lists[0].id;
        let id = board.add("Task", list, 0, None, false).unwrap();
        assert!(!has_details(board.task(id).unwrap()));
        board.task_mut(id).unwrap().tags.push("home".into());
        assert!(has_details(board.task(id).unwrap()));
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
            assert!((bare[1] - tall[1] - tall[3] - 8.0 * scale).abs() < 0.01);
            assert!((last[1] - bare[1] - bare[3] - 8.0 * scale).abs() < 0.01);
            let foot = w.rect_of(Hit::Column(0));
            assert!((foot[1] + foot[3] - last[1] - last[3] - 12.0 * scale).abs() < 0.01);
            // Its first and last pixels are the card's own; the gap under it is the column's.
            for (hub, r) in [("t1", tall), ("t2", bare)] {
                for y in [r[1] + 2.0, r[1] + r[3] - 2.0] {
                    let hit = Hit::Row(of(&w, hub));
                    assert_eq!(w.hit_at(r[0] + r[2] / 2.0, y), Some(hit));
                }
                let under = w.hit_at(r[0] + r[2] / 2.0, r[1] + r[3] + 4.0 * scale);
                assert_eq!(under, Some(Hit::Column(0)));
                let day = w.rect_of(Hit::CardDay(of(&w, hub)));
                assert!(day[1] + day[3] < r[1] + r[3] && day[3] == 30.0 * scale);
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
                    let card = strip.pitch - 16. * scale;
                    assert!(card >= width.min(264. * scale) - 0.01 && card <= 380. * scale + 0.01);
                    let end = n as f64 * strip.pitch - 16. * scale - strip.limit;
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
        // A comment too, also as the window closes.
        w.start_edit(Edit::Comment, "Not sent".into());
        let b = w.take_board();
        assert_eq!(b.comment_drafts[&task], "Not sent");
        let mut w = TasksWindow::new(hwnd, &g, b, &root)?;
        w.open_task(task, None);
        w.activate(Hit::CommentAdd, false);
        assert_eq!(w.text, "Not sent");
        w.draw(&g, false)?;
        Ok(())
    }
}
