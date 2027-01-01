// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, POINT, POINTL, WPARAM};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeMedianCut, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_DISPOSITION_INFO, FILE_GENERIC_WRITE, FileDispositionInfo, MOVE_FILE_FLAGS,
    MoveFileExW, SetFileInformationByHandle,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoTaskMemFree, CoUninitialize, DVASPECT_CONTENT, FORMATETC, IDataObject,
    TYMED_HGLOBAL, TYMED_ISTREAM,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropSource, IDropTarget,
    IDropTarget_Impl, OleFlushClipboard, OleInitialize, OleSetClipboard, OleUninitialize,
    ReleaseStgMedium,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{
    BHID_DataObject, CLSID_DragDropHelper, DragQueryFileW, FOLDERID_Downloads, HDROP,
    IDropTargetHelper, ILCreateFromPathW, ILFree, IShellItem, KF_FLAG_DEFAULT,
    SHCreateItemFromParsingName, SHDoDragDrop, SHGetKnownFolderPath, SHOpenFolderAndSelectItems,
    ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL};
use windows::core::{HSTRING, PCWSTR, Ref, Result, implement, w};

use crate::shelf::{file_name, numbered};
use crate::win::with_app;

/// What a drag carries, as the Shelf sees it.
#[derive(Debug, Clone, PartialEq)]
pub enum Carried {
    /// Nothing for the shelf: text, a picture from a page, a browser's tab. The island leaves it alone.
    Nothing,
    /// Files and folders on this computer (or a share it reaches), by path.
    Files(Vec<String>),
    /// A link, or files that aren't on this computer (a mail's attachment, a file online): turned away.
    Online,
}

/// What `data` carries: its files' paths (CF_HDROP, as Explorer and every app dragging files gives them), else
/// whether it offers a link or files from elsewhere (as dropLight's "only files on this computer").
pub fn carried(data: &IDataObject) -> Carried {
    if let Some(paths) = dropped_paths(data) {
        return Carried::Files(paths);
    }
    let elsewhere = [
        w!("UniformResourceLocatorW"),
        w!("UniformResourceLocator"),
        w!("FileGroupDescriptorW"),
        w!("FileGroupDescriptor"),
    ];
    if elsewhere.into_iter().any(|name| offers(data, name)) {
        Carried::Online
    } else {
        Carried::Nothing
    }
}

/// The FORMATETC asking for clipboard format `format` in memory.
fn wanted(format: u16, tymed: u32) -> FORMATETC {
    FORMATETC {
        cfFormat: format,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed,
    }
}

/// Whether `data` offers the registered format named `name`.
fn offers(data: &IDataObject, name: PCWSTR) -> bool {
    let format = unsafe { RegisterClipboardFormatW(name) } as u16;
    if format == 0 {
        return false;
    }
    let asked = wanted(format, (TYMED_HGLOBAL.0 | TYMED_ISTREAM.0) as u32);
    unsafe { data.QueryGetData(&asked) }.is_ok()
}

/// The paths of the files `data` carries, if it carries files.
fn dropped_paths(data: &IDataObject) -> Option<Vec<String>> {
    let asked = wanted(CF_HDROP.0, TYMED_HGLOBAL.0 as u32);
    unsafe {
        let mut medium = data.GetData(&asked).ok()?;
        let drop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        let mut paths = Vec::with_capacity(count as usize);
        for index in 0..count {
            let length = DragQueryFileW(drop, index, None) as usize;
            let mut path = vec![0u16; length + 1];
            let read = DragQueryFileW(drop, index, Some(&mut path)) as usize;
            if read > 0 {
                paths.push(String::from_utf16_lossy(&path[..read.min(length)]));
            }
        }
        ReleaseStgMedium(&mut medium);
        Some(paths)
    }
}

/// The island's window as a drop target: what comes and goes is the app's to answer (`App::shelf_drag_*`).
#[implement(IDropTarget)]
pub struct Target {
    hwnd: HWND,
    helper: Option<IDropTargetHelper>,
}

