// SPDX-License-Identifier: GPL-3.0-or-later

//! The Tasks window: a planner of its own beside the island, in three zones — the menu of views, lists and the
//! space's boards on the left, the tasks (a list, a board, the calendar) in the middle, the open task on the right.
//! A window of its own, as Settings is, because three zones want room the island's panel doesn't have, it is resized
//! and Alt+Tabbed to like any program, and Esc and Tab work in it as they do in any window. The tasks are the hub's
//! (`planner.rs`, fed by `tasks_hub.rs`): what is changed here goes to the hub and every device, and the hub rings
//! the reminders.

use std::cell::{Cell, RefCell};
use std::path::Path;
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
use super::paint::{self, Format, Text, color};
use super::settings_window::{Palette, accent, dark_mode, high_contrast, palette, ring};
use crate::calendar::{self, Day};
use crate::planner::{
    self, Ask, At, Board, BoardLook, Due, Filter, Kind, Lang, REPEATS, Remind, Repeat, Subtask,
    Theme, View,
};

/// The window as it first opens, and no smaller (pixels at 96 DPI).
pub const SIZE: (f64, f64) = (1180.0, 760.0);
pub const LEAST: (f64, f64) = (520.0, 460.0);

const MENU: f64 = 248.0;
const MENU_MINI: f64 = 56.0;
const PANEL: f64 = 372.0;
/// Below this, the menu shows its icons only; and the middle never narrower than this beside the open task (else
/// the task comes over it).
const NARROW: f64 = 820.0;
const LEAST_MIDDLE: f64 = 420.0;
const NAV: f64 = 34.0;
const ROW: f64 = 40.0;
const HEAD: f64 = 60.0;
const TOOLS: f64 = 40.0;
const QUICK: f64 = 44.0;
const PAD: f64 = 20.0;
const COLUMN: f64 = 252.0;
const RADIUS: f64 = 6.0;

/// Something on screen a click or a key can reach.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Hit {
    HubChat,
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
    /// A board's column, where a card can be dropped.
    Column(usize),
    Check(u32),
    Row(u32),
    RowMenu(u32),
    /// A row's own delete, beside its ⋯ under the pointer.
    RowDelete(u32),
    Suggest,
    SuggestAdd(u32),
    Look(BoardLook),
    FilterButton,
    ClearDone,
    CalToday,
    CalStep(bool),
    CalPeriod(u8),
    CalAdd,
    CalSlot(i64, u32),
    Close,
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
    AssignButton,
    FileAdd,
    FileOpen(usize),
    FileRemove(usize),
    CommentAdd,
    CommentRemove(usize),
    Done,
    SubCheck(usize),
    SubRemove(usize),
    SubAdd,
    TagAdd,
    TagRemove(usize),
    Delete,
    Pop(usize),
    PickDay(i32),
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
    Pref(u8, u8),
    FeedItem(usize),
    FeedClear,
    ToastUndo,
}

impl Hit {
    /// Whether Tab stops on it.
    fn stops(self) -> bool {
        !matches!(self, Hit::Scrim | Hit::Column(_) | Hit::CalSlot(..))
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
    Title,
    Note,
    NewList,
    NewTeamList(u32),
    /// A list's new name, typed where its name was.
    RenameList(u32),
    NewWorkspace,
    InviteEmail(u32),
    ClaimEmailInvite,
    Subtask,
    Tag,
    Search,
    Dialog,
    Comment,
}

/// A small menu by what opened it.
#[derive(Debug, Clone, PartialEq)]
enum PopKind {
    Remind,
    Due,
    List,
    Repeat,
    Tag,
    Row(u32),
    /// A list's own menu (a right click on it in the menu).
    ListMenu(u32),
    Filter,
    Assign,
}

/// What a list's menu offers.
#[derive(Debug, Clone, Copy, PartialEq)]
enum ListAction {
    Rename,
    ClearDone,
    Delete,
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
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Dialog {
    /// A list and its tasks, for everyone in its space: the one delete that asks first (it can't be undone).
    DeleteList(u32),
    CreateView,
    /// A new task on a day (and at a time) from the calendar: its title asked for.
    NewTask(Due),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Over {
    HubChat,
    Pop,
    Picker,
    Dialog,
    Search,
    Feed,
    Settings,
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

pub struct TasksWindow {
    hub_chat: hosted_chat::Chat,
    hub_chat_scroll: f64,
    hub_chat_limit: Cell<f64>,
    pub hwnd: HWND,
    /// Settings were asked for (the menu's foot): the window shows them instead, once Isle has the click.
    pub wants_settings: bool,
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
    side: Side,
    /// What the task was opened from: the focus goes back there when it closes.
    opened_from: Option<Hit>,
    over: Option<Over>,
    pop: Option<Pop>,
    picker: Option<Picker>,
    dialog: Option<Dialog>,
    dialog_pick: usize,
    edit: Option<Edit>,
    /// The workspace being created, by its request's id, and since when.
    creating_workspace: Option<(String, Instant)>,
    team_request: Option<(String, &'static str, Instant)>,
    team_invites: Vec<(String, String)>,
    text: String,
    /// Words under a field that was asked of in vain ("Type a title first").
    error: Option<(Edit, &'static str)>,
    /// A word at the foot of the middle, gone with the next click.
    toast: Option<String>,
    /// Deletes that can be undone a while (the newest shows with its Undo).
    undos: planner::Undos,
    looks: Vec<(u32, BoardLook)>,
    filter: Filter,
    period: u8,
    cal_start: Day,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    press_at: (f64, f64),
    dragging: Option<u32>,
    pointer: (f64, f64),
    focus: Option<Hit>,
    ringed: bool,
    scroll: f64,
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
fn pick_file(owner: HWND) -> Option<std::path::PathBuf> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::{
        FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
    };
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog
            .SetOptions(options | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM)
            .ok()?;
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

fn inside(r: [f64; 4], x: f64, y: f64) -> bool {
    x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3]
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
            hwnd,
            wants_settings: false,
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
            side: Side::Nothing,
            opened_from: None,
            over: None,
            pop: None,
            picker: None,
            dialog: None,
            dialog_pick: 0,
            edit: None,
            creating_workspace: None,
            team_request: None,
            team_invites: Vec::new(),
            text: String::new(),
            error: None,
            toast: None,
            undos: planner::Undos::default(),
            looks: Vec::new(),
            filter: Filter::Everything,
            period: 7,
            cal_start: week,
            hover: None,
            pressed: None,
            press_at: (0.0, 0.0),
            dragging: None,
            pointer: (0.0, 0.0),
            focus: None,
            ringed: false,
            scroll: 0.0,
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
        window.resize(graphics)?;
        Ok(window)
    }

    fn scale(&self) -> f64 {
        f64::from(unsafe { GetDpiForWindow(self.hwnd) }.max(96)) / 96.0
    }

    fn dark(&self) -> bool {
        match self.board.prefs.theme {
            Theme::Auto => dark_mode(),
            Theme::Light => false,
            Theme::Dark => true,
        }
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
    /// The tasks, for the app to keep while the window is closed.
    pub fn take_board(&mut self) -> Board {
        // The window going: what could still be undone is deleted for good.
        let ids = self.undos.drain();
        self.board.release(&ids);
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

    /// `UNDO_TIMER` came: deletes past their Undo let go (told to the hub); whether anything changed.
    pub(super) fn undo_expired(&mut self) -> bool {
        let ids = self.undos.expire(Instant::now());
        self.board.release(&ids);
        self.arm_undo_timer();
        !ids.is_empty()
    }

    /// What a list's menu offers it.
    fn list_actions(&self, list: u32) -> Vec<ListAction> {
        let mut actions = Vec::new();
        if self.board.list_renamable(list) {
            actions.push(ListAction::Rename);
        }
        if !self
            .board
            .completed_in(View::List(list), now().day)
            .is_empty()
        {
            actions.push(ListAction::ClearDone);
        }
        if self.board.list_deletable(list) {
            actions.push(ListAction::Delete);
        }
        actions
    }

    /// Done tasks of `view` cleared, with an Undo.
    fn clear_done(&mut self, view: View) {
        let ids = self.board.completed_in(view, now().day);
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
            self.close_over(false);
            if let Some(list) = self.board.task(id).map(|t| t.list) {
                self.go(View::List(list));
            }
            self.open_task(id, Some(Hit::Row(id)));
        }
    }

    pub fn board_mut(&mut self) -> &mut Board {
        &mut self.board
    }

    pub fn forget(&self) {
        self.icons.forget();
    }

    pub fn remember(&self, path: &Path) {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowPlacement, SW_SHOWMAXIMIZED, WINDOWPLACEMENT,
        };
        let mut place = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if unsafe { GetWindowPlacement(self.hwnd, &mut place) }.is_err() {
            return;
        }
        let r = place.rcNormalPosition;
        let maximized = place.showCmd == SW_SHOWMAXIMIZED.0 as u32;
        let _ = std::fs::write(
            path,
            format!(
                "{} {} {} {} {}\n",
                r.left,
                r.top,
                r.right,
                r.bottom,
                u8::from(maximized)
            ),
        );
    }

    // Where things are.

    fn narrow(&self) -> bool {
        f64::from(self.size.0) < NARROW * self.scale()
    }

    fn menu_width(&self) -> f64 {
        let s = self.scale();
        if self.collapsed || self.narrow() {
            MENU_MINI * s
        } else {
            MENU * s
        }
    }

    /// Whether the open task's panel comes over the middle (the window too narrow for both).
    fn panel_over(&self) -> bool {
        let s = self.scale();
        f64::from(self.size.0) - self.menu_width() - PANEL * s < LEAST_MIDDLE * s
    }

    fn side_open(&self) -> bool {
        self.side != Side::Nothing
    }

    /// The middle's left and right.
    fn middle(&self) -> (f64, f64) {
        let s = self.scale();
        let right = if self.side_open() && !self.panel_over() {
            f64::from(self.size.0) - PANEL * s
        } else {
            f64::from(self.size.0)
        };
        (self.menu_width(), right)
    }

    fn look(&self, list: u32) -> BoardLook {
        self.looks
            .iter()
            .find(|(id, _)| *id == list)
            .map(|(_, look)| *look)
            .unwrap_or_default()
    }

    fn board_shown(&self) -> Option<u32> {
        match self.view {
            View::List(id)
                if self
                    .board
                    .list(id)
                    .is_some_and(|l| l.kind == Kind::Board && !l.columns.is_empty()) =>
            {
                Some(id)
            }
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
        let ui = palette(dark, accent());
        let font = |size: f64, weight: f32| graphics.system_text((size * s) as f32, weight);
        let fonts = Fonts {
            big: font(26.0, 600.0)?,
            title: font(20.0, 600.0)?,
            head: font(13.0, 600.0)?,
            body: font(14.0, 400.0)?,
            small: font(12.0, 400.0)?,
            tiny: font(11.0, 600.0)?,
        };
        self.targets.borrow_mut().clear();
        self.modal_from.set(0);
        let now = now();
        self.twelve.set(twelve);
        let (size, mica) = (self.size, self.mica);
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
            };
            let (w, h) = (f64::from(size.0), f64::from(size.1));
            if !mica {
                p.fill([0.0, 0.0, w, h], 0.0, ui.background);
            }
            self.draw_menu(&p, false);
            self.draw_middle(&p);
            self.draw_top_icons(&p);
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
                    Over::Pop => self.draw_pop(&p),
                    Over::Picker => self.draw_picker(&p),
                    Over::Dialog => self.draw_dialog(&p),
                    Over::Search => self.draw_search(&p),
                    Over::HubChat => self.draw_hub_chat(&p),
                    Over::Feed => self.draw_feed(&p),
                    Over::Settings => self.draw_settings(&p),
                }
            }
            if let Some(id) = self.dragging
                && let Some(task) = self.board.task(id)
            {
                let (x, y) = self.pointer;
                let r = [x - 110.0 * s, y - 18.0 * s, 220.0 * s, 36.0 * s];
                p.fill(r, RADIUS * s, ui.card);
                p.fill(r, RADIUS * s, paint::color(0.5, 0.5, 0.5, 0.15));
                p.stroke(r, RADIUS * s, ui.accent);
                p.text_mid(
                    &task.title,
                    &fonts.body,
                    r[0] + 12.0 * s,
                    r,
                    ui.text,
                    r[2] - 24.0 * s,
                );
            }
        })
    }

