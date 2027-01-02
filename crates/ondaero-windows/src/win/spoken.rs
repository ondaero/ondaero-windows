// SPDX-License-Identifier: GPL-3.0-or-later

//! Ondaero's window for those who don't see it: Narrator, NVDA and the rest ask a window what is in it (UI Automation),
//! and this one draws itself, so it is told here.
//!
//! While someone asks, each drawing of the window notes the words it puts down (`words`) and what can be pressed
//! (`mark`); from the two comes a plain list of elements (`compose`), handed over with `tell`. The answers are given
//! from that list on any thread, never from the app itself, which may be busy; what is pressed by a screen reader
//! comes to the window as a message (`MESSAGE`, then `asked`).

// Windows' own names for these, matched on.
#![allow(non_upper_case_globals)]

use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, SAFEARRAY};
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, PostMessageW, WM_APP};
use windows::core::{BOOL, BSTR, Error, IUnknown, IUnknownImpl, PCWSTR, Result, implement};

/// A screen reader asked for something, or for the window itself for the first time.
pub const MESSAGE: u32 = WM_APP + 73;

/// An element's own number, the same each time it is drawn.
pub type Id = [i32; 2];

/// What an element is, and how it stands.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Button,
    Link,
    /// Ticked or not.
    Check(bool),
    /// One of several: the one chosen, or not.
    Pick(bool),
    /// A field and what is in it; whether it can be written in from here.
    Field(String, bool),
    /// From 0 to 100.
    Slider(u8),
    Words,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub id: Id,
    pub name: String,
    pub help: String,
    pub kind: Kind,
    /// Left, top, width and height in the window, in pixels.
    pub rect: [f64; 4],
    pub enabled: bool,
}

/// Something that can be pressed, before it has its name: the words on it, unless `name` says another.
#[derive(Debug, Clone)]
pub struct Target {
    pub id: Id,
    pub name: Option<String>,
    /// Said before the words on it: what a value is of.
    pub label: Option<String>,
    /// Its name while no words show on it.
    pub spare: Option<String>,
    pub help: String,
    pub kind: Kind,
    pub rect: [f64; 4],
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Press(Id),
    Focus(Id),
    Write(Id, String),
}

/// The number of `what`.
pub fn id(what: impl std::fmt::Debug) -> Id {
    let mut hasher = DefaultHasher::new();
    format!("{what:?}").hash(&mut hasher);
    let n = hasher.finish();
    [(n >> 32) as i32, n as i32]
}

/// The number of the same thing in another place.
fn again([a, b]: Id) -> Id {
    [a, b.wrapping_add(1)]
}

/// Whether `id` is what `first` numbers, wherever it is.
pub fn is(id: Id, first: Id) -> bool {
    id[0] == first[0] && (0..8).contains(&id[1].wrapping_sub(first[1]))
}

// What a drawing puts down.

#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    Words([f64; 4], String),
    /// What can be pressed, by its place among the drawing's own.
    Mark(usize),
    /// Words among the others that are also said at once, as they come: a trouble, what is waited for.
    Heed(String),
}

thread_local! {
    static LOG: RefCell<Option<Vec<Said>>> = const { RefCell::new(None) };
    static CLIP: RefCell<Vec<[f64; 4]>> = const { RefCell::new(Vec::new()) };
}

/// The drawing that begins is noted.
pub fn listen() {
    LOG.set(Some(Vec::new()));
    CLIP.take();
}

pub fn listening() -> bool {
    LOG.with_borrow(Option::is_some)
}

/// What is drawn next shows only within this, until `outside`.
pub fn within(clip: [f64; 4]) {
    CLIP.with_borrow_mut(|clips| {
        let clip = clips.last().map_or(clip, |outer| both(&clip, outer));
        clips.push(clip);
    });
}

pub fn outside() {
    CLIP.with_borrow_mut(Vec::pop);
}