// OLE calls a drop target only on the thread that registered it (the island's), which made the helper too.
unsafe impl Send for Target {}
unsafe impl Sync for Target {}

impl Target {
    pub fn new(hwnd: HWND) -> Self {
        let helper =
            unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) }.ok();
        Self { hwnd, helper }
    }
}

fn point(at: &POINTL) -> POINT {
    POINT { x: at.x, y: at.y }
}

/// Writes `effect` where Windows asks for it.
fn answer(out: *mut DROPEFFECT, effect: DROPEFFECT) {
    if !out.is_null() {
        unsafe { *out = effect };
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let what = data.as_ref().map(carried).unwrap_or(Carried::Nothing);
        let (x, y) = (at.x, at.y);
        let effect_now =
            with_app(|app| app.shelf_drag_enter(what, (x, y))).unwrap_or(DROPEFFECT_NONE);
        answer(effect, effect_now);
        if let (Some(helper), Some(data)) = (&self.helper, data.as_ref()) {
            let _ = unsafe { helper.DragEnter(self.hwnd, data, &point(at), effect_now) };
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let (x, y) = (at.x, at.y);
        let effect_now = with_app(|app| app.shelf_drag_over((x, y))).unwrap_or(DROPEFFECT_NONE);
        answer(effect, effect_now);
        if let Some(helper) = &self.helper {
            let _ = unsafe { helper.DragOver(&point(at), effect_now) };
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if let Some(helper) = &self.helper {
            let _ = unsafe { helper.DragLeave() };
        }
        with_app(|app| app.shelf_drag_leave());
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let what = data.as_ref().map(carried).unwrap_or(Carried::Nothing);
        let (x, y) = (at.x, at.y);
        let effect_now = with_app(|app| app.shelf_drop(what, (x, y))).unwrap_or(DROPEFFECT_NONE);
        answer(effect, effect_now);
        if let (Some(helper), Some(data)) = (&self.helper, data.as_ref()) {
            let _ = unsafe { helper.Drop(data, &point(at), effect_now) };
        }
        Ok(())
    }
}

/// Takes drags over a copy of the island on another display: the island comes there and takes them itself.
#[implement(IDropTarget)]
pub struct CopyTarget {
    hwnd: HWND,
    /// What the drag over it carries.
    what: RefCell<Carried>,
}

// As the island's own: only the thread that registered it calls it.
unsafe impl Send for CopyTarget {}
unsafe impl Sync for CopyTarget {}

impl CopyTarget {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            what: RefCell::new(Carried::Nothing),
        }
    }

    fn come(&self, at: &POINTL) {
        let what = self.what.borrow().clone();
        if what != Carried::Nothing {
            with_app(|app| app.copy_dragged(self.hwnd, what, (at.x, at.y)));
        }
    }
}

impl IDropTarget_Impl for CopyTarget_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let what = data.as_ref().map(carried).unwrap_or(Carried::Nothing);
        self.what.replace(what);
        self.come(at);
        answer(effect, DROPEFFECT_NONE);
        Ok(())
    }

    fn DragOver(
        &self,
        _keys: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.come(at);
        answer(effect, DROPEFFECT_NONE);
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.what.replace(Carried::Nothing);
        Ok(())
    }

    fn Drop(
        &self,
        _data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _at: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.what.replace(Carried::Nothing);
        answer(effect, DROPEFFECT_NONE);
        Ok(())
    }
}

/// Explorer's own data for the file at `path`: what any app takes a dragged or pasted file as.
pub(super) fn shell_data(path: &str) -> Option<IDataObject> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        item.BindToHandler(None, &BHID_DataObject).ok()
    }
}

/// Drags the file at `path` out of the island, until it is dropped or the drag is given up (Windows runs the drag,
/// with its own picture of the file). Whether it could be: not with the file out of reach.
pub fn drag_out(hwnd: HWND, path: &str) -> bool {
    let Some(data) = shell_data(path) else {
        return false;
    };
    // A copy alone is offered: the file itself never goes.
    let _ = unsafe { SHDoDragDrop(Some(hwnd), &data, None::<&IDropSource>, DROPEFFECT_COPY) };
    true
}