    fn draw_menu(&self, p: &Painter, over: bool) {
        let s = p.s;
        let ui = p.ui;
        let h = f64::from(self.size.1);
        let mini = !over && (self.collapsed || self.narrow());
        let w = if over { MENU * s } else { self.menu_width() };
        if over {
            p.fill([0.0, 0.0, w, h], 0.0, ui.background);
            p.fill([0.0, 0.0, w, h], 0.0, ui.card);
        }
        p.fill([w - s, 0.0, s, h], 0.0, ui.separator);
        // The collapse button and the window's name.
        let top = 12.0 * s;
        let button = [10.0 * s, top, 36.0 * s, 32.0 * s];
        p.button_icon(
            button,
            if mini {
                "isle-chevron-right-symbolic"
            } else {
                "isle-chevron-left-symbolic"
            },
            Hit::Collapse,
        );
        if !mini {
            // Whose tasks these are, as the hub knows them.
            let who = &self.board.me.1;
            let ww = if who.is_empty() {
                0.0
            } else {
                (p.measure(who, &p.f.small) + 8.0 * s).min(w * 0.45)
            };
            p.text_mid(
                "Tasks",
                &p.f.head,
                54.0 * s,
                button,
                ui.text,
                w - 74.0 * s - ww,
            );
            if !who.is_empty() {
                p.text_right(who, &p.f.small, w - 14.0 * s, button, ui.secondary);
            }
        }
        let mut y = top + 44.0 * s - self.menu_scroll;
        // Settings stay at the menu's foot; the rest scrolls above them.
        let foot = (NAV + 17.0) * s;
        p.clip([0.0, top + 40.0 * s, w, h - top - 40.0 * s - foot]);
        let item = |y: &mut f64,
                    icon: &'static str,
                    name: &str,
                    hit: Hit,
                    on: bool,
                    depth: u8,
                    count: Option<usize>| {
            let x = 8.0 * s;
            let r = [x, *y, w - 16.0 * s, NAV * s];
            if on || p.lit(hit) {
                p.fill(r, 4.0 * s, if on { ui.nav_on } else { ui.nav_hover });
            }
            if on {
                p.fill(
                    [x, *y + NAV * s / 2.0 - 8.0 * s, 3.0 * s, 16.0 * s],
                    1.5 * s,
                    ui.accent,
                );
            }
            let indent = if mini {
                0.0
            } else {
                f64::from(depth) * 16.0 * s
            };
            let gx = if mini {
                x + (r[2] - 18.0 * s) / 2.0
            } else {
                x + 12.0 * s + indent
            };
            p.icon(
                icon,
                gx,
                *y + (NAV * s - 18.0 * s) / 2.0,
                18.0 * s,
                if on { ui.accent } else { ui.text },
            );
            if !mini {
                let right = if count.is_some() { 36.0 * s } else { 10.0 * s };
                p.text_mid(
                    name,
                    &p.f.body,
                    gx + 30.0 * s,
                    r,
                    ui.text,
                    r[0] + r[2] - right - gx - 30.0 * s,
                );
                if let Some(n) = count.filter(|n| *n > 0) {
                    p.text_right(
                        &n.to_string(),
                        &p.f.small,
                        r[0] + r[2] - 10.0 * s,
                        r,
                        ui.secondary,
                    );
                }
            }
            p.hit(r, hit);
            p.ring_if(hit, r, 4.0 * s);
            *y += (NAV + 2.0) * s;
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
        for (view, icon, name) in [
            (View::MyDay, "isle-sun-symbolic", "My day"),
            (View::Next7, "isle-clock-symbolic", "Next 7 days"),
            (View::All, "isle-tasks", "All tasks"),
            (View::Calendar, "isle-calendar", "Calendar"),
        ] {
            let n = if view == View::Calendar {
                None
            } else {
                count(view)
            };
            item(&mut y, icon, name, Hit::Nav(view), self.view == view, 0, n);
        }
        for (id, name) in &self.board.views {
            item(
                &mut y,
                "isle-apps",
                name,
                Hit::Nav(View::Custom(*id)),
                self.view == View::Custom(*id),
                0,
                None,
            );
        }
        item(
            &mut y,
            "isle-plus-symbolic",
            "Create view",
            Hit::CreateView,
            false,
            0,
            None,
        );
        // My lists, then the space: a heading each that folds its lists away.
        let heading = |y: &mut f64, name: &str, open: bool, hit: Hit| {
            *y += 10.0 * s;
            let r = [8.0 * s, *y, w - 16.0 * s, 28.0 * s];
            if p.lit(hit) {
                p.fill(r, 4.0 * s, ui.nav_hover);
            }
            if mini {
                p.fill(
                    [16.0 * s, *y + 13.0 * s, w - 32.0 * s, s],
                    0.0,
                    ui.separator,
                );
            } else {
                p.text_mid(name, &p.f.head, 20.0 * s, r, ui.text, w - 80.0 * s);
                p.icon(
                    if open {
                        "isle-chevron-down-symbolic"
                    } else {
                        "isle-chevron-right-symbolic"
                    },
                    w - 40.0 * s,
                    *y + 6.0 * s,
                    16.0 * s,
                    ui.secondary,
                );
            }
            p.hit(r, hit);
            p.ring_if(hit, r, 4.0 * s);
            *y += 30.0 * s;
        };
        // A list being renamed: its name in a field where it was.
        let rename = |y: &mut f64, list: u32| {
            let edit = Edit::RenameList(list);
            if self.edit != Some(edit) || mini {
                return false;
            }
            let r = [8.0 * s, *y, w - 16.0 * s, NAV * s];
            p.field(r, &self.text, "List name, then Enter", true);
            *y += (NAV + 2.0) * s;
            if let Some((failed, words)) = self.error
                && failed == edit
            {
                *y += p.wrapped(
                    words,
                    &p.f.small,
                    20.0 * s,
                    *y,
                    w - 30.0 * s,
                    ui.accent_error(),
                );
            }
            true
        };
        heading(&mut y, "My lists", self.lists_open, Hit::ListsHead);
        if self.lists_open {
            for list in self.board.lists.iter().filter(|l| l.kind == Kind::Personal) {
                if rename(&mut y, list.id) {
                    continue;
                }
                let n = count(View::List(list.id));
                item(
                    &mut y,
                    list.icon,
                    &list.name,
                    Hit::Nav(View::List(list.id)),
                    self.view == View::List(list.id),
                    0,
                    n,
                );
            }
            if self.edit == Some(Edit::NewList) && !mini {
                let r = [8.0 * s, y, w - 16.0 * s, NAV * s];
                p.field(r, &self.text, "List name, then Enter", true);
                y += (NAV + 2.0) * s;
                if let Some((Edit::NewList, words)) = self.error {
                    p.text(
                        words,
                        &p.f.small,
                        20.0 * s,
                        y,
                        ui.accent_error(),
                        w - 30.0 * s,
                    );
                    y += 18.0 * s;
                }
            } else {
                item(
                    &mut y,
                    "isle-plus-symbolic",
                    "New list",
                    Hit::NewList,
                    false,
                    0,
                    None,
                );
            }
        }
        if self.edit == Some(Edit::NewWorkspace) && !mini {
            let r = [8.0 * s, y, w - 16.0 * s, NAV * s];
            p.field(r, &self.text, "Workspace name, then Enter", true);
            y += (NAV + 2.0) * s;
            if let Some((Edit::NewWorkspace, message)) = self.error {
                y += p.wrapped(
                    message,
                    &p.f.small,
                    20.0 * s,
                    y,
                    w - 30.0 * s,
                    ui.accent_error(),
                );
            }
        } else if self.board.teams() {
            if self.creating_workspace.is_some() {
                if !mini {
                    y += p.wrapped(
                        "Creating workspace…",
                        &p.f.small,
                        20.0 * s,
                        y,
                        w - 30.0 * s,
                        ui.secondary,
                    );
                }
            } else {
                item(
                    &mut y,
                    "isle-plus-symbolic",
                    "New workspace",
                    Hit::NewWorkspace,
                    false,
                    0,
                    None,
                );
            }
        }
        if self.board.hub_chat() {
            item(
                &mut y,
                "isle-bell",
                "Hub chat",
                Hit::HubChat,
                false,
                0,
                None,
            );
        }
        let pending_mail = self
            .team_request
            .as_ref()
            .and_then(|(_, op, _)| mail_pending_label(op));
        if self.board.teams() {
            item(
                &mut y,
                "isle-bell",
                "Workspace invitations",
                Hit::RefreshInvites,
                false,
                0,
                None,
            );
            if let Some(status) = pending_mail {
                if !mini {
                    y += p.wrapped(status, &p.f.small, 20.0 * s, y, w - 30.0 * s, ui.secondary);
                }
            } else if !self.board.email_invites
                && !mini
                && self
                    .board
                    .shared_spaces()
                    .iter()
                    .any(|space| space.role == "owner")
            {
                y += p.wrapped(
                    "Email invites are not available on this hub",
                    &p.f.small,
                    20.0 * s,
                    y,
                    w - 30.0 * s,
                    ui.secondary,
                );
            }
            if self.board.email_invites && pending_mail.is_none() {
                if self.edit == Some(Edit::ClaimEmailInvite) && !mini {
                    let r = [8.0 * s, y, w - 16.0 * s, NAV * s];
                    p.field(r, &self.text, "Email invitation code, then Enter", true);
                    y += (NAV + 2.0) * s;
                    if let Some((Edit::ClaimEmailInvite, words)) = self.error {
                        y += p.wrapped(
                            words,
                            &p.f.small,
                            20.0 * s,
                            y,
                            w - 30.0 * s,
                            ui.accent_error(),
                        );
                    }
                } else {
                    item(
                        &mut y,
                        "isle-link",
                        "Accept email invitation",
                        Hit::ClaimEmailInvite,
                        false,
                        0,
                        None,
                    );
                }
            }
            for (index, (_, label)) in self.team_invites.iter().enumerate() {
                item(
                    &mut y,
                    "isle-plus-symbolic",
                    label,
                    Hit::AcceptInvite(index),
                    false,
                    0,
                    None,
                );
            }
        }
        // Each shared space, with its lists.
        for space in self.board.shared_spaces() {
            heading(&mut y, &space.name, self.space_open, Hit::SpaceHead);
            if self.space_open {
                for list in self
                    .board
                    .lists
                    .iter()
                    .filter(|l| l.space == space.id && l.kind == Kind::Board)
                {
                    if rename(&mut y, list.id) {
                        continue;
                    }
                    let n = count(View::List(list.id));
                    item(
                        &mut y,
                        list.icon,
                        &list.name,
                        Hit::Nav(View::List(list.id)),
                        self.view == View::List(list.id),
                        list.depth,
                        n,
                    );
                }
                if let Some(anchor) = self
                    .board
                    .lists
                    .iter()
                    .find(|l| l.space == space.id && l.kind == Kind::Board)
                    && self.board.teams()
                    && self.board.writable(anchor.id)
                {
                    let edit = Edit::NewTeamList(anchor.id);
                    if self.edit == Some(edit) && !mini {
                        let r = [8.0 * s, y, w - 16.0 * s, NAV * s];
                        p.field(r, &self.text, "List name, then Enter", true);
                        y += (NAV + 2.0) * s;
                        if let Some((failed, words)) = self.error
                            && failed == edit
                        {
                            y += p.wrapped(
                                words,
                                &p.f.small,
                                20.0 * s,
                                y,
                                w - 30.0 * s,
                                ui.accent_error(),
                            );
                        }
                    } else {
                        item(
                            &mut y,
                            "isle-plus-symbolic",
                            "New list",
                            Hit::NewTeamList(anchor.id),
                            false,
                            0,
                            None,
                        );
                    }
                }
                if space.role == "owner"
                    && self.board.teams()
                    && self.board.email_invites
                    && pending_mail.is_none()
                    && let Some(anchor) = self
                        .board
                        .lists
                        .iter()
                        .find(|l| l.space == space.id && l.kind == Kind::Board)
                {
                    let edit = Edit::InviteEmail(anchor.id);
                    if self.edit == Some(edit) && !mini {
                        let r = [8.0 * s, y, w - 16.0 * s, NAV * s];
                        p.field(r, &self.text, "Email address, then Enter", true);
                        y += (NAV + 2.0) * s;
                        if let Some((failed, words)) = self.error
                            && failed == edit
                        {
                            y += p.wrapped(
                                words,
                                &p.f.small,
                                20.0 * s,
                                y,
                                w - 30.0 * s,
                                ui.accent_error(),
                            );
                        }
                    } else {
                        item(
                            &mut y,
                            "isle-plus-symbolic",
                            "Invite by email",
                            Hit::InviteEmail(anchor.id),
                            false,
                            0,
                            None,
                        );
                    }
                }
            }
        }
        if !mini && !self.board.online {
            y += 12.0 * s;
            let note = if self.board.lists.is_empty() {
                "Not connected to the hub yet. Your tasks show here once this computer reaches it."
            } else {
                "Not connected to the hub. Changes made now are sent once it is back."
            };
            let used = p.wrapped(note, &p.f.small, 20.0 * s, y, w - 40.0 * s, ui.secondary);
            y += used;
        }
        p.unclip();
        p.fill([16.0 * s, h - foot, w - 32.0 * s, s], 0.0, ui.separator);
        let mut foot_y = h - foot + 8.0 * s;
        item(
            &mut foot_y,
            "isle-settings",
            "Settings",
            Hit::AppSettings,
            false,
            0,
            None,
        );
        let room = h - top - 44.0 * s - foot;
        self.most_menu
            .set((y + self.menu_scroll - top - 44.0 * s - room + 20.0 * s).max(0.0));
    }

    fn draw_top_icons(&self, p: &Painter) {
        let s = p.s;
        let w = f64::from(self.size.0);
        let mut x = w - 12.0 * s - 36.0 * s;
        for (icon, hit) in [
            ("isle-settings", Hit::Gear),
            ("isle-bell", Hit::Bell),
            ("isle-search", Hit::Search),
        ] {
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

    fn draw_middle(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let (left, right) = self.middle();
        let h = f64::from(self.size.1);
        let x = left + PAD * s;
        let width = (right - left - 2.0 * PAD * s).max(80.0 * s);
        // The title (and the date in My day), then the view's tools.
        let title = self.view_name();
        let top_room = 3.0 * 40.0 * s + 12.0 * s;
        let title_width = (right - x - top_room).max(60.0 * s);
        p.text(&title, &p.f.title, x, 16.0 * s, ui.text, title_width);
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
                    let people = self.board.people_of(id).len();
                    format!("{space} \u{2022} {} {people}", tr("People:"))
                }
                _ => tr("My lists"),
            },
            _ => String::new(),
        };
        if !sub.is_empty() {
            p.text(&sub, &p.f.small, x, 42.0 * s, ui.secondary, title_width);
        }
        let mut top = HEAD * s + 8.0 * s;
        let tools = [x, top, width, 32.0 * s];
        let mut tx = x;
        let mut tool = |label: &str, icon: &'static str, hit: Hit, on: bool| {
            let width = p.measure(label, &p.f.body) + if icon.is_empty() { 24.0 } else { 46.0 } * s;
            let r = [tx, tools[1], width, tools[3]];
            p.pill_button(r, icon, label, hit, on);
            tx += width + 8.0 * s;
        };
        match self.view {
            View::MyDay => tool(
                "Suggestions",
                "isle-sparkle-symbolic",
                Hit::Suggest,
                self.side == Side::Suggestions,
            ),
            View::Calendar => {
                tool("Today", "", Hit::CalToday, false);
                tool("", "isle-chevron-left-symbolic", Hit::CalStep(false), false);
                tool("", "isle-chevron-right-symbolic", Hit::CalStep(true), false);
                for (n, name) in [(1u8, "Day"), (3, "3 days"), (7, "Week")] {
                    tool(name, "", Hit::CalPeriod(n), self.period == n);
                }
                tool("Add", "isle-plus-symbolic", Hit::CalAdd, false);
            }
            View::List(id) if self.board_shown() == Some(id) => {
                let look = self.look(id);
                for (l, name, icon) in [
                    (BoardLook::Columns, "Board", "isle-apps"),
                    (BoardLook::Rows, "List", "isle-tasks"),
                    (BoardLook::Calendar, "Calendar", "isle-calendar"),
                ] {
                    tool(name, icon, Hit::Look(l), look == l);
                }
                let filter = filter_name(&self.filter);
                tool(
                    &filter,
                    "isle-search",
                    Hit::FilterButton,
                    self.filter != Filter::Everything,
                );
                tool("Clear completed", "", Hit::ClearDone, false);
            }
            _ => {
                let filter = filter_name(&self.filter);
                tool(
                    &filter,
                    "isle-search",
                    Hit::FilterButton,
                    self.filter != Filter::Everything,
                );
                tool("Clear completed", "", Hit::ClearDone, false);
            }
        }
        top += TOOLS * s + 4.0 * s;
        let quick = matches!(self.view, View::MyDay | View::All | View::Custom(_))
            || (matches!(self.view, View::List(_)) && self.board_shown().is_none());
        let bottom = if quick { h - QUICK * s - 16.0 * s } else { h };
        let area = [left, top, right - left, bottom - top];
        p.clip(area);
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
            let r = [x, h - QUICK * s - 12.0 * s, width, QUICK * s - 4.0 * s];
            let hint = match self.view {
                View::MyDay => "Add a task to My day",
                _ => "Add a task \u{2014} the title is all it needs",
            };
            let editing = self.edit == Some(Edit::Quick);
            p.field(r, if editing { &self.text } else { "" }, hint, editing);
            if !editing {
                p.icon(
                    "isle-plus-symbolic",
                    r[0] + 10.0 * s,
                    r[1] + (r[3] - 16.0 * s) / 2.0,
                    16.0 * s,
                    ui.accent,
                );
            }
            p.hit(r, Hit::Quick);
            p.ring_if(Hit::Quick, r, RADIUS * s);
            if let Some((Edit::Quick, words)) = self.error {
                let words = tr(words);
                let wide = p.measure(&words, &p.f.small) + 16.0 * s;
                let e = [
                    r[0] + r[2] - wide - 8.0 * s,
                    r[1] + (r[3] - 22.0 * s) / 2.0,
                    wide,
                    22.0 * s,
                ];
                p.fill(e, 11.0 * s, ui.accent_error_soft());
                p.text_center(&words, &p.f.small, e, ui.accent_error());
            }
        }
    }

    /// My day, All tasks and a list: groups by date, rows; the height used.
    fn draw_grouped(&self, p: &Painter, x: f64, top: f64, width: f64) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let today = p.now.day;
        let mut tasks = self.board.tasks_in(self.view, today);
        tasks.retain(|t| planner::passes(&self.filter, t, today));
        let mut y = top;
        if self.view == View::MyDay {
            // Today's card: the date big, how many are left.
            let r = [x, y, width.min(560.0 * s), 70.0 * s];
            p.fill(r, RADIUS * s, ui.card);
            p.stroke(r, RADIUS * s, ui.stroke);
            p.text(
                &today.day.to_string(),
                &p.f.big,
                x + 18.0 * s,
                y + 14.0 * s,
                ui.accent,
                60.0 * s,
            );
            let left = tasks.iter().filter(|t| !t.done).count();
            let words = match (p.lang, left) {
                (_, 0) => tr("Nothing left for today"),
                (Lang::En, 1) => "1 task left for today".to_owned(),
                (Lang::En, n) => format!("{n} tasks left for today"),
                (Lang::Ru, n) => format!("Осталось на сегодня: {n}"),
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
            y += r[3] + 14.0 * s;
        }
        if tasks.is_empty() {
            let (head, line) = match self.view {
                View::MyDay => (
                    "Your day is clear",
                    "Open Suggestions to pick what to do today, or add a task below.",
                ),
                _ if self.filter != Filter::Everything => (
                    "Nothing matches the filter",
                    "Choose another filter, or show everything.",
                ),
                _ => (
                    "No tasks here yet",
                    "Type a title below and press Enter to add one.",
                ),
            };
            return y - top + self.empty(p, x, y + 20.0 * s, width, "isle-tasks", head, line);
        }
        let groups = self.board.groups(&tasks, today);
        let names = ["Today", "Tomorrow", "Upcoming", "No date"];
        let one_group = groups.iter().filter(|g| !g.is_empty()).count() == 1;
        for (group, name) in groups.iter().zip(names) {
            if group.is_empty() {
                continue;
            }
            if !one_group || self.view != View::MyDay {
                p.text(name, &p.f.head, x + 4.0 * s, y + 6.0 * s, ui.text, width);
                p.text_right(
                    &group.len().to_string(),
                    &p.f.small,
                    x + width - 4.0 * s,
                    [x, y + 6.0 * s, width, 18.0 * s],
                    ui.secondary,
                );
                y += 30.0 * s;
            }
            for id in group {
                if let Some(task) = self.board.task(*id) {
                    self.row(p, task, [x, y, width, ROW * s]);
                    y += (ROW + 4.0) * s;
                }
            }
            y += 8.0 * s;
        }
        y - top
    }

    /// An empty list's picture and words; the height used.
    #[allow(clippy::too_many_arguments)]
    fn empty(
        &self,
        p: &Painter,
        x: f64,
        y: f64,
        width: f64,
        icon: &'static str,
        head: &str,
        line: &str,
    ) -> f64 {
        let s = p.s;
        let mid = x + width / 2.0;
        p.circle(mid, y + 32.0 * s, 32.0 * s, p.ui.control);
        p.icon(icon, mid - 16.0 * s, y + 16.0 * s, 32.0 * s, p.ui.secondary);
        let head = tr(head);
        let hw = p.measure(&head, &p.f.title).min(width);
        p.text(
            &head,
            &p.f.title,
            mid - hw / 2.0,
            y + 76.0 * s,
            p.ui.text,
            width,
        );
        let line = tr(line);
        let lw = p.measure(&line, &p.f.body).min(width);
        p.text(
            &line,
            &p.f.body,
            mid - lw / 2.0,
            y + 106.0 * s,
            p.ui.secondary,
            width,
        );
        140.0 * s
    }

    /// A task's compact row: its circle, its title, and at the right its due time, a bell if it reminds, its list.
    fn row(&self, p: &Painter, task: &planner::Task, r: [f64; 4]) {
        let s = p.s;
        let ui = p.ui;
        let open = self.side == Side::Task(task.id);
        let hit = Hit::Row(task.id);
        p.fill(r, RADIUS * s, if open { ui.nav_on } else { ui.card });
        if p.lit(hit) && !open {
            p.fill(r, RADIUS * s, ui.card_hover);
        }
        p.stroke(r, RADIUS * s, ui.stroke);
        p.hit(r, hit);
        p.ring_if(hit, r, RADIUS * s);
        self.check(
            p,
            task.id,
            task.done,
            r[0] + 12.0 * s,
            r[1] + (r[3] - 20.0 * s) / 2.0,
        );
        // From the right: the list's icon, the bell, the due words, and the quick actions under the pointer.
        let mut right = r[0] + r[2] - 12.0 * s;
        if let Some(list) = self.board.list(task.list) {
            right -= 16.0 * s;
            p.icon(
                list.icon,
                right,
                r[1] + (r[3] - 16.0 * s) / 2.0,
                16.0 * s,
                ui.secondary,
            );
            right -= 10.0 * s;
        }
        if let Some(remind) = task.remind {
            // The reminder's own time beside its bell: the time alone on the due day, else the day too.
            let words = if task.due.is_some_and(|d| d.day == remind.at.day) {
                planner::time_words(remind.at.minute, p.twelve)
            } else {
                planner::at_words(remind.at, p.now.day, p.lang, p.twelve)
            };
            let ww = p.measure(&words, &p.f.small);
            right -= ww;
            p.text_mid(&words, &p.f.small, right, r, ui.accent, ww + 2.0 * s);
            right -= 20.0 * s;
            p.icon(
                "isle-bell-fill",
                right,
                r[1] + (r[3] - 16.0 * s) / 2.0,
                16.0 * s,
                ui.accent,
            );
            right -= 12.0 * s;
        }
        if let Some(due) = task.due {
            let words = planner::due_words(due, p.now.day, p.lang, p.twelve);
            let late = !task.done && due.day < p.now.day;
            let ww = p.measure(&words, &p.f.small);
            right -= ww;
            p.text_mid(
                &words,
                &p.f.small,
                right,
                r,
                if late {
                    ui.accent_error()
                } else {
                    ui.secondary
                },
                ww + 2.0 * s,
            );
            right -= 10.0 * s;
        }
        if task.my_day && self.view != View::MyDay {
            right -= 14.0 * s;
            p.icon(
                "isle-sun-symbolic",
                right,
                r[1] + (r[3] - 14.0 * s) / 2.0,
                14.0 * s,
                ui.secondary,
            );
            right -= 8.0 * s;
        }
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
                    4.0 * s,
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
            p.ring_if(action, m, 4.0 * s);
            right -= 4.0 * s;
        }
        right -= 2.0 * s;
        let tx = r[0] + 44.0 * s;
        let ink = if task.done { ui.secondary } else { ui.text };
        let tw = p.text_mid(
            &task.title,
            &p.f.body,
            tx,
            r,
            ink,
            (right - tx - 8.0 * s).max(20.0 * s),
        );
        if task.done {
            p.fill([tx, r[1] + r[3] / 2.0, tw, s], 0.0, ui.secondary);
        }
    }

    fn check(&self, p: &Painter, id: u32, done: bool, x: f64, y: f64) {
        let s = p.s;
        let d = 20.0 * s;
        let r = [x, y, d, d];
        let hit = Hit::Check(id);
        if done {
            p.circle(x + d / 2.0, y + d / 2.0, d / 2.0, p.ui.accent);
            p.icon(
                "isle-check-symbolic",
                x + 3.0 * s,
                y + 3.0 * s,
                14.0 * s,
                p.ui.on_accent,
            );
        } else {
            if p.lit(hit) {
                p.circle(x + d / 2.0, y + d / 2.0, d / 2.0, p.ui.nav_hover);
                p.icon(
                    "isle-check-symbolic",
                    x + 3.0 * s,
                    y + 3.0 * s,
                    14.0 * s,
                    p.ui.secondary,
                );
            }
            p.stroke_width(r, d / 2.0, p.ui.secondary, 1.5 * s);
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
            tasks.retain(|t| planner::passes(&self.filter, t, today));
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
            let height = 38.0 * s + tasks.len() as f64 * (ROW + 4.0) * s + (ROW + 8.0) * s;
            let card = [x, y, width, height];
            p.fill(card, RADIUS * s, ui.card);
            p.stroke(card, RADIUS * s, ui.stroke);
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
            for task in tasks {
                self.row(p, task, [x + 8.0 * s, ry, width - 16.0 * s, ROW * s]);
                ry += (ROW + 4.0) * s;
            }
            let add = [x + 8.0 * s, ry, width - 16.0 * s, ROW * s];
            let number = day.number();
            let hit = Hit::QuickDay(number);
            if self.edit == Some(Edit::QuickDay(number)) {
                p.field(add, &self.text, "Title, then Enter", true);
                if let Some((Edit::QuickDay(_), words)) = self.error {
                    p.text_right(
                        words,
                        &p.f.small,
                        add[0] + add[2] - 10.0 * s,
                        add,
                        ui.accent_error(),
                    );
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
                p.text_mid(
                    "Add task",
                    &p.f.body,
                    add[0] + 44.0 * s,
                    add,
                    ui.accent,
                    add[2] - 60.0 * s,
                );
            }
            p.hit(add, hit);
            p.ring_if(hit, add, RADIUS * s);
            y += height + 12.0 * s;
        }
        y - top
    }

    /// A board as columns of cards, an "Add task" under each and "Add column" after them.
    fn draw_columns(&self, p: &Painter, id: u32, x: f64, top: f64, bottom: f64) -> f64 {
        let s = p.s;
        let ui = p.ui;
        let today = p.now.day;
        let Some(list) = self.board.list(id) else {
            return 0.0;
        };
        let mut cx = x - self.scroll;
        let card_h = 64.0 * s;
        let mut most: f64 = 0.0;
        for (i, name) in list.columns.iter().enumerate() {
            let mut cards: Vec<&planner::Task> = self
                .board
                .tasks_in(View::List(id), today)
                .into_iter()
                .filter(|t| t.column == i && planner::passes(&self.filter, t, today))
                .collect();
            cards.sort_by_key(|t| t.done);
            let height = (44.0 * s + cards.len() as f64 * (card_h + 8.0 * s) + 52.0 * s)
                .min(bottom - top - 8.0 * s);
            let col = [cx, top, COLUMN * s, height];
            let dropping = self.dragging.is_some()
                && inside(
                    [cx, top, COLUMN * s, bottom - top],
                    self.pointer.0,
                    self.pointer.1,
                );
            p.fill(col, RADIUS * s, ui.card);
            p.stroke(
                col,
                RADIUS * s,
                if dropping { ui.accent } else { ui.stroke },
            );
            p.hit([cx, top, COLUMN * s, bottom - top], Hit::Column(i));
            p.text(
                name,
                &p.f.head,
                cx + 14.0 * s,
                top + 14.0 * s,
                ui.text,
                COLUMN * s - 60.0 * s,
            );
            p.text_right(
                &cards.len().to_string(),
                &p.f.small,
                cx + COLUMN * s - 14.0 * s,
                [cx, top + 14.0 * s, COLUMN * s, 18.0 * s],
                ui.secondary,
            );
            let mut y = top + 44.0 * s;
            for task in cards {
                let r = [cx + 8.0 * s, y, COLUMN * s - 16.0 * s, card_h];
                let hit = Hit::Row(task.id);
                let open = self.side == Side::Task(task.id);
                p.fill(r, RADIUS * s, if open { ui.nav_on } else { ui.control });
                if p.lit(hit) {
                    p.fill(r, RADIUS * s, ui.card_hover);
                }
                if self.dragging == Some(task.id) {
                    p.stroke(r, RADIUS * s, ui.accent);
                }
                p.hit(r, hit);
                p.ring_if(hit, r, RADIUS * s);
                self.check(p, task.id, task.done, r[0] + 10.0 * s, r[1] + 10.0 * s);
                let ink = if task.done { ui.secondary } else { ui.text };
                p.text(
                    &task.title,
                    &p.f.body,
                    r[0] + 38.0 * s,
                    r[1] + 10.0 * s,
                    ink,
                    r[2] - 48.0 * s,
                );
                let mut bx = r[0] + 38.0 * s;
                let by = r[1] + 36.0 * s;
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
                        r[2] - 60.0 * s,
                    ) + 8.0 * s;
                }
                if task.remind.is_some() {
                    p.icon("isle-bell-fill", bx, by, 14.0 * s, ui.accent);
                    bx += 20.0 * s;
                }
                for tag in &task.tags {
                    let tw = p.measure(tag, &p.f.tiny) + 12.0 * s;
                    if bx + tw > r[0] + r[2] - 8.0 * s {
                        break;
                    }
                    let t = [bx, by - 1.0 * s, tw, 17.0 * s];
                    p.fill(t, 8.0 * s, ui.nav_on);
                    p.text_center(tag, &p.f.tiny, t, ui.secondary);
                    bx += tw + 4.0 * s;
                }
                y += card_h + 8.0 * s;
            }
            let add = [cx + 8.0 * s, y, COLUMN * s - 16.0 * s, 36.0 * s];
            let hit = Hit::QuickColumn(i);
            if self.edit == Some(Edit::QuickColumn(i)) {
                p.field(add, &self.text, "Title, then Enter", true);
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
                p.text_mid(
                    "Add task",
                    &p.f.body,
                    add[0] + 32.0 * s,
                    add,
                    ui.accent,
                    add[2] - 40.0 * s,
                );
            }
            p.hit(add, hit);
            p.ring_if(hit, add, RADIUS * s);
            most = most.max(height);
            cx += (COLUMN + 12.0) * s;
        }
        let add = [cx, top, COLUMN * s, 40.0 * s];
        if self.edit == Some(Edit::Column) {
            p.field(add, &self.text, "Column name, then Enter", true);
        } else {
            if p.lit(Hit::AddColumn) {
                p.fill(add, RADIUS * s, ui.nav_hover);
            }
            p.stroke(add, RADIUS * s, ui.stroke);
            p.icon(
                "isle-plus-symbolic",
                add[0] + 12.0 * s,
                add[1] + 12.0 * s,
                16.0 * s,
                ui.secondary,
            );
            p.text_mid(
                "Add column",
                &p.f.body,
                add[0] + 38.0 * s,
                add,
                ui.secondary,
                add[2] - 50.0 * s,
            );
        }
        p.hit(add, Hit::AddColumn);
        p.ring_if(Hit::AddColumn, add, RADIUS * s);
        // Scrolled sideways: how far the columns reach past the middle.
        let reach = cx + COLUMN * s + self.scroll - x;
        let (left, right) = self.middle();
        let room = right - left - 2.0 * PAD * s;
        (reach - room).max(0.0) + (bottom - top) - 16.0 * s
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
            .tasks_in(View::Calendar, today)
            .into_iter()
            .filter(|t| only.is_none_or(|id| t.list == id))
            .filter(|t| {
                t.due
                    .is_some_and(|d| d.day >= start && d.day < start.add(period))
            })
            .collect();
        // All day.
        let mut band = 0usize;
        for i in 0..period {
            let n = tasks
                .iter()
                .filter(|t| {
                    t.due
                        .is_some_and(|d| d.day == start.add(i) && d.minute.is_none())
                })
                .count();
            band = band.max(n.min(3));
        }
        let band_top = top + 50.0 * s;
        let band_h = (band.max(1) as f64) * 26.0 * s + 6.0 * s;
        p.text(
            "All day",
            &p.f.tiny,
            x,
            band_top + 6.0 * s,
            ui.secondary,
            gutter - 4.0 * s,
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
            let list: Vec<&&planner::Task> = tasks
                .iter()
                .filter(|t| t.due.is_some_and(|d| d.day == day && d.minute.is_none()))
                .collect();
            for (k, task) in list.iter().enumerate() {
                if k == 3 {
                    break;
                }
                let r = [cx + 2.0 * s, y, col_w - 4.0 * s, 22.0 * s];
                let hit = Hit::Row(task.id);
                // Solid, filled with the accent: a day's task, no time.
                p.fill(r, 11.0 * s, if task.done { ui.control } else { ui.accent });
                if p.lit(hit) {
                    p.fill(r, 11.0 * s, ui.card_hover);
                }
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
            if list.len() > 3 {
                p.text(
                    &format!("+{}", list.len() - 3),
                    &p.f.tiny,
                    cx + col_w - 24.0 * s,
                    band_top + band_h - 14.0 * s,
                    ui.secondary,
                    22.0 * s,
                );
            }
        }
        // Hours.
        let grid_top = band_top + band_h + 4.0 * s;
        let (first, last) = (7u32, 23u32);
        let hour_h = ((bottom - grid_top - 8.0 * s) / f64::from(last - first)).max(30.0 * s);
        let gy = grid_top - if only.is_none() { self.scroll } else { 0.0 };
        p.clip([x, grid_top, width, bottom - grid_top]);
        for hour in first..=last {
            let y = gy + f64::from(hour - first) * hour_h;
            p.fill([x + gutter, y, width - gutter, s], 0.0, ui.separator);
            p.text(
                &planner::time_words(hour * 60, p.twelve),
                &p.f.tiny,
                x,
                y - 6.0 * s,
                ui.secondary,
                gutter - 6.0 * s,
            );
            if hour < last {
                for i in 0..period {
                    let cx = x + gutter + i as f64 * col_w;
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
            p.fill([r[0], r[1], 4.0 * s, r[3]], 2.0 * s, ui.accent);
            if p.lit(hit) {
                p.fill(r, 4.0 * s, ui.card_hover);
            }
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
            p.ring_if(hit, r, 4.0 * s);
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
        grid_top - top + f64::from(last - first) * hour_h
    }

    /// The right: the open task, all its parts.
    fn draw_panel(&self, p: &Painter, id: u32) {
        let s = p.s;
        let ui = p.ui;
        let Some(task) = self.board.task(id) else {
            return;
        };
        let (w, h) = (f64::from(self.size.0), f64::from(self.size.1));
        let over = self.panel_over();
        let width = if over {
            (PANEL * s).min(w - 24.0 * s)
        } else {
            PANEL * s
        };
        let left = w - width;
        let top = HEAD * s - 4.0 * s;
        if over {
            p.fill([0.0, 0.0, left, h], 0.0, color(0.0, 0.0, 0.0, 0.25));
            p.hit([0.0, 0.0, left, h], Hit::Scrim);
            p.fill([left, top, width, h - top], 0.0, ui.background);
        }
        let panel = [left + 8.0 * s, top, width - 16.0 * s, h - top - 10.0 * s];
        p.fill(panel, RADIUS * s, ui.card);
        p.stroke(panel, RADIUS * s, ui.stroke);
        p.hit(panel, Hit::Scrim.not_scrim());
        let x = panel[0] + 16.0 * s;
        let inner = panel[2] - 32.0 * s;
        let mut y = panel[1] + 12.0 * s - self.panel_scroll;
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
        let lw = (p.measure(&place, &p.f.small) + 34.0 * s).min(inner - 44.0 * s);
        let lr = [x - 6.0 * s, y, lw, 28.0 * s];
        if p.lit(Hit::ListButton) {
            p.fill(lr, 4.0 * s, ui.nav_hover);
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
        p.ring_if(Hit::ListButton, lr, 4.0 * s);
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
        y += 38.0 * s;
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
            let used = p.wrapped(
                &task.title,
                &p.f.title,
                tr_[0],
                y,
                tr_[2],
                if task.done { ui.secondary } else { ui.text },
            );
            p.hit([tr_[0], y, tr_[2], used], Hit::Title);
            p.ring_if(Hit::Title, [tr_[0], y, tr_[2], used], 4.0 * s);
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
        // The fields: due, remind me (and its repeat), My day — each its own row, due and reminder never one.
        let row_h = 42.0 * s;
        let field = |y: &mut f64,
                     icon: &'static str,
                     label: &str,
                     value: &str,
                     set: bool,
                     hit: Hit,
                     clear: Option<Hit>| {
            let r = [x - 6.0 * s, *y, inner + 12.0 * s, row_h];
            if p.lit(hit) {
                p.fill(r, 4.0 * s, ui.nav_hover);
            }
            p.icon(
                icon,
                x,
                *y + (row_h - 18.0 * s) / 2.0,
                18.0 * s,
                if set { ui.accent } else { ui.secondary },
            );
            let right = r[0] + r[2] - if clear.is_some() { 40.0 } else { 10.0 } * s;
            let vw = p.measure(value, &p.f.small).min(inner * 0.62);
            let room = (right - vw - 12.0 * s - (x + 30.0 * s)).max(40.0 * s);
            p.text_mid(label, &p.f.body, x + 30.0 * s, r, ui.text, room);
            p.text_mid(
                value,
                &p.f.small,
                right - vw,
                r,
                if set { ui.accent } else { ui.secondary },
                vw + 2.0 * s,
            );
            p.hit(r, hit);
            p.ring_if(hit, r, 4.0 * s);
            if let Some(clear) = clear {
                let c = [
                    r[0] + r[2] - 34.0 * s,
                    *y + 8.0 * s,
                    28.0 * s,
                    row_h - 16.0 * s,
                ];
                p.button_icon(c, "isle-close-symbolic", clear);
            }
            *y += row_h;
        };
        p.fill([x, y, inner, s], 0.0, ui.separator);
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
        // Who it is for: only where others may change tasks too.
        let shared = self.board.people_of(task.list).len() > 1;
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
                "isle-smartphone-symbolic",
                "Assigned to",
                &value,
                !names.is_empty(),
                Hit::AssignButton,
                None,
            );
        }
        p.fill([x, y, inner, s], 0.0, ui.separator);
        y += 10.0 * s;
        // Tags.
        let mut tx = x;
        for (i, tag) in task.tags.iter().enumerate() {
            let tw = p.measure(tag, &p.f.small) + 34.0 * s;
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
        if self.edit == Some(Edit::Tag) {
            let t = [tx, y, 140.0 * s, 24.0 * s];
            p.field(t, &self.text, "Tag", true);
            tx += 146.0 * s;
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
        // Notes.
        p.text("Notes", &p.f.head, x, y, ui.text, inner);
        y += 22.0 * s;
        let nr = [x - 6.0 * s, y, inner + 12.0 * s, 60.0 * s];
        if self.edit == Some(Edit::Note) {
            p.fill(nr, 4.0 * s, ui.control);
            p.stroke(nr, 4.0 * s, ui.accent);
            let used = p.wrapped(
                &format!("{}\u{258F}", self.text),
                &p.f.body,
                x,
                y + 6.0 * s,
                inner,
                ui.text,
            );
            let _ = used;
        } else {
            if p.lit(Hit::Note) {
                p.fill(nr, 4.0 * s, ui.nav_hover);
            }
            if task.note.is_empty() {
                p.text("Add a note", &p.f.body, x, y + 6.0 * s, ui.secondary, inner);
            } else {
                p.wrapped(&task.note, &p.f.body, x, y + 6.0 * s, inner, ui.text);
            }
        }
        p.hit(nr, Hit::Note);
        p.ring_if(Hit::Note, nr, 4.0 * s);
        y += 68.0 * s;
        // Subtasks: how many done, a bar, each with its circle, then a field.
        let done = task.subtasks.iter().filter(|s| s.done).count();
        p.text(
            &format!("{} {}/{}", tr("Subtasks"), done, task.subtasks.len()),
            &p.f.head,
            x,
            y,
            ui.text,
            inner,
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
                p.fill(r, 4.0 * s, ui.nav_hover);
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
            let tw = p.text_mid(
                &sub.title,
                &p.f.body,
                x + 26.0 * s,
                r,
                if sub.done { ui.secondary } else { ui.text },
                inner - 62.0 * s,
            );
            if sub.done {
                p.fill([x + 26.0 * s, y + 15.0 * s, tw, s], 0.0, ui.secondary);
            }
            p.hit(r, hit);
            p.ring_if(hit, r, 4.0 * s);
            if writable {
                p.remove_button(
                    [r[0] + r[2] - 30.0 * s, y + 3.0 * s, 26.0 * s, 24.0 * s],
                    Hit::SubRemove(i),
                );
            }
            y += 30.0 * s;
        }
        let sr = [x - 6.0 * s, y, inner + 12.0 * s, 30.0 * s];
        if self.edit == Some(Edit::Subtask) {
            p.field(sr, &self.text, "Subtask, then Enter", true);
        } else {
            if p.lit(Hit::SubAdd) {
                p.fill(sr, 4.0 * s, ui.nav_hover);
            }
            p.icon("isle-plus-symbolic", x, y + 7.0 * s, 16.0 * s, ui.accent);
            p.text_mid("Add subtask", &p.f.body, x + 26.0 * s, sr, ui.accent, inner);
        }
        p.hit(sr, Hit::SubAdd);
        p.ring_if(Hit::SubAdd, sr, 4.0 * s);
        y += 40.0 * s;
        // Files: each opens on a click; those who may change the task put and take them.
        p.text(
            &format!("{} {}", tr("Files"), task.attachments.len()),
            &p.f.head,
            x,
            y,
            ui.text,
            inner,
        );
        y += 24.0 * s;
        for (i, file) in task.attachments.iter().enumerate() {
            let r = [x - 6.0 * s, y, inner + 12.0 * s, 30.0 * s];
            let hit = Hit::FileOpen(i);
            if p.lit(hit) {
                p.fill(r, 4.0 * s, ui.nav_hover);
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
            p.ring_if(hit, r, 4.0 * s);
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
                p.fill(fr, 4.0 * s, ui.nav_hover);
            }
            p.icon("isle-plus-symbolic", x, y + 7.0 * s, 16.0 * s, ui.accent);
            p.text_mid("Add file", &p.f.body, x + 26.0 * s, fr, ui.accent, inner);
            p.hit(fr, Hit::FileAdd);
            p.ring_if(Hit::FileAdd, fr, 4.0 * s);
            y += 30.0 * s;
        }
        // Comments: where the space is shared.
        if shared {
            y += 14.0 * s;
            p.text("Comments", &p.f.head, x, y, ui.text, inner);
            y += 24.0 * s;
            let none = Vec::new();
            let comments = self.board.comments.get(&id).unwrap_or(&none);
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
                if self.edit == Some(Edit::Comment) {
                    p.field(cr, &self.text, "Comment, then Enter", true);
                } else {
                    if p.lit(Hit::CommentAdd) {
                        p.fill(cr, 4.0 * s, ui.nav_hover);
                    }
                    p.icon("isle-text", x, y + 8.0 * s, 16.0 * s, ui.accent);
                    p.text_mid(
                        "Write a comment",
                        &p.f.body,
                        x + 26.0 * s,
                        cr,
                        ui.accent,
                        inner,
                    );
                }
                p.hit(cr, Hit::CommentAdd);
                p.ring_if(Hit::CommentAdd, cr, 4.0 * s);
                y += 34.0 * s;
            }
        }
        // Done and delete at the end.
        y += 16.0 * s;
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
        y += 34.0 * s + 16.0 * s;
        p.unclip();
        self.most_panel
            .set((y + self.panel_scroll - panel[1] - panel[3]).max(0.0));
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
        let top = HEAD * s - 4.0 * s;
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
            let line = if self.board.prefs.suggestions {
                "Nothing to suggest right now."
            } else {
                "Suggestions are off in Settings."
            };
            p.wrapped(line, &p.f.body, x, y + 10.0 * s, inner, ui.secondary);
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
                inner - 120.0 * s,
            );
            let dw = p.measure(&due, &p.f.small);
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
        let width = tw + if undo { 100.0 } else { 32.0 } * s;
        let h = f64::from(self.size.1);
        let r = [
            left + (right - left - width) / 2.0,
            h - QUICK * s - 64.0 * s,
            width,
            38.0 * s,
        ];
        p.fill(r, 19.0 * s, ui.text);
        p.text_mid(
            &words,
            &p.f.body,
            r[0] + 16.0 * s,
            r,
            ui.background,
            tw + 2.0 * s,
        );
        if undo {
            let u = [r[0] + r[2] - 76.0 * s, r[1] + 4.0 * s, 68.0 * s, 30.0 * s];
            if p.lit(Hit::ToastUndo) {
                p.fill(u, 15.0 * s, paint::color(0.5, 0.5, 0.5, 0.25));
            }
            p.text_center("Undo", &p.f.head, u, ui.accent);
            p.hit(u, Hit::ToastUndo);
            p.ring_if(Hit::ToastUndo, u, 15.0 * s);
        }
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
                let morning = planner::tomorrow_morning(now, self.board.prefs.reminder_minute);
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
                ];
                if board {
                    items.push((tr("Move to the next column"), String::new(), false));
                    items.push((tr("Move to the previous column"), String::new(), false));
                }
                items.push((tr("Delete"), "Del".to_owned(), false));
                items
            }
            PopKind::ListMenu(id) => self
                .list_actions(*id)
                .into_iter()
                .map(|action| {
                    let words = match action {
                        ListAction::Rename => "Rename list",
                        ListAction::ClearDone => "Clear completed",
                        ListAction::Delete => "Delete list\u{2026}",
                    };
                    (tr(words), String::new(), false)
                })
                .collect(),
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
            PopKind::Filter => {
                let mut items = vec![
                    (
                        tr("Everything"),
                        String::new(),
                        self.filter == Filter::Everything,
                    ),
                    (tr("Not done"), String::new(), self.filter == Filter::Open),
                    (tr("Overdue"), String::new(), self.filter == Filter::Overdue),
                    (tr("No date"), String::new(), self.filter == Filter::NoDate),
                ];
                for tag in self.board.tags() {
                    let on = self.filter == Filter::Tag(tag.clone());
                    items.push((format!("# {tag}"), String::new(), on));
                }
                items
            }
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
            PopKind::Assign => Some("Assigned to"),
            PopKind::Row(_) | PopKind::ListMenu(_) => None,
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
        let box_ = [x, y, width, height];
        p.fill(
            [x + 2.0 * s, y + 4.0 * s, width, height],
            RADIUS * s,
            color(0.0, 0.0, 0.0, 0.18),
        );
        p.fill(box_, RADIUS * s, ui.background);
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
        for (i, (name, detail, on)) in items.iter().enumerate() {
            let r = [x + 4.0 * s, iy, width - 8.0 * s, item_h];
            let hit = Hit::Pop(i);
            if p.lit(hit) {
                p.fill(r, 4.0 * s, ui.nav_hover);
            }
            if *on {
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
            p.ring_if(hit, r, 4.0 * s);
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
        p.fill(r, 8.0 * s, p.ui.background);
        p.fill(r, 8.0 * s, p.ui.card);
        p.stroke(r, 8.0 * s, p.ui.stroke);
        p.hit(r, Hit::Scrim.not_scrim());
        r
    }

    fn draw_picker(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let Some(pick) = self.picker else {
            return;
        };
        let r = self.modal(p, 400.0 * s, 300.0 * s, false);
        let x = r[0] + 20.0 * s;
        let inner = r[2] - 40.0 * s;
        let mut y = r[1] + 18.0 * s;
        p.text(
            if pick.remind { "Remind me" } else { "Due" },
            &p.f.title,
            x,
            y,
            ui.text,
            inner,
        );
        y += 40.0 * s;
        let stepper = |y: f64, label: &str, value: &str, minus: Hit, plus: Hit| {
            p.text(label, &p.f.small, x, y + 8.0 * s, ui.secondary, 80.0 * s);
            p.button_icon(
                [x + 84.0 * s, y, 36.0 * s, 32.0 * s],
                "isle-chevron-left-symbolic",
                minus,
            );
            let v = [x + 124.0 * s, y, inner - 168.0 * s, 32.0 * s];
            p.fill(v, 4.0 * s, ui.control);
            p.text_center(value, &p.f.body, v, ui.text);
            p.button_icon(
                [x + inner - 40.0 * s, y, 36.0 * s, 32.0 * s],
                "isle-chevron-right-symbolic",
                plus,
            );
        };
        stepper(
            y,
            &tr("Date"),
            &planner::long_date(pick.day, p.lang),
            Hit::PickDay(-1),
            Hit::PickDay(1),
        );
        y += 42.0 * s;
        let time = pick
            .minute
            .map(|m| planner::time_words(m, p.twelve))
            .unwrap_or_else(|| tr("All day"));
        stepper(
            y,
            &tr("Time"),
            &time,
            Hit::PickMinute(-15),
            Hit::PickMinute(15),
        );
        y += 42.0 * s;
        if !pick.remind {
            let label = if pick.minute.is_some() {
                "Make it all day"
            } else {
                "Set a time"
            };
            let bw = p.measure(&tr(label), &p.f.small) + 24.0 * s;
            p.pill_button(
                [x + 124.0 * s, y, bw, 28.0 * s],
                "",
                label,
                Hit::PickAllDay,
                false,
            );
            y += 36.0 * s;
        }
        // Exactly when, before it is saved.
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
        y += 4.0 * s;
        p.wrapped(&words, &p.f.head, x, y, inner, ui.accent);
        let foot = r[1] + r[3] - 50.0 * s;
        let bw = 110.0 * s;
        p.pill_button(
            [x + inner - 2.0 * bw - 8.0 * s, foot, bw, 34.0 * s],
            "",
            "Cancel",
            Hit::PickCancel,
            false,
        );
        p.pill_button(
            [x + inner - bw, foot, bw, 34.0 * s],
            "",
            "Save",
            Hit::PickSave,
            true,
        );
    }

    fn draw_dialog(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let Some(dialog) = self.dialog else {
            return;
        };
        let (title, line, yes): (String, String, &str) = match dialog {
            Dialog::DeleteList(id) => {
                let name = self
                    .board
                    .list(id)
                    .map(|l| l.name.clone())
                    .unwrap_or_default();
                let n = self.board.tasks_of(id);
                let tasks = match n {
                    0 => tr("It has no tasks."),
                    1 => tr("Its 1 task goes with it."),
                    n => format!("{} {n}", tr("Tasks that go with it:")),
                };
                (
                    tr("Delete this list?"),
                    format!(
                        "\u{201C}{name}\u{201D} \u{2014} {} {tasks} {}",
                        tr("for everyone in its space."),
                        tr("This can't be undone.")
                    ),
                    "Delete",
                )
            }
            Dialog::CreateView => (
                tr("Create a view"),
                tr("A view gathers tasks from every list. Pick how it is organized."),
                "Create",
            ),
            Dialog::NewTask(due) => (
                tr("New task"),
                format!(
                    "{} {}",
                    tr("Due"),
                    planner::due_words(due, p.now.day, p.lang, p.twelve)
                ),
                "Add",
            ),
        };
        let height = match dialog {
            Dialog::CreateView => 330.0,
            Dialog::NewTask(_) => 230.0,
            _ => 190.0,
        } * s;
        let r = self.modal(p, 440.0 * s, height, false);
        let x = r[0] + 22.0 * s;
        let inner = r[2] - 44.0 * s;
        let mut y = r[1] + 20.0 * s;
        p.text(&title, &p.f.title, x, y, ui.text, inner);
        y += 36.0 * s;
        y += p.wrapped(&line, &p.f.body, x, y, inner, ui.secondary) + 12.0 * s;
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
                if let Some((Edit::Dialog, words)) = self.error {
                    p.text(words, &p.f.small, x, y + 40.0 * s, ui.accent_error(), inner);
                }
                let list = self
                    .board
                    .first_list()
                    .and_then(|l| self.board.list(l))
                    .map(|l| tr(&l.name))
                    .unwrap_or_default();
                p.text(
                    &format!("{} {}", tr("Goes to"), list),
                    &p.f.small,
                    x,
                    y + 58.0 * s,
                    ui.secondary,
                    inner,
                );
            }
            _ => {}
        }
        let foot = r[1] + r[3] - 52.0 * s;
        let bw = 110.0 * s;
        p.pill_button(
            [x + inner - 2.0 * bw - 8.0 * s, foot, bw, 34.0 * s],
            "",
            "Cancel",
            Hit::DialogNo,
            false,
        );
        p.pill_button(
            [x + inner - bw, foot, bw, 34.0 * s],
            "",
            yes,
            Hit::DialogYes,
            true,
        );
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
            let f = [x, foot, inner - 86.0 * s, 36.0 * s];
            p.field(
                f,
                &self.text,
                "Write to Hub chat",
                self.edit == Some(Edit::HubChat),
            );
            p.hit(f, Hit::HubChatField);
            p.pill_button(
                [x + inner - 80.0 * s, foot, 80.0 * s, 36.0 * s],
                "",
                "Send",
                Hit::HubChatSend,
                true,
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
        let rows = found.len().clamp(1, 8) as f64;
        let r = self.modal(p, 560.0 * s, 120.0 * s + rows * 48.0 * s, true);
        let x = r[0] + 16.0 * s;
        let inner = r[2] - 32.0 * s;
        let f = [x, r[1] + 16.0 * s, inner, 38.0 * s];
        p.field(
            f,
            &self.text,
            "Search tasks, notes, subtasks and tags",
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
        if found.is_empty() {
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
        for task in found.into_iter().take(8) {
            let row = [x - 6.0 * s, y, inner + 12.0 * s, 44.0 * s];
            let hit = Hit::Found(task.id);
            if p.lit(hit) {
                p.fill(row, 4.0 * s, ui.nav_hover);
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
            p.ring_if(hit, row, 4.0 * s);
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
        p.fill(
            [r[0] + 2.0 * s, r[1] + 4.0 * s, r[2], r[3]],
            RADIUS * s,
            color(0.0, 0.0, 0.0, 0.18),
        );
        p.fill(r, RADIUS * s, ui.background);
        p.fill(r, RADIUS * s, ui.card);
        p.stroke(r, RADIUS * s, ui.stroke);
        p.hit(r, Hit::Scrim.not_scrim());
        let x = r[0] + 16.0 * s;
        let inner = r[2] - 32.0 * s;
        let mut y = r[1] + 14.0 * s;
        p.text("Notifications", &p.f.head, x, y, ui.text, inner - 90.0 * s);
        if !self.board.feed.is_empty() {
            let c = [x + inner - 80.0 * s, y - 6.0 * s, 80.0 * s, 28.0 * s];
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
                p.fill(row, 4.0 * s, ui.nav_hover);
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
            p.ring_if(hit, row, 4.0 * s);
            y += 52.0 * s;
        }
    }

    fn draw_settings(&self, p: &Painter) {
        let s = p.s;
        let ui = p.ui;
        let prefs = &self.board.prefs;
        let r = self.modal(p, 560.0 * s, 560.0 * s, false);
        let x = r[0] + 22.0 * s;
        let inner = r[2] - 44.0 * s;
        let mut y = r[1] + 18.0 * s;
        p.text(
            "Tasks settings",
            &p.f.title,
            x,
            y,
            ui.text,
            inner - 50.0 * s,
        );
        p.button_icon(
            [r[0] + r[2] - 50.0 * s, y - 2.0 * s, 34.0 * s, 32.0 * s],
            "isle-close-symbolic",
            Hit::Close,
        );
        y += 40.0 * s;
        let rows: [(&str, Vec<&str>, usize); 6] = [
            (
                "Theme",
                vec!["As Windows", "Light", "Dark"],
                match prefs.theme {
                    Theme::Auto => 0,
                    Theme::Light => 1,
                    Theme::Dark => 2,
                },
            ),
            (
                "Week starts on",
                vec!["Sunday", "Monday"],
                prefs.week_start as usize,
            ),
            (
                "Opens on",
                vec!["My day", "Next 7 days", "All tasks"],
                match prefs.start_view {
                    View::Next7 => 1,
                    View::All => 2,
                    _ => 0,
                },
            ),
            (
                "Tomorrow morning is",
                vec!["8:00", "9:00", "10:00"],
                (prefs.reminder_minute / 60).saturating_sub(8).min(2) as usize,
            ),
            (
                "My day suggestions",
                vec!["On", "Off"],
                usize::from(!prefs.suggestions),
            ),
            (
                "Completed tasks",
                vec!["Show", "Hide"],
                usize::from(!prefs.show_done),
            ),
        ];
        for (row, (name, options, on)) in rows.iter().enumerate() {
            p.text(name, &p.f.body, x, y + 7.0 * s, ui.text, inner * 0.4);
            let mut ox = x + inner * 0.42;
            let each = (inner * 0.58) / options.len() as f64;
            let seg = [ox, y, inner * 0.58, 32.0 * s];
            p.fill(seg, 4.0 * s, ui.control);
            for (i, option) in options.iter().enumerate() {
                let o = [ox + 2.0 * s, y + 2.0 * s, each - 4.0 * s, 28.0 * s];
                let hit = Hit::Pref(row as u8, i as u8);
                if i == *on {
                    p.fill(o, 3.0 * s, ui.accent);
                    p.text_center(option, &p.f.small, o, ui.on_accent);
                } else {
                    if p.lit(hit) {
                        p.fill(o, 3.0 * s, ui.nav_hover);
                    }
                    p.text_center(option, &p.f.small, o, ui.text);
                }
                p.hit(o, hit);
                p.ring_if(hit, o, 3.0 * s);
                ox += each;
            }
            y += 42.0 * s;
        }
        y += 4.0 * s;
        p.text("Calendar and reminders", &p.f.head, x, y, ui.text, inner);
        y += 22.0 * s;
        y += p.wrapped(
            "Tasks with a due date show in Calendar. Ondaero's own calendar and its accounts stay in Settings \u{2192} Calendar.",
            &p.f.small, x, y, inner, ui.secondary,
        ) + 6.0 * s;
        y += p.wrapped(
            "Reminders here are a preview: they are saved in this window and are not delivered as notifications.",
            &p.f.small, x, y, inner, ui.secondary,
        ) + 10.0 * s;
        p.text("Keys", &p.f.head, x, y, ui.text, inner);
        y += 22.0 * s;
        p.wrapped(
            "1 My day \u{2022} 2 Next 7 days \u{2022} 3 All tasks \u{2022} 4 Calendar \u{2022} N new task \u{2022} Ctrl+F search \u{2022} \u{2191}\u{2193} move \u{2022} Enter open \u{2022} Space done \u{2022} Ctrl+\u{2190}\u{2192} move a card \u{2022} Del delete \u{2022} Ctrl+Z undo \u{2022} Esc close",
            &p.f.small, x, y, inner, ui.secondary,
        );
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

    /// The pointer moved; whether to draw again.
    pub fn pointer(&mut self, x: i32, y: i32, held: bool) -> bool {
        let (x, y) = (f64::from(x), f64::from(y));
        self.pointer = (x, y);
        if held
            && self.dragging.is_none()
            && let Some(Hit::Row(id)) = self.pressed
            && self.board_shown().is_some()
            && self.look(self.board_shown().unwrap_or(0)) == BoardLook::Columns
            && ((x - self.press_at.0).powi(2) + (y - self.press_at.1).powi(2)).sqrt()
                > 6.0 * self.scale()
        {
            self.dragging = Some(id);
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
        self.pressed = self.hit_at(x, y);
        self.press_at = (x, y);
        self.ringed = false;
    }

    /// The button let go: what was pressed and let go on, done.
    pub fn release(&mut self, x: i32, y: i32) {
        let (x, y) = (f64::from(x), f64::from(y));
        if let Some(id) = self.dragging.take() {
            let column = self
                .targets
                .borrow()
                .iter()
                .rev()
                .find_map(|(r, h)| match h {
                    Hit::Column(i) if *i != usize::MAX && inside(*r, x, y) => Some(*i),
                    _ => None,
                });
            if let Some(column) = column
                && let Some(task) = self.board.task_mut(id)
                && task.column != column
            {
                task.column = column;
                let name = self
                    .board
                    .task(id)
                    .and_then(|t| self.board.list(t.list))
                    .and_then(|l| l.columns.get(column).cloned())
                    .unwrap_or_default();
                self.toast = Some(format!("{} \u{2192} {}", tr("Moved"), tr(&name)));
            }
            self.pressed = None;
            return;
        }
        let hit = self.hit_at(x, y);
        if hit.is_some() && hit == self.pressed.take() {
            let hit = hit.unwrap_or(Hit::Scrim);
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
            Hit::Nav(View::List(id)) if !self.list_actions(id).is_empty() => {
                self.open_pop(
                    PopKind::ListMenu(id),
                    [x, y, 0.0, 0.0],
                    Some(Hit::Nav(View::List(id))),
                );
                true
            }
            _ => false,
        }
    }

    pub fn wheel(&mut self, delta: i32, sideways: bool) -> bool {
        let step = f64::from(delta) / 120.0 * 48.0 * self.scale();
        if self.over == Some(Over::HubChat) {
            let before = self.hub_chat_scroll;
            self.hub_chat_scroll = (before - step).clamp(0.0, self.hub_chat_limit.get());
            return before != self.hub_chat_scroll;
        }
        if self.over.is_some() {
            return false;
        }
        if self.pointer.0 < self.menu_width() {
            let before = self.menu_scroll;
            self.menu_scroll = (self.menu_scroll - step).clamp(0.0, self.most_menu.get());
            return before != self.menu_scroll;
        }
        let _ = sideways;
        if let Side::Task(_) = self.side
            && self.pointer.0 >= f64::from(self.size.0) - PANEL * self.scale()
        {
            let before = self.panel_scroll;
            self.panel_scroll = (self.panel_scroll - step).clamp(0.0, self.most_panel.get());
            return before != self.panel_scroll;
        }
        let before = self.scroll;
        self.scroll = (self.scroll - step).clamp(0.0, self.most_scroll.get());
        before != self.scroll
    }

    fn go(&mut self, view: View) {
        self.finish_edit(true);
        self.view = view;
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
        self.side = Side::Task(id);
        self.opened_from = from;
    }

    /// The right closed; the focus back where the task was opened from.
    fn close_side(&mut self, keyboard: bool) {
        self.finish_edit(true);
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
        self.picker = None;
        self.dialog = None;
        if matches!(self.edit, Some(Edit::Search | Edit::Dialog | Edit::HubChat)) {
            self.edit = None;
            self.text.clear();
        }
        self.error = None;
        self.focus = match was {
            Some(Over::Pop) => from,
            Some(Over::Picker) => Some(if remind {
                Hit::RemindButton
            } else {
                Hit::DueButton
            }),
            Some(Over::Search) => Some(Hit::Search),
            Some(Over::HubChat) => Some(Hit::HubChat),
            Some(Over::Feed) => Some(Hit::Bell),
            Some(Over::Settings) => Some(Hit::Gear),
            _ => self.focus,
        };
        self.ringed = keyboard;
    }

    fn rect_of(&self, hit: Hit) -> [f64; 4] {
        self.targets
            .borrow()
            .iter()
            .rev()
            .find(|(_, h)| *h == hit)
            .map(|(r, _)| *r)
            .unwrap_or([self.pointer.0, self.pointer.1, 0.0, 0.0])
    }

    fn start_edit(&mut self, edit: Edit, text: String) {
        self.finish_edit(true);
        self.edit = Some(edit);
        self.text = text;
        self.error = None;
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
        match edit {
            Edit::Title => {
                if let (Some(id), false) = (task, text.trim().is_empty())
                    && let Some(t) = self.board.task_mut(id)
                {
                    t.title = text.trim().to_owned();
                }
            }
            Edit::Note => {
                if let Some(t) = task.and_then(|id| self.board.task_mut(id)) {
                    t.note = text.trim_end().to_owned();
                }
            }
            Edit::Comment => {
                // Left with words typed: they are sent, as Enter would.
                if let Some(id) = task {
                    self.text = text;
                    self.post_comment(id);
                    self.text.clear();
                }
            }
            _ => {}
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
                Some("invite_email") => {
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
                    "invites_list" => {
                        self.team_invites = message["result"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|invite| {
                                Some((
                                    invite["id"].as_str()?.to_owned(),
                                    format!(
                                        "{}: {}",
                                        super::ru::tr("Accept invitation"),
                                        invite["space_name"].as_str()?
                                    ),
                                ))
                            })
                            .collect();
                        if self.team_invites.is_empty() {
                            Some("No pending workspace invitations.")
                        } else {
                            None
                        }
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
                        Some("Workspace invitation accepted.")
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
        match edit {
            Edit::Quick => {
                let (list, my_day) = match self.view {
                    View::List(id) => (id, false),
                    View::MyDay => (self.board.first_list().unwrap_or(0), true),
                    _ => (self.board.first_list().unwrap_or(0), false),
                };
                match self.board.add(&self.text, list, 0, None, my_day) {
                    Some(id) => {
                        self.text.clear();
                        self.error = None;
                        let name = self
                            .board
                            .list(list)
                            .map(|l| tr(&l.name))
                            .unwrap_or_default();
                        self.toast = Some(format!("{} {name}", tr("Added to")));
                        let _ = id;
                    }
                    None => self.error = Some((Edit::Quick, need_title)),
                }
            }
            Edit::QuickDay(number) => {
                let day = Day::from_number(number);
                match self.board.add(
                    &self.text,
                    self.board.first_list().unwrap_or(0),
                    0,
                    Some(Due { day, minute: None }),
                    false,
                ) {
                    Some(_) => {
                        self.text.clear();
                        self.error = None;
                    }
                    None => self.error = Some((edit, need_title)),
                }
            }
            Edit::QuickColumn(column) => {
                if let Some(list) = self.board_shown()
                    && self
                        .board
                        .add(&self.text, list, column, None, false)
                        .is_some()
                {
                    self.text.clear();
                }
            }
            Edit::Column => {
                if let Some(list) = self.board_shown()
                    && self.board.add_column(list, &self.text)
                {
                    self.edit = None;
                    self.text.clear();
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
                if !self.board.email_invites {
                    self.error = Some((edit, "Email invites are not available on this hub"));
                } else if !email_looks_valid(&address) {
                    self.error = Some((edit, "Enter your teammate's email address"));
                } else if let Some(space) = space
                    && self.board.role(&space) == "owner"
                    && self.request_team(
                        "invite_email",
                        serde_json::json!({"space_id":space,"email":address,"role":"editor"}),
                    )
                {
                    self.edit = None;
                    self.text.clear();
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
            Edit::RenameList(id) => {
                let name = self.text.trim().to_owned();
                if name.is_empty() {
                    self.error = Some((edit, "Type a name first"));
                } else {
                    if let Some(list) = self.board.lists.iter_mut().find(|l| l.id == id) {
                        list.name = name;
                    }
                    self.edit = None;
                    self.text.clear();
                    self.focus = Some(Hit::Nav(View::List(id)));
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
            Edit::Subtask => {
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
                if let Some(first) = self.board.search(&self.text).first().map(|t| t.id) {
                    self.found(first);
                }
            }
            Edit::Dialog => self.dialog_yes(),
            Edit::Comment => {
                if let Some(id) = task {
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
            Dialog::DeleteList(id) => {
                let name = self
                    .board
                    .list(id)
                    .map(|l| l.name.clone())
                    .unwrap_or_default();
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_millis() as i64);
                let deleted = self.board.delete_list(id, now_ms);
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
                    1 => self.set_remind(planner::tomorrow_morning(
                        now,
                        self.board.prefs.reminder_minute,
                    )),
                    2 => {
                        let at = task
                            .as_ref()
                            .and_then(|t| t.remind.map(|r| r.at))
                            .unwrap_or(planner::tomorrow_morning(
                                now,
                                self.board.prefs.reminder_minute,
                            ));
                        self.picker = Some(Picker {
                            remind: true,
                            day: at.day,
                            minute: Some(at.minute),
                        });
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
                        self.picker = Some(Picker {
                            remind: false,
                            day: due.day,
                            minute: due.minute,
                        });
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
                self.filter = match index {
                    0 => Filter::Everything,
                    1 => Filter::Open,
                    2 => Filter::Overdue,
                    3 => Filter::NoDate,
                    n => self
                        .board
                        .tags()
                        .get(n - 4)
                        .cloned()
                        .map(Filter::Tag)
                        .unwrap_or_default(),
                };
                self.scroll = 0.0;
            }
            PopKind::Row(id) => self.quick_action(id, index),
            PopKind::ListMenu(id) => match self.list_actions(id).get(index) {
                Some(ListAction::Rename) => {
                    let name = self
                        .board
                        .list(id)
                        .map(|l| l.name.clone())
                        .unwrap_or_default();
                    self.start_edit(Edit::RenameList(id), name);
                }
                Some(ListAction::ClearDone) => self.clear_done(View::List(id)),
                Some(ListAction::Delete) => {
                    self.dialog = Some(Dialog::DeleteList(id));
                    self.over = Some(Over::Dialog);
                    self.focus = Some(Hit::DialogNo);
                }
                None => {}
            },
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
            (6, true) => {
                self.board.shift(id, true);
            }
            (7, true) => {
                self.board.shift(id, false);
            }
            _ => self.delete_tasks(&[id], "Task deleted"),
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
            Hit::CreateView => {
                self.dialog = Some(Dialog::CreateView);
                self.dialog_pick = 0;
                self.over = Some(Over::Dialog);
                self.focus = Some(Hit::DialogPick(0));
            }
            Hit::ListsHead => self.lists_open = !self.lists_open,
            Hit::SpaceHead => self.space_open = !self.space_open,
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
                if self.board.teams() && self.board.email_invites && self.team_request.is_none() {
                    if self.collapsed && !self.narrow() {
                        self.collapsed = false;
                    }
                    if self.narrow() {
                        self.menu_over = true;
                    }
                    self.start_edit(Edit::InviteEmail(anchor), String::new());
                }
            }
            Hit::RefreshInvites => {
                self.request_team("invites_list", serde_json::json!({}));
            }
            Hit::AcceptInvite(index) => {
                if let Some((id, _)) = self.team_invites.get(index) {
                    self.request_team("invite_accept", serde_json::json!({"invite_id":id}));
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
                if self.collapsed && !self.narrow() {
                    self.collapsed = false;
                }
                if self.narrow() {
                    self.menu_over = true;
                }
                self.start_edit(Edit::NewTeamList(anchor), String::new());
            }
            Hit::NewList => {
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
            Hit::Bell => {
                self.over = Some(Over::Feed);
                self.focus = Some(Hit::FeedClear);
            }
            Hit::AppSettings => self.wants_settings = true,
            Hit::Gear => {
                self.over = Some(Over::Settings);
                self.focus = Some(Hit::Close);
            }
            Hit::Quick => self.start_edit(Edit::Quick, String::new()),
            Hit::QuickDay(n) => self.start_edit(Edit::QuickDay(n), String::new()),
            Hit::QuickColumn(i) => self.start_edit(Edit::QuickColumn(i), String::new()),
            Hit::AddColumn => self.start_edit(Edit::Column, String::new()),

            Hit::Column(_) => {}
            Hit::Check(id) => {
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
                if self.side == Side::Task(id) && !keyboard {
                    return;
                }
                self.open_task(id, Some(hit));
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
            Hit::Look(look) => {
                if let Some(list) = self.board_shown() {
                    self.looks.retain(|(id, _)| *id != list);
                    self.looks.push((list, look));
                    self.scroll = 0.0;
                    if look == BoardLook::Calendar {
                        self.cal_start = self.period_start(today);
                    }
                }
            }
            Hit::FilterButton => {
                let under = self.rect_of(hit);
                self.open_pop(PopKind::Filter, under, Some(hit));
            }
            Hit::ClearDone => self.clear_done(self.view),
            Hit::CalToday => self.cal_start = self.period_start(today),
            Hit::CalStep(forward) => {
                let step = i64::from(self.period);
                self.cal_start = self.cal_start.add(if forward { step } else { -step });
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
            Hit::Close => {
                if self.over == Some(Over::Settings) {
                    self.close_over(keyboard);
                } else {
                    self.close_side(keyboard);
                }
            }
            Hit::Title => {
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
            Hit::CommentAdd => self.start_edit(Edit::Comment, String::new()),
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
            Hit::SubCheck(i) => {
                if let Side::Task(id) = self.side
                    && let Some(sub) = self.board.task_mut(id).and_then(|t| t.subtasks.get_mut(i))
                {
                    sub.done = !sub.done;
                }
            }
            Hit::SubAdd => self.start_edit(Edit::Subtask, String::new()),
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
            Hit::PickDay(step) => {
                if let Some(pick) = &mut self.picker {
                    pick.day = pick.day.add(i64::from(step));
                }
            }
            Hit::PickMinute(step) => {
                if let Some(pick) = &mut self.picker {
                    let m = pick.minute.unwrap_or(self.board.prefs.reminder_minute) as i32 + step;
                    pick.minute = Some(m.rem_euclid(24 * 60) as u32);
                }
            }
            Hit::PickAllDay => {
                if let Some(pick) = &mut self.picker {
                    pick.minute = if pick.minute.is_some() {
                        None
                    } else {
                        Some(self.board.prefs.reminder_minute)
                    };
                }
            }
            Hit::PickSave => {
                if let Some(pick) = self.picker {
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
            Hit::SearchField => self.edit = Some(Edit::Search),
            Hit::Found(id) => self.found(id),
            Hit::Pref(row, option) => {
                let prefs = &mut self.board.prefs;
                match row {
                    0 => {
                        prefs.theme =
                            [Theme::Auto, Theme::Light, Theme::Dark][usize::from(option).min(2)];
                        self.theme();
                    }
                    1 => {
                        prefs.week_start = u32::from(option);
                        self.cal_start = self.period_start(today);
                    }
                    2 => {
                        prefs.start_view =
                            [View::MyDay, View::Next7, View::All][usize::from(option).min(2)]
                    }
                    3 => prefs.reminder_minute = (8 + u32::from(option)) * 60,
                    4 => prefs.suggestions = option == 0,
                    _ => prefs.show_done = option == 0,
                }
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

    pub fn typed(&mut self, c: char) {
        if c == '\u{8}' {
            self.text.pop();
        } else if c == '\u{16}' {
            if let Some(words) = super::field::clipboard(self.hwnd) {
                self.text.push_str(words.lines().next().unwrap_or(""));
            }
        } else if !c.is_control() && self.text.chars().count() < 200 {
            self.text.push(c);
        } else {
            return;
        }
        self.error = None;
        if self.edit == Some(Edit::Search) {
            self.focus = Some(Hit::SearchField);
        }
    }

    /// A key; whether it was Tasks' to take.
    pub fn key(&mut self, key: u16, shift: bool, control: bool) -> bool {
        let today = now().day;
        let _ = today;
        if key == VK_ESCAPE.0 {
            self.ringed = true;
            if self.dragging.take().is_some() {
            } else if self.over.is_some() {
                self.close_over(true);
            } else if let Some(edit) = self.edit {
                self.finish_edit(matches!(edit, Edit::Note));
                self.focus = Some(match edit {
                    Edit::Title => Hit::Title,
                    Edit::Note => Hit::Note,
                    Edit::NewList => Hit::NewList,
                    Edit::RenameList(id) => Hit::Nav(View::List(id)),
                    Edit::NewTeamList(anchor) => Hit::NewTeamList(anchor),
                    Edit::NewWorkspace => Hit::NewWorkspace,
                    Edit::InviteEmail(anchor) => Hit::InviteEmail(anchor),
                    Edit::ClaimEmailInvite => Hit::ClaimEmailInvite,
                    Edit::Subtask => Hit::SubAdd,
                    Edit::Tag => Hit::TagAdd,
                    Edit::QuickDay(n) => Hit::QuickDay(n),
                    Edit::QuickColumn(i) => Hit::QuickColumn(i),
                    Edit::Column => Hit::AddColumn,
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
        if control && key == VK_F.0 {
            self.activate(Hit::Search, true);
            return true;
        }
        if self.edit.is_some() {
            if key == VK_RETURN.0 {
                if self.edit == Some(Edit::Note) && shift {
                    self.text.push('\n');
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
                if k == VK_SPACE.0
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
            k if (k == VK_LEFT.0 || k == VK_RIGHT.0) && control => {
                if let Some(Hit::Row(id)) = self.focus
                    && self.board_shown().is_some()
                {
                    self.board.shift(id, k == VK_RIGHT.0);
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
                Some(hit @ (Hit::Row(_) | Hit::Nav(View::List(_)))) => {
                    let r = self.rect_of(hit);
                    self.context_on(hit, r[0] + 24.0 * self.scale(), r[1] + r[3]);
                    true
                }
                _ => false,
            },
            k if self.over.is_none() && !control => {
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

fn filter_name(filter: &Filter) -> String {
    match filter {
        Filter::Everything => tr("Filter"),
        Filter::Open => tr("Not done"),
        Filter::Overdue => tr("Overdue"),
        Filter::NoDate => tr("No date"),
        Filter::Tag(tag) => format!("# {tag}"),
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
}

impl Painter<'_> {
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

    fn lit(&self, hit: Hit) -> bool {
        self.hover == Some(hit)
    }

    fn hit(&self, r: [f64; 4], hit: Hit) {
        let r = match self.clip.get() {
            Some(c) => {
                let (l, t) = (r[0].max(c[0]), r[1].max(c[1]));
                let (rr, b) = (
                    (r[0] + r[2]).min(c[0] + c[2]),
                    (r[1] + r[3]).min(c[1] + c[3]),
                );
                if rr <= l || b <= t {
                    return;
                }
                [l, t, rr - l, b - t]
            }
            None => r,
        };
        self.targets.borrow_mut().push((r, hit));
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

    fn button_icon(&self, r: [f64; 4], icon: &'static str, hit: Hit) {
        if self.lit(hit) {
            self.fill(r, 4.0 * self.s, self.ui.nav_hover);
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
        self.ring_if(hit, r, 4.0 * self.s);
    }

    /// A remove control (a subtask, a file, a comment): a bin, red under the pointer.
    fn remove_button(&self, r: [f64; 4], hit: Hit) {
        let s = self.s;
        let lit = self.lit(hit) || self.focus == Some(hit);
        if lit {
            self.fill(r, 4.0 * s, self.ui.accent_error_soft());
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
        self.ring_if(hit, r, 4.0 * s);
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
    fn pill_button(&self, r: [f64; 4], icon: &'static str, label: &str, hit: Hit, on: bool) {
        let s = self.s;
        let ui = self.ui;
        self.fill(r, 4.0 * s, if on { ui.accent } else { ui.control });
        if self.lit(hit) {
            self.fill(r, 4.0 * s, ui.card_hover);
        }
        self.stroke(r, 4.0 * s, ui.stroke);
        let ink = if on { ui.on_accent } else { ui.text };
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
                if on { ui.on_accent } else { ui.accent },
            );
            x += iw + gap;
        }
        if !label.is_empty() {
            self.text_mid(&label, &self.f.body, x, r, ink, r[0] + r[2] - x - 6.0 * s);
        }
        self.hit(r, hit);
        self.ring_if(hit, r, 4.0 * s);
    }

    /// A text field: its words and a caret while typed in, else its hint.
    fn field(&self, r: [f64; 4], text: &str, hint: &str, active: bool) {
        let s = self.s;
        let ui = self.ui;
        self.fill(r, RADIUS * s, ui.control);
        self.stroke(r, RADIUS * s, if active { ui.accent } else { ui.stroke });
        if active {
            self.fill(
                [r[0], r[1] + r[3] - 2.0 * s, r[2], 2.0 * s],
                1.0 * s,
                ui.accent,
            );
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
        } else {
            // The end of what is typed stays in view.
            let most = r[2] - 24.0 * s;
            let wide = Text::new(self.g, text, &self.f.body, 0.0).map_or(0.0, |t| t.width);
            if let Ok(t) = Text::new(self.g, text, &self.f.body, 0.0) {
                let shift = (wide - most).max(0.0);
                self.clip_inner([r[0] + 6.0 * s, r[1], r[2] - 12.0 * s, r[3]], || {
                    let _ = t.draw(self.c, x - shift, r[1] + (r[3] - t.height) / 2.0, ui.text);
                });
                if active {
                    let cx = x - shift + wide + 1.0 * s;
                    self.fill([cx, r[1] + 8.0 * s, 1.5 * s, r[3] - 16.0 * s], 0.0, ui.text);
                }
            }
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

/// Where the Tasks window first opens: the middle of the display the pointer is on.
pub fn first_place() -> (i32, i32, i32, i32) {
    let (x, y, w, h) = super::settings_window::first_place();
    let scale = (f64::from(w) / super::settings_window::SIZE.0).max(1.0);
    let (width, height) = ((SIZE.0 * scale) as i32, (SIZE.1 * scale) as i32);
    (
        (x + w / 2 - width / 2).max(0),
        (y + h / 2 - height / 2).max(0),
        width,
        height,
    )
}