/// What `a` and `b` share.
fn both(a: &[f64; 4], b: &[f64; 4]) -> [f64; 4] {
    let (left, top) = (a[0].max(b[0]), a[1].max(b[1]));
    let right = (a[0] + a[2]).min(b[0] + b[2]);
    let foot = (a[1] + a[3]).min(b[1] + b[3]);
    [left, top, (right - left).max(0.0), (foot - top).max(0.0)]
}

pub fn words(rect: [f64; 4], words: &str) {
    let rect = match CLIP.with_borrow(|clips| clips.last().copied()) {
        Some(clip) if !meets(&rect, &clip) => return,
        Some(clip) => both(&rect, &clip),
        None => rect,
    };
    LOG.with_borrow_mut(|log| {
        if let Some(log) = log
            && !words.trim().is_empty()
        {
            // Without the mark that keeps a person's own words from being translated.
            let words = words.replace('\u{2060}', "");
            let words = words.trim_start_matches([',', ' ', '\u{B7}']).trim_end();
            log.push(Said::Words(rect, words.into()));
        }
    });
}

pub fn mark(place: usize) {
    LOG.with_borrow_mut(|log| {
        if let Some(log) = log {
            log.push(Said::Mark(place));
        }
    });
}

/// `words`, drawn somewhere, are said at once when they are new.
pub fn heed(words: &str) {
    LOG.with_borrow_mut(|log| {
        if let Some(log) = log
            && !words.trim().is_empty()
        {
            log.push(Said::Heed(words.replace('\u{2060}', "")));
        }
    });
}

/// Those of `log` not in `before`, which then holds these.
pub fn news(log: &[Said], before: &mut Vec<String>) -> Vec<String> {
    let mut now: Vec<String> = Vec::new();
    for said in log {
        // (A drawing may put the same down twice.)
        if let Said::Heed(words) = said
            && !now.contains(words)
        {
            now.push(words.clone());
        }
    }
    let new = now.iter().filter(|words| !before.contains(words));
    let new = new.cloned().collect();
    *before = now;
    new
}

/// What is drawn next covers all there was.
pub fn cover() {
    LOG.with_borrow_mut(|log| {
        if let Some(log) = log {
            log.retain(|s| matches!(s, Said::Heed(_)));
        }
    });
}

/// What was noted; what is drawn after it is not.
pub fn heard() -> Option<Vec<Said>> {
    LOG.take()
}

/// A drawing that noted only its words: what can be pressed put among them, each before the first words on it.
pub fn among(log: Vec<Said>, rects: &[[f64; 4]]) -> Vec<Said> {
    let mut places: Vec<Vec<usize>> = vec![Vec::new(); log.len() + 1];
    let mut last = 0;
    for (i, rect) in rects.iter().enumerate() {
        let on = log
            .iter()
            .position(|s| matches!(s, Said::Words(r, _) if lies(r, rect)));
        last = on.unwrap_or(last);
        places[last].push(i);
    }
    let mut all = Vec::new();
    for (at, marks) in places.into_iter().enumerate() {
        all.extend(marks.into_iter().map(Said::Mark));
        all.extend(log.get(at).cloned());
    }
    all
}