/// Runs `work` on a thread of its own with COM (Windows' shell asks for it).
fn on_thread(name: &str, work: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let com =
                unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
            work();
            if com.is_ok() {
                unsafe { CoUninitialize() };
            }
        });
}

/// Opens the file at `path` as a double click in Explorer does.
pub fn open(path: &str) {
    let path = path.to_owned();
    on_thread("isle-shelf-open", move || unsafe {
        let _ = ShellExecuteW(None, None, &HSTRING::from(path), None, None, SW_SHOWNORMAL);
    });
}

/// Shows the file at `path` selected in Explorer; else opens its folder (downloads.js's `showInFiles`).
pub fn show_in_folder(path: &str) {
    let path = path.to_owned();
    on_thread("isle-shelf-show", move || unsafe {
        let item = ILCreateFromPathW(&HSTRING::from(path.as_str()));
        let shown = !item.is_null() && SHOpenFolderAndSelectItems(item, None, 0).is_ok();
        if !item.is_null() {
            ILFree(Some(item));
        }
        if !shown && let Some(folder) = Path::new(&path).parent() {
            let _ = ShellExecuteW(
                None,
                None,
                &HSTRING::from(folder.as_os_str()),
                None,
                None,
                SW_SHOWNORMAL,
            );
        }
    });
}

/// A picture to put on the clipboard, made off the island's thread: its PNG and the same as a bitmap.
pub struct ClipboardImage {
    pub png: Vec<u8>,
    pub dib: Vec<u8>,
}

/// Copies the file at `path`: a PNG as the picture (chats paste it as one), anything else as the file, as Explorer
/// copies it (files.js's `_copy`).
pub type Picture = Arc<Mutex<Option<(ClipboardImage, bool)>>>;

pub fn copy(
    hwnd: HWND,
    path: &str,
    message: u32,
    kind: usize,
    picture: Picture,
    done: impl FnOnce(bool) + Send + 'static,
) {
    let path = path.to_owned();
    let window = hwnd.0 as usize;
    on_thread("isle-shelf-copy", move || {
        if file_name(&path).to_ascii_lowercase().ends_with(".png")
            && let Some(image) = read_png(&path)
        {
            if let Ok(mut slot) = picture.lock() {
                *slot = Some((image, false));
            }
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(window as *mut _)),
                    message,
                    WPARAM(kind),
                    LPARAM(0),
                );
            }
            done(true);
            return;
        }
        unsafe {
            if OleInitialize(None).is_err() {
                done(false);
                return;
            }
            let mut there = false;
            if let Some(data) = shell_data(&path)
                && OleSetClipboard(&data).is_ok()
            {
                // Rendered now, so the copy outlives this thread.
                let _ = OleFlushClipboard();
                there = true;
            }
            OleUninitialize();
            done(there);
        }
    });
}

/// Puts the PNG at `path` back on the clipboard, a history item: read on a thread, handed to the island's window.
pub fn copy_picture(hwnd: HWND, path: &Path, message: u32, kind: usize, picture: Picture) {
    let path = path.to_string_lossy().into_owned();
    let window = hwnd.0 as usize;
    on_thread("isle-clipboard-copy", move || {
        let Some(image) = read_png(&path) else {
            return;
        };
        if let Ok(mut slot) = picture.lock() {
            *slot = Some((image, true));
        }
        unsafe {
            let _ = PostMessageW(
                Some(HWND(window as *mut _)),
                message,
                WPARAM(kind),
                LPARAM(0),
            );
        }
    });
}