fn meets(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

/// Whether `words` stand on `on`: more than half of them.
fn lies(words: &[f64; 4], on: &[f64; 4]) -> bool {
    let across = (words[0] + words[2]).min(on[0] + on[2]) - words[0].max(on[0]);
    let down = (words[1] + words[3]).min(on[1] + on[3]) - words[1].max(on[1]);
    across > 0.0 && down > 0.0 && across * down * 2.0 > words[2] * words[3]
}

/// The elements of a drawing in the order they were put down. `target` tells what stands at a mark's place: none where
/// it is only ground.
pub fn compose(log: &[Said], target: impl Fn(usize) -> Option<Target>) -> Vec<Node> {
    let said: Vec<(&[f64; 4], &str)> = log
        .iter()
        .filter_map(|s| match s {
            Said::Words(r, words) => Some((r, words.as_str())),
            Said::Mark(_) | Said::Heed(_) => None,
        })
        .collect();
    let mut targets: Vec<(usize, Target)> = Vec::new();
    for (at, s) in log.iter().enumerate() {
        if let Said::Mark(place) = s
            && let Some(mut t) = target(*place)
            && !targets.iter().any(|(_, other)| other.rect == t.rect)
        {
            // The same in two places (a pinned list, in the menu twice).
            let first = t.id;
            while targets.iter().any(|(_, other)| other.id == t.id) {
                t.id = again(t.id);
            }
            debug_assert!(is(t.id, first));
            targets.push((at, t));
        }
    }
    let mut nodes: Vec<(usize, Node)> = Vec::new();
    let mut loose = 0;
    for (at, s) in log.iter().enumerate() {
        if let Said::Words(rect, words) = s
            && !targets.iter().any(|(_, t)| lies(rect, &t.rect))
        {
            nodes.push((
                at,
                Node {
                    id: id((loose, words)),
                    name: words.clone(),
                    help: String::new(),
                    kind: Kind::Words,
                    rect: *rect,
                    enabled: true,
                },
            ));
            loose += 1;
        }
    }
    for (at, t) in targets {
        let name = t.name.unwrap_or_else(|| {
            let on = |on: &dyn Fn(&[f64; 4]) -> bool| {
                let mut on: Vec<_> = said.iter().filter(|(r, _)| on(r)).collect();
                // On one line, from left to right.
                let middle = |r: &[f64; 4]| r[1] + r[3] / 2.0;
                let line = on.first().map_or(0.0, |(r, _)| middle(r));
                if on.iter().all(|(r, _)| (middle(r) - line).abs() < 6.0) {
                    on.sort_by(|(a, _), (b, _)| a[0].total_cmp(&b[0]));
                }
                let mut words: Vec<&str> = Vec::new();
                for (_, one) in on {
                    if !words.contains(one) {
                        words.push(one);
                    }
                }
                words.join(", ")
            };
            let mut words = on(&|r| lies(r, &t.rect));
            if words.is_empty() {
                words = t
                    .spare
                    .clone()
                    .unwrap_or_else(|| on(&|r| meets(r, &t.rect)));
            }
            match &t.label {
                Some(label) if words.is_empty() => label.clone(),
                Some(label) if !words.starts_with(label.as_str()) => format!("{label}: {words}"),
                _ => words,
            }
        });
        let name = name.replace('\u{2060}', "");
        // The edge of something scrolled away: nothing of it can be read.
        if name.is_empty() && !matches!(t.kind, Kind::Field(..)) && t.rect[3] < 24.0 {
            continue;
        }
        nodes.push((
            at,
            Node {
                id: t.id,
                help: if t.help == name {
                    String::new()
                } else {
                    t.help
                },
                name,
                kind: t.kind,
                rect: t.rect,
                enabled: t.enabled,
            },
        ));
    }
    nodes.sort_by_key(|(at, _)| *at);
    nodes.into_iter().map(|(_, node)| node).collect()
}

// The windows asked of, and what they showed last.

#[derive(Default)]
struct Shown {
    nodes: Vec<Node>,
    focus: Option<Id>,
    notice: Option<String>,
}

struct Window {
    hwnd: isize,
    shown: Mutex<Shown>,
    asks: Mutex<Vec<Ask>>,
}

static WINDOWS: Mutex<Vec<Arc<Window>>> = Mutex::new(Vec::new());

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

fn window(hwnd: HWND) -> Option<Arc<Window>> {
    let all = lock(&WINDOWS);
    all.iter().find(|w| w.hwnd == hwnd.0 as isize).cloned()
}

/// Whether someone has asked what is in the window.
pub fn wanted(hwnd: HWND) -> bool {
    window(hwnd).is_some()
}

fn known(hwnd: HWND) -> Arc<Window> {
    let new = Arc::new(Window {
        hwnd: hwnd.0 as isize,
        shown: Mutex::default(),
        asks: Mutex::default(),
    });
    lock(&WINDOWS).push(new.clone());
    new
}

/// The window has something to say though no one asked what is in it, if a screen reader is there.
pub fn speaks(hwnd: HWND) {
    if !wanted(hwnd) && unsafe { UiaClientsAreListening() }.as_bool() {
        known(hwnd);
    }
}

/// The answer to WM_GETOBJECT, when it is this that is asked.
pub fn answer(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    if lparam.0 as i32 != UiaRootObjectId {
        return None;
    }
    let window = window(hwnd).unwrap_or_else(|| {
        let new = known(hwnd);
        // Nothing was noted yet: drawn again, once the app is free.
        unsafe {
            let _ = PostMessageW(Some(hwnd), MESSAGE, WPARAM(0), LPARAM(0));
        }
        new
    });
    let root: IRawElementProviderSimple = Root(window).into();
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &root) })
}

/// The window is gone.
pub fn forget(hwnd: HWND) {
    if !wanted(hwnd) {
        return;
    }
    lock(&WINDOWS).retain(|w| w.hwnd != hwnd.0 as isize);
    unsafe {
        UiaReturnRawElementProvider(
            hwnd,
            WPARAM(0),
            LPARAM(0),
            None::<&IRawElementProviderSimple>,
        );
    }
}

/// What a screen reader asked for since last time.
pub fn asked(hwnd: HWND) -> Vec<Ask> {
    window(hwnd).map_or_else(Vec::new, |w| std::mem::take(&mut lock(&w.asks)))
}

/// What the window shows now, where the keyboard is, and the notice at its foot: what changed is said.
pub fn tell(hwnd: HWND, nodes: Vec<Node>, focus: Option<Id>, notice: Option<&str>) {
    let Some(window) = window(hwnd) else {
        return;
    };
    let focus = focus.filter(|id| nodes.iter().any(|n| n.id == *id));
    let mut events = Vec::new();
    {
        let mut shown = lock(&window.shown);
        let ids = |nodes: &[Node]| nodes.iter().map(|n| n.id).collect::<Vec<_>>();
        if ids(&shown.nodes) != ids(&nodes) {
            events.push(Event::Changed);
        }
        let on = |nodes: &[Node]| nodes.iter().find(|n| Some(n.id) == focus).cloned();
        if focus.is_some() && focus != shown.focus {
            events.extend(focus.map(Event::Focus));
        } else if let (Some(was), Some(is)) = (on(&shown.nodes), on(&nodes))
            && (was.kind != is.kind || was.name != is.name)
        {
            events.push(Event::State(is.id, Box::new((was, is))));
        }
        if let Some(words) = notice
            && shown.notice.as_deref() != Some(words)
        {
            events.push(Event::Notice(words.into()));
        }
        *shown = Shown {
            nodes,
            focus,
            notice: notice.map(Into::into),
        };
    }
    for event in events {
        let _ = speaker().send((window.clone(), event));
    }
}

/// Said at once: a question, or the heading of what opened over the page.
pub fn announce(hwnd: HWND, words: String) {
    if let Some(window) = window(hwnd) {
        let _ = speaker().send((window, Event::Notice(words)));
    }
}

enum Event {
    Changed,
    Focus(Id),
    State(Id, Box<(Node, Node)>),
    Notice(String),
}

/// What raises the events: a thread of its own, as a screen reader asks back before it returns.
fn speaker() -> &'static Sender<(Arc<Window>, Event)> {
    static SPEAKER: OnceLock<Sender<(Arc<Window>, Event)>> = OnceLock::new();
    SPEAKER.get_or_init(|| {
        let (sender, events) = channel::<(Arc<Window>, Event)>();
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            for (window, event) in events {
                if unsafe { UiaClientsAreListening() }.as_bool() {
                    let _ = raise(&window, event);
                }
            }
        });
        sender
    })
}