/// The PNG at `path`, and a bitmap of it (CF_DIB: 32 bits a pixel, rows from the bottom).
fn read_png(path: &str) -> Option<ClipboardImage> {
    let png = std::fs::read(path).ok()?;
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder = factory
            .CreateDecoderFromFilename(
                &HSTRING::from(path),
                None,
                windows::Win32::Foundation::GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )
            .ok()?;
        let (mut width, mut height) = (0u32, 0u32);
        converter.GetSize(&mut width, &mut height).ok()?;
        let stride = width.checked_mul(4)?;
        let size = stride.checked_mul(height)? as usize;
        let mut pixels = vec![0u8; size];
        converter
            .CopyPixels(std::ptr::null(), stride, &mut pixels)
            .ok()?;
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: height as i32,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: size as u32,
            ..Default::default()
        };
        let mut dib = Vec::with_capacity(size_of::<BITMAPINFOHEADER>() + size);
        dib.extend_from_slice(std::slice::from_raw_parts(
            (&raw const header).cast::<u8>(),
            size_of::<BITMAPINFOHEADER>(),
        ));
        for row in pixels.chunks_exact(stride as usize).rev() {
            dib.extend_from_slice(row);
        }
        Some(ClipboardImage { png, dib })
    }
}

/// Why a save into Downloads failed (downloads.js's words), or where the file went.
pub type Saved = std::result::Result<PathBuf, String>;

/// Why a file that left the Shelf can't be saved (GONE).
const GONE: &str = "It is no longer on the Shelf";
/// Given up by the person: nothing to tell them.
pub const STOPPED: &str = "Stopped";
/// Read and written this much at a time: how soon a save that is stopped ends.
const PIECE: usize = 1 << 20;

/// How far a save is, as its thread leaves it for the page, and whether it is to stop.
#[derive(Debug, Default)]
pub struct Saving {
    size: AtomicU64,
    done: AtomicU64,
    stop: AtomicBool,
}

impl Saving {
    /// From 0 to 1.
    pub fn share(&self) -> f64 {
        let size = self.size.load(Ordering::Relaxed);
        if size == 0 {
            return 0.0;
        }
        (self.done.load(Ordering::Relaxed) as f64 / size as f64).min(1.0)
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Names tried before giving up: "Photo.jpg", "Photo (2).jpg"… (MAX_NAMES).
const MAX_NAMES: usize = 999;
const TOO_MANY: &str = "Too many files of that name in Downloads";

/// The user's Downloads folder, wherever Windows keeps it.
fn downloads() -> Option<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0.cast()));
        text.map(PathBuf::from)
    }
}

/// Copies the file at `path` into Downloads under its own name, numbered rather than over a file, on a thread of
/// its own (a large video never holds the island up); how far it is, and `done` hears how it went.
pub fn save_to_downloads(path: &str, done: impl FnOnce(Saved) + Send + 'static) -> Arc<Saving> {
    let path = path.to_owned();
    let saving = Arc::new(Saving::default());
    let told = saving.clone();
    on_thread("isle-shelf-save", move || {
        done(save(Path::new(&path), &told));
    });
    saving
}

/// Where a test has files saved, this computer's own Downloads left alone.
#[cfg(test)]
pub static TEST_DOWNLOADS: Mutex<Option<PathBuf>> = Mutex::new(None);

fn save(source: &Path, saving: &Saving) -> Saved {
    #[cfg(test)]
    if let Some(dir) = TEST_DOWNLOADS.lock().unwrap().clone() {
        return save_in(source, &dir, saving);
    }
    let dir = downloads().ok_or_else(|| "Downloads can\u{2019}t be written to".to_owned())?;
    save_in(source, &dir, saving)
}