fn raise(window: &Arc<Window>, event: Event) -> Result<()> {
    let root: IRawElementProviderSimple = Root(window.clone()).into();
    let element = |id| -> IRawElementProviderSimple { element(window, id).into() };
    unsafe {
        match event {
            Event::Changed => UiaRaiseStructureChangedEvent(
                &root,
                StructureChangeType_ChildrenInvalidated,
                std::ptr::null_mut(),
                0,
            ),
            Event::Focus(id) => {
                UiaRaiseAutomationEvent(&element(id), UIA_AutomationFocusChangedEventId)
            }
            Event::State(id, both) => {
                let (was, is) = *both;
                let (property, was, is) = match (&was.kind, &is.kind) {
                    (Kind::Check(a), Kind::Check(b)) if a != b => (
                        UIA_ToggleToggleStatePropertyId,
                        VARIANT::from(i32::from(*a)),
                        VARIANT::from(i32::from(*b)),
                    ),
                    (Kind::Field(a, _), Kind::Field(b, _)) if a != b => (
                        UIA_ValueValuePropertyId,
                        VARIANT::from(a.as_str()),
                        VARIANT::from(b.as_str()),
                    ),
                    (Kind::Slider(a), Kind::Slider(b)) if a != b => (
                        UIA_RangeValueValuePropertyId,
                        VARIANT::from(f64::from(*a)),
                        VARIANT::from(f64::from(*b)),
                    ),
                    (Kind::Pick(a), Kind::Pick(b)) if a != b => (
                        UIA_SelectionItemIsSelectedPropertyId,
                        VARIANT::from(*a),
                        VARIANT::from(*b),
                    ),
                    _ => (
                        UIA_NamePropertyId,
                        VARIANT::from(was.name.as_str()),
                        VARIANT::from(is.name.as_str()),
                    ),
                };
                UiaRaiseAutomationPropertyChangedEvent(&element(id), property, &was, &is)
            }
            Event::Notice(words) => UiaRaiseNotificationEvent(
                &root,
                NotificationKind_Other,
                NotificationProcessing_All,
                &BSTR::from(words),
                &BSTR::from("notice"),
            ),
        }
    }
}

// What UI Automation is given.

fn hwnd(window: &Window) -> HWND {
    HWND(window.hwnd as *mut _)
}

/// No such element: not a failure.
fn none<T>() -> Result<T> {
    Err(Error::empty())
}

fn gone() -> Error {
    Error::from_hresult(windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

fn element(window: &Arc<Window>, id: Id) -> Element {
    Element(window.clone(), id)
}

fn place(window: &Window, [x, y, wide, high]: [f64; 4]) -> UiaRect {
    let mut at = POINT::default();
    unsafe {
        let _ = ClientToScreen(hwnd(window), &mut at);
    }
    UiaRect {
        left: f64::from(at.x) + x,
        top: f64::from(at.y) + y,
        width: wide,
        height: high,
    }
}

/// The window itself: Windows knows its name and frame, its elements are under it.
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot
)]
struct Root(Arc<Window>);

impl IRawElementProviderSimple_Impl for Root_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, _: UIA_PATTERN_ID) -> Result<IUnknown> {
        none()
    }

    fn GetPropertyValue(&self, _: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(VARIANT::default())
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        unsafe { UiaHostProviderFromHwnd(hwnd(&self.0)) }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let shown = lock(&self.0.shown);
        let node = match direction {
            NavigateDirection_FirstChild => shown.nodes.first(),
            NavigateDirection_LastChild => shown.nodes.last(),
            _ => None,
        };
        node.map_or_else(none, |n| Ok(element(&self.0, n.id).into()))
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        // Its window's own.
        Ok(UiaRect::default())
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.to_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let mut at = POINT {
            x: x as i32,
            y: y as i32,
        };
        unsafe {
            let _ = ScreenToClient(hwnd(&self.0), &mut at);
        }
        let (x, y) = (f64::from(at.x), f64::from(at.y));
        let shown = lock(&self.0.shown);
        // What is put down last is on top.
        let over = shown.nodes.iter().rfind(|n| {
            let [left, top, wide, high] = n.rect;
            x >= left && y >= top && x < left + wide && y < top + high
        });
        over.map_or_else(
            || Ok(self.to_interface()),
            |n| Ok(element(&self.0, n.id).into()),
        )
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let shown = lock(&self.0.shown);
        let focus = shown.focus;
        let there = shown.nodes.iter().find(|n| Some(n.id) == focus);
        there.map_or_else(none, |n| Ok(element(&self.0, n.id).into()))
    }
}