/// Copies `source` into `dir`. Under a name of its own until it is whole: a large file cut short (Ondaero closed
/// meanwhile) never looks like the file itself.
fn save_in(source: &Path, dir: &Path, saving: &Saving) -> Saved {
    let mut input = std::fs::File::open(source).map_err(|err| read_reason(&err))?;
    let size = input.metadata().map_or(0, |about| about.len());
    saving.size.store(size, Ordering::Relaxed);
    std::fs::create_dir_all(dir).map_err(|err| write_reason(&err))?;
    let name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "File".into());
    // Made new, or not at all: a name in use is skipped, and only a file this save made is ever deleted.
    let part = (1..=MAX_NAMES).find_map(|n| {
        let part = dir.join(numbered(&format!("{name}.part"), n));
        let made = std::fs::OpenOptions::new()
            .write(true)
            .access_mode(FILE_GENERIC_WRITE.0 | DELETE.0)
            .create_new(true)
            .open(&part);
        match made {
            Ok(output) => {
                // (Where that can't be asked, on some network drives, a save cut short leaves its part.)
                let _ = gone_when_closed(&output, true);
                Some(Ok((part, output)))
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => None,
            Err(err) => Some(Err(write_reason(&err))),
        }
    });
    let (part, mut output) = part.unwrap_or_else(|| Err(TOO_MANY.into()))?;
    let copied = pour(&mut input, &mut output, saving)
        .and_then(|()| gone_when_closed(&output, false).map_err(|err| write_reason(&err)));
    drop(output);
    let failed = |why: String| {
        let _ = std::fs::remove_file(&part);
        Err(why)
    };
    if let Err(why) = copied {
        return failed(why);
    }
    keep_zone(source, &part);
    for n in 1..=MAX_NAMES {
        let target = dir.join(numbered(&name, n));
        // Never over a file there (`std::fs::rename` would put it in its place).
        let moved = unsafe {
            MoveFileExW(
                &HSTRING::from(part.as_os_str()),
                &HSTRING::from(target.as_os_str()),
                MOVE_FILE_FLAGS(0),
            )
        };
        match moved {
            Ok(()) => return Ok(target),
            Err(_) if target.exists() => {}
            Err(err) => return failed(write_reason(&err.into())),
        }
    }
    failed(TOO_MANY.into())
}

/// Whether Windows deletes `file` when it is closed, by Ondaero or for it, should it end meanwhile.
fn gone_when_closed(file: &std::fs::File, gone: bool) -> io::Result<()> {
    let about = FILE_DISPOSITION_INFO {
        DeleteFile: gone.into(),
    };
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            std::ptr::from_ref(&about).cast(),
            size_of_val(&about) as u32,
        )
    }
    .map_err(io::Error::from)
}

/// All of `input` into `output`, unless it is stopped; or why not.
fn pour(
    input: &mut impl Read,
    output: &mut impl Write,
    saving: &Saving,
) -> std::result::Result<(), String> {
    let mut piece = vec![0; PIECE];
    loop {
        if saving.stop.load(Ordering::Relaxed) {
            return Err(STOPPED.to_owned());
        }
        let got = match input.read(&mut piece) {
            Ok(0) => return Ok(()),
            Ok(got) => got,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(read_reason(&err)),
        };
        output
            .write_all(&piece[..got])
            .map_err(|err| write_reason(&err))?;
        saving.done.fetch_add(got as u64, Ordering::Relaxed);
    }
}

/// Why the Shelf's file can't be had.
fn read_reason(err: &io::Error) -> String {
    if err.kind() == io::ErrorKind::NotFound {
        GONE.to_owned()
    } else {
        "It can\u{2019}t be read".to_owned()
    }
}

/// The mark of a file come from elsewhere (its `Zone.Identifier` stream, as a phone's files have), kept on its copy:
/// a plain copy of the bytes leaves it behind.
fn keep_zone(source: &Path, target: &Path) {
    let zone = |path: &Path| {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        stream
    };
    if let Ok(mark) = std::fs::read(zone(source)) {
        let _ = std::fs::write(zone(target), mark);
    }
}