/// Something in the window.
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider,
    IToggleProvider,
    IValueProvider,
    IRangeValueProvider,
    ISelectionItemProvider
)]
struct Element(Arc<Window>, Id);

impl Element {
    fn node(&self) -> Result<Node> {
        let shown = lock(&self.0.shown);
        let node = shown.nodes.iter().find(|n| n.id == self.1);
        node.cloned().ok_or_else(gone)
    }

    /// Asked of the window; what comes of it shows when it is drawn next.
    fn ask(&self, ask: Ask) -> Result<()> {
        if !self.node()?.enabled {
            return Err(Error::from_hresult(windows::core::HRESULT(
                UIA_E_ELEMENTNOTENABLED as i32,
            )));
        }
        lock(&self.0.asks).push(ask);
        unsafe { PostMessageW(Some(hwnd(&self.0)), MESSAGE, WPARAM(0), LPARAM(0)) }
    }
}

impl IRawElementProviderSimple_Impl for Element_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let has = match self.node()?.kind {
            Kind::Button | Kind::Link => pattern == UIA_InvokePatternId,
            Kind::Check(_) => pattern == UIA_TogglePatternId,
            Kind::Pick(_) => {
                pattern == UIA_SelectionItemPatternId || pattern == UIA_InvokePatternId
            }
            Kind::Field(..) => pattern == UIA_ValuePatternId,
            Kind::Slider(_) => pattern == UIA_RangeValuePatternId,
            Kind::Words => false,
        };
        if has { Ok(self.to_interface()) } else { none() }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let node = self.node()?;
        let pressable = node.kind != Kind::Words;
        Ok(match property {
            UIA_NamePropertyId => VARIANT::from(node.name.as_str()),
            UIA_HelpTextPropertyId if !node.help.is_empty() => VARIANT::from(node.help.as_str()),
            UIA_ControlTypePropertyId => VARIANT::from(
                match node.kind {
                    Kind::Button => UIA_ButtonControlTypeId,
                    Kind::Link => UIA_HyperlinkControlTypeId,
                    Kind::Check(_) => UIA_CheckBoxControlTypeId,
                    Kind::Pick(_) => UIA_ListItemControlTypeId,
                    Kind::Field(..) => UIA_EditControlTypeId,
                    Kind::Slider(_) => UIA_SliderControlTypeId,
                    Kind::Words => UIA_TextControlTypeId,
                }
                .0,
            ),
            UIA_IsEnabledPropertyId => VARIANT::from(node.enabled),
            UIA_IsKeyboardFocusablePropertyId => VARIANT::from(pressable),
            UIA_HasKeyboardFocusPropertyId => {
                let focused = lock(&self.0.shown).focus == Some(self.1);
                let front = unsafe { GetForegroundWindow() } == hwnd(&self.0);
                VARIANT::from(focused && front)
            }
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => VARIANT::from(true),
            UIA_IsOffscreenPropertyId => VARIANT::from(node.rect[2] < 1.0),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        none()
    }
}

impl IRawElementProviderFragment_Impl for Element_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        if direction == NavigateDirection_Parent {
            return Ok(Root(self.0.clone()).into());
        }
        let shown = lock(&self.0.shown);
        let at = shown.nodes.iter().position(|n| n.id == self.1);
        let next = match (at, direction) {
            (Some(at), NavigateDirection_NextSibling) => shown.nodes.get(at + 1),
            (Some(at), NavigateDirection_PreviousSibling) => {
                at.checked_sub(1).and_then(|at| shown.nodes.get(at))
            }
            _ => None,
        };
        next.map_or_else(none, |n| Ok(element(&self.0, n.id).into()))
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let parts = [UiaAppendRuntimeId as i32, self.1[0], self.1[1]];
        unsafe {
            let array = SafeArrayCreateVector(VT_I4, 0, parts.len() as u32);
            for (i, part) in parts.iter().enumerate() {
                SafeArrayPutElement(array, &(i as i32), std::ptr::from_ref(part).cast())?;
            }
            Ok(array)
        }
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        Ok(place(&self.0, self.node()?.rect))
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        self.ask(Ask::Focus(self.1))
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(Root(self.0.clone()).into())
    }
}