/// Why Downloads can't take the file.
fn write_reason(err: &io::Error) -> String {
    // ERROR_HANDLE_DISK_FULL, ERROR_DISK_FULL.
    if matches!(err.raw_os_error(), Some(39 | 112)) || err.kind() == io::ErrorKind::StorageFull {
        "Not enough space in Downloads".into()
    } else if err.kind() == io::ErrorKind::PermissionDenied
        || err.kind() == io::ErrorKind::ReadOnlyFilesystem
    {
        "Downloads can\u{2019}t be written to".into()
    } else {
        err.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run by the test below, as a program of its own: ends in the middle of a save.
    #[test]
    #[ignore = "run by a_save_cut_short_leaves_nothing"]
    fn ends_while_saving() {
        let Some(dir) = std::env::var_os("ONDAERO_TEST_SAVE").map(PathBuf::from) else {
            return;
        };
        let saving = Arc::new(Saving::default());
        let told = saving.clone();
        let (from, to) = (dir.join("from.bin"), dir.join("to"));
        std::thread::spawn(move || save_in(&from, &to, &told));
        while saving.share() == 0.0 {
            std::thread::yield_now();
        }
        assert!(saving.share() < 1.0, "too fast to be cut short");
        assert!(std::fs::read_dir(dir.join("to")).unwrap().count() == 1);
        std::fs::write(dir.join("midway"), "").unwrap();
        std::process::abort();
    }

    #[test]
    fn a_save_cut_short_leaves_nothing() {
        let dir = std::env::temp_dir().join(format!("ondaero-cut-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("to")).unwrap();
        let file = std::fs::File::create(dir.join("from.bin")).unwrap();
        file.set_len(256 << 20).unwrap();
        drop(file);
        let ended = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact"])
            .arg("win::shelf::os::tests::ends_while_saving")
            .env("ONDAERO_TEST_SAVE", &dir)
            .output()
            .unwrap();
        assert!(!ended.status.success());
        assert!(dir.join("midway").exists(), "{ended:?}");
        assert_eq!(std::fs::read_dir(dir.join("to")).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn why_a_file_is_not_saved_is_said() {
        let dir = std::env::temp_dir().join(format!("ondaero-why-{}", std::process::id()));
        let to = dir.join("to");
        std::fs::create_dir_all(&to).unwrap();
        let source = dir.join("a.txt");
        std::fs::write(&source, "a").unwrap();
        let try_it = || save_in(&source, &to, &Saving::default());
        // Held by another program.
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&source)
            .unwrap();
        assert_eq!(try_it(), Err("It can\u{2019}t be read".to_owned()));
        drop(held);
        // A folder that may not be written to (S-1-1-0 is everyone).
        let rights = |words: &[&str]| {
            let set = std::process::Command::new("icacls")
                .arg(&to)
                .args(words)
                .output();
            assert!(set.unwrap().status.success());
        };
        rights(&["/deny", "*S-1-1-0:(WD)"]);
        let refused = try_it();
        rights(&["/remove:d", "*S-1-1-0"]);
        assert_eq!(
            refused,
            Err("Downloads can\u{2019}t be written to".to_owned())
        );
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), 0);
        for full in [39, 112] {
            let why = write_reason(&io::Error::from_raw_os_error(full));
            assert_eq!(why, "Not enough space in Downloads");
        }
        assert!(try_it().is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_saved_file_is_whole_and_never_over_another() {
        let dir = std::env::temp_dir().join(format!("ondaero-save-{}", std::process::id()));
        let to = dir.join("to");
        std::fs::create_dir_all(&to).unwrap();
        let source = dir.join("Отчёт.txt");
        std::fs::write(&source, "новый").unwrap();
        std::fs::write(source.with_extension("txt:Zone.Identifier"), "ZoneId=3").unwrap();
        std::fs::write(to.join("Отчёт.txt"), "старый").unwrap();
        // Cut short once before.
        std::fs::write(to.join("Отчёт.txt.part"), "нов").unwrap();

        let saving = Saving::default();
        let saved = save_in(&source, &to, &saving).unwrap();
        assert_eq!(saving.share(), 1.0);
        assert_eq!(saved, to.join("Отчёт (2).txt"));
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        assert_eq!(read(&saved), "новый");
        assert_eq!(read(&to.join("Отчёт (2).txt:Zone.Identifier")), "ZoneId=3");
        assert_eq!(read(&to.join("Отчёт.txt")), "старый");
        assert_eq!(read(&source), "новый");
        // No part of its own left, and the one there before is not its to delete.
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), 3);
        assert_eq!(
            save_in(&dir.join("нет.txt"), &to, &Saving::default()),
            Err(GONE.to_owned())
        );
        // Stopped: nothing of it stays.
        let saving = Saving::default();
        saving.stop();
        assert_eq!(save_in(&source, &to, &saving), Err(STOPPED.to_owned()));
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