impl IInvokeProvider_Impl for Element_Impl {
    fn Invoke(&self) -> Result<()> {
        self.ask(Ask::Press(self.1))
    }
}

impl IToggleProvider_Impl for Element_Impl {
    fn Toggle(&self) -> Result<()> {
        self.ask(Ask::Press(self.1))
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        Ok(match self.node()?.kind {
            Kind::Check(true) => ToggleState_On,
            _ => ToggleState_Off,
        })
    }
}

impl IValueProvider_Impl for Element_Impl {
    fn SetValue(&self, value: &PCWSTR) -> Result<()> {
        let words = unsafe { value.to_string() }?;
        self.ask(Ask::Write(self.1, words))
    }

    fn Value(&self) -> Result<BSTR> {
        Ok(match self.node()?.kind {
            Kind::Field(words, _) => words.into(),
            _ => BSTR::new(),
        })
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok((!matches!(self.node()?.kind, Kind::Field(_, true))).into())
    }
}

impl IRangeValueProvider_Impl for Element_Impl {
    fn SetValue(&self, value: f64) -> Result<()> {
        self.ask(Ask::Write(
            self.1,
            format!("{:.0}", value.clamp(0.0, 100.0)),
        ))
    }

    fn Value(&self) -> Result<f64> {
        Ok(match self.node()?.kind {
            Kind::Slider(level) => f64::from(level),
            _ => 0.0,
        })
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok(false.into())
    }

    fn Maximum(&self) -> Result<f64> {
        Ok(100.0)
    }

    fn Minimum(&self) -> Result<f64> {
        Ok(0.0)
    }

    fn LargeChange(&self) -> Result<f64> {
        Ok(10.0)
    }

    fn SmallChange(&self) -> Result<f64> {
        Ok(5.0)
    }
}

impl ISelectionItemProvider_Impl for Element_Impl {
    fn Select(&self) -> Result<()> {
        self.ask(Ask::Press(self.1))
    }

    fn AddToSelection(&self) -> Result<()> {
        self.ask(Ask::Press(self.1))
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Ok(())
    }

    fn IsSelected(&self) -> Result<BOOL> {
        Ok(matches!(self.node()?.kind, Kind::Pick(true)).into())
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(what: &str, rect: [f64; 4], name: Option<&str>) -> Target {
        Target {
            id: id(what),
            name: name.map(Into::into),
            label: None,
            spare: None,
            help: String::new(),
            kind: Kind::Button,
            rect,
            enabled: true,
        }
    }

    #[test]
    fn what_is_pressed_is_named_by_the_words_on_it() {
        listen();
        words([10.0, 0.0, 80.0, 20.0], "My day");
        words([20.0, 30.0, 60.0, 20.0], "Buy milk");
        words([90.0, 30.0, 40.0, 20.0], " ");
        words([90.0, 30.0, 40.0, 20.0], "Today");
        words([20.0, 100.0, 60.0, 20.0], "Buy milk");
        for place in 0..4 {
            mark(place);
        }
        let log = heard().unwrap();
        assert!(!listening());
        let all = [
            Some(target("row", [0.0, 25.0, 200.0, 30.0], None)),
            Some(target(
                "tick",
                [0.0, 25.0, 15.0, 30.0],
                Some("Done: Buy milk"),
            )),
            None,
            // The same again, as a list pinned is in the menu twice.
            Some(target("row", [0.0, 95.0, 200.0, 30.0], None)),
        ];
        let nodes = compose(&log, |i| all[i].clone());
        let names: Vec<&str> = nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(
            names,
            ["My day", "Buy milk, Today", "Done: Buy milk", "Buy milk"]
        );
        assert_eq!(nodes[0].kind, Kind::Words);
        assert_eq!(nodes[1].id, id("row"));
        assert!(nodes[3].id != nodes[1].id && is(nodes[3].id, id("row")));
    }
}
