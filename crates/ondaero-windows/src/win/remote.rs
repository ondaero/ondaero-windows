// SPDX-License-Identifier: GPL-3.0-or-later

//! What the phone asks of this computer beyond music and volume (docs/sync-protocol.md's commands): a link opened,
//! text on the clipboard, a file saved in Downloads, the slides turned, sleep or power off; and the answer to a
//! phone's message, typed on the island's reply page.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::line::{self, Pin};
use crate::uploads::LOST;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY, VK_LEFT, VK_RIGHT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

/// A web link opened: a task's in Tasks, if it is there, any other in the browser.
pub fn open(url: &str) {
    if !super::ask_for_task(url) {
        browse(url);
    }
}

/// A web link opened in the default browser (only http and https: nothing else is run).
pub fn browse(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://"))
        || url.chars().any(char::is_whitespace)
    {
        return;
    }
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// The next or previous slide: the arrow keys every presentation program takes.
pub fn key(which: &str) {
    let key = match which {
        "next" => VK_RIGHT,
        "previous" => VK_LEFT,
        _ => return,
    };
    let press = |key: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: KEYEVENTF_EXTENDEDKEY
                    | if up {
                        KEYEVENTF_KEYUP
                    } else {
                        Default::default()
                    },
                ..Default::default()
            },
        },
    };
    unsafe {
        SendInput(
            &[press(key, false), press(key, true)],
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

/// Sleep, or power off at once (as the Start menu's own buttons would).
pub fn power(action: &str) {
    match action {
        "sleep" => unsafe {
            let _ = windows::Win32::System::Power::SetSuspendState(0, 0, 0);
        },
        "shutdown" => {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("shutdown.exe")
                // A minute to save work; `shutdown /a` (or the phone) can still stop it.
                .args(["/s", "/t", "60"])
                .creation_flags(0x0800_0000)
                .spawn();
        }
        _ => {}
    }
}

/// A file name made safe for this disk: no folders, none of Windows' forbidden characters.
pub fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "\\/:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').to_owned();
    if cleaned.is_empty() {
        "file".to_owned()
    } else {
        cleaned.chars().take(120).collect()
    }
}

/// `name` in `folder`, numbered if one of that name is there already: "photo.jpg", "photo (2).jpg".
pub fn free_path(folder: &Path, name: &str) -> PathBuf {
    let first = folder.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem.to_owned(), format!(".{extension}")),
        _ => (name.to_owned(), String::new()),
    };
    (2..1000)
        .map(|n| folder.join(format!("{stem} ({n}){extension}")))
        .find(|path| !path.exists())
        .unwrap_or(first)
}

/// The file `id` fetched from the hub at `host` (with this computer's token) into Downloads; where it went. Marked as
/// come from another computer, as a browser marks its downloads, so Windows asks before running it.
pub fn download(
    host: &str,
    port: u16,
    pin: &Arc<Pin>,
    token: &str,
    id: &str,
    name: &str,
    progress: &dyn Fn(u64, u64),
) -> Option<PathBuf> {
    let folder = PathBuf::from(std::env::var_os("USERPROFILE")?).join("Downloads");
    fetch(host, port, pin, token, "files", id, &folder, name, progress)
}

/// A person's file said yes to on this computer (`GET /v1/transfers/<id>/content`), saved in Downloads as `name`;
/// removed again, with `Some(None)`, if it is not what its sender's hub took in (`sha256`).
#[allow(clippy::too_many_arguments)] // suppress-ok: as `fetch`
pub fn take_offer(
    host: &str,
    port: u16,
    pin: &Arc<Pin>,
    token: &str,
    id: &str,
    name: &str,
    sha256: &str,
    progress: &dyn Fn(u64, u64),
) -> Option<Option<PathBuf>> {
    if !plain_id(id) {
        return None;
    }
    let folder = PathBuf::from(std::env::var_os("USERPROFILE")?).join("Downloads");
    let at = format!("/v1/transfers/{id}/content");
    let path = fetch_at(host, port, pin, token, &at, &folder, name, progress)?;
    if file_is(&path, sha256) {
        return Some(Some(path));
    }
    let _ = std::fs::remove_file(&path);
    Some(None)
}

/// As `take_offer`, for words: read and checked, and left nowhere on the disk. `Some(None)` if they are not what was
/// sent, or not text.
pub fn take_text(
    host: &str,
    port: u16,
    pin: &Arc<Pin>,
    token: &str,
    id: &str,
    sha256: &str,
) -> Option<Option<String>> {
    if !plain_id(id) {
        return None;
    }
    let folder = text_folder();
    let at = format!("/v1/transfers/{id}/content");
    let name = crate::people_files::TEXT_NAME;
    let path = fetch_at(host, port, pin, token, &at, &folder, name, &|_, _| {});
    let text = path.map(|path| {
        file_is(&path, sha256)
            .then(|| std::fs::read(&path).ok())
            .flatten()
            .filter(|bytes| bytes.len() <= crate::people_files::TEXT_MOST)
            .and_then(|bytes| String::from_utf8(bytes).ok())
    });
    let _ = std::fs::remove_dir_all(&folder);
    text
}

/// Words offered to a person (`offer`), their file gone again once the hub has it.
pub fn offer_text(
    host: &str,
    port: u16,
    pin: &Arc<Pin>,
    token: &str,
    to: &str,
    text: &str,
) -> Result<serde_json::Value, u16> {
    let folder = text_folder();
    let path = folder.join(crate::people_files::TEXT_NAME);
    let answer = std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::write(&path, text))
        .map_err(|_| 1)
        .and_then(|()| offer(host, port, pin, token, to, &path));
    let _ = std::fs::remove_dir_all(&folder);
    answer
}

/// A folder of this account's own, for one text on its way.
fn text_folder() -> PathBuf {
    std::env::temp_dir()
        .join("Ondaero")
        .join(format!("text-{}", super::tasks_hub::new_id()))
}

/// Whether the file's SHA-256 is `sha256` (hex).
fn file_is(path: &Path, sha256: &str) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut sum = ring::digest::Context::new(&ring::digest::SHA256);
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => sum.update(&chunk[..read]),
            Err(_) => return false,
        }
    }
    let hex: String = sum
        .finish()
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    hex.eq_ignore_ascii_case(sha256)
}

/// A file offered to a person (`POST /v1/transfers`): the transfer, or the hub's status if it said no (0 if it was
/// not reached).
pub fn offer(
    host: &str,
    port: u16,
    pin: &Arc<Pin>,
    token: &str,
    to: &str,
    path: &Path,
) -> Result<serde_json::Value, u16> {
    let at = format!("/v1/transfers?to={}", query_escaped(to));
    put(host, port, pin, token, &at, path, &|_, _| {}, &|| false)
        .map_err(|status| if status == LOST { 0 } else { status })
}

/// Whether `id` is one the hub gives (nothing that could leave its path).
fn plain_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// `/v1/<kind>/<id>` fetched from the hub into `folder` as `name` (a free name made from it); where it went.
#[allow(clippy::too_many_arguments)] // suppress-ok: the line's four parts, what to fetch, and where it goes
pub fn fetch(
    host: &str,
    port: u16,
    pin: &Arc<Pin>,
    token: &str,
    kind: &str,
    id: &str,
    folder: &Path,
    name: &str,
    progress: &dyn Fn(u64, u64),
) -> Option<PathBuf> {
    if !plain_id(id) {
        return None;
    }
    fetch_at(
        host,
        port,
        pin,
        token,
        &format!("/v1/{kind}/{id}"),
        folder,
        name,
        progress,
    )
}

/// The hub's `at` fetched into `folder` as `name` (a free name made from it); where it went.
#[allow(clippy::too_many_arguments)] // suppress-ok: as `fetch`
fn fetch_at(
    host: &str,
    port: u16,
    pin: &Arc<Pin>,
    token: &str,
    at: &str,
    folder: &Path,
    name: &str,
    progress: &dyn Fn(u64, u64),
) -> Option<PathBuf> {
    let _ = std::fs::create_dir_all(folder);
    let mut stream = line::open(host, port, pin, Duration::from_secs(5)).ok()?;
    stream
        .sock()
        .set_read_timeout(Some(Duration::from_secs(60)))
        .ok()?;
    let request = format!(
        "GET {at} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n",
        line::authority(host, port)
    );
    stream.write_all(request.as_bytes()).ok()?;
    // The headers, read up to their end; then the body, straight into the file.
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).ok()? == 0 || head.len() > 16 * 1024 {
            return None;
        }
        head.push(byte[0]);
    }
    if !head.starts_with(b"HTTP/1.1 200") && !head.starts_with(b"HTTP/1.0 200") {
        return None;
    }
    let length: Option<u64> = String::from_utf8_lossy(&head).lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case("content-length")
            .then(|| value.trim().parse().ok())?
    });
    let path = free_path(folder, &safe_name(name));
    let mut file = std::fs::File::create(&path).ok()?;
    // Up to its length, or with none up to the end (the hub's TLS may end without its goodbye); how far, as it goes.
    let size = length.unwrap_or(0);
    progress(0, size);
    let copied = {
        let mut total = 0u64;
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let want = match length {
                Some(length) if total >= length => break Some(total),
                Some(length) => chunk.len().min((length - total) as usize),
                None => chunk.len(),
            };
            match stream.read(&mut chunk[..want]) {
                Ok(0) => break length.is_none().then_some(total),
                Ok(read) => {
                    if file.write_all(&chunk[..read]).is_err() {
                        break None;
                    }
                    total += read as u64;
                    progress(total, size.max(total));
                }
                Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                    break length.is_none().then_some(total);
                }
                Err(_) => break None,
            }
        }
    };
    drop(file);
    if copied.is_none() {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    mark_of_the_web(&path);
    Some(path)
}

/// A file fetched for the person: opened if it is a document, picture or sound; anything else (a program, a
/// script) only shown in its folder, never run.
pub fn reveal(path: &Path) {
    const OPENED: [&str; 22] = [
        "png", "jpg", "jpeg", "gif", "webp", "heic", "bmp", "pdf", "txt", "md", "csv", "doc",
        "docx", "xls", "xlsx", "ppt", "pptx", "odt", "mp3", "m4a", "wav", "mp4",
    ];
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    unsafe {
        if OPENED.contains(&extension.as_str()) {
            let _ = ShellExecuteW(
                None,
                w!("open"),
                &HSTRING::from(path.as_os_str()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        } else {
            let select = format!("/select,\"{}\"", path.display());
            let _ = ShellExecuteW(
                None,
                w!("open"),
                w!("explorer.exe"),
                &HSTRING::from(select),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    }
}

/// The Zone.Identifier stream Windows reads to warn before running what came from elsewhere (zone 3, the internet's).
fn mark_of_the_web(path: &Path) {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let _ = std::fs::write(PathBuf::from(stream), "[ZoneTransfer]\r\nZoneId=3\r\n");
}

/// `path` put on the hub at `host` (`POST /v1/files`, with this computer's token): its id there, name and size.
pub fn upload(
    host: &str,
    port: u16,
    pin: &Arc<Pin>,
    token: &str,
    path: &Path,
    progress: &dyn Fn(u64, u64),
) -> Option<(String, String, u64)> {
    let body = put(host, port, pin, token, "/v1/files", path, progress, &|| {
        false
    })
    .ok()?;
    let name = path.file_name()?.to_string_lossy().into_owned();
    Some((
        body["id"].as_str()?.to_owned(),
        body["name"].as_str().unwrap_or(&name).to_owned(),
        body["size"].as_u64().unwrap_or(0),
    ))
}

/// A file put on a task (`POST /v1/tasks/<task>/attachments`): the attachment, or the hub's status if it said no
/// (0 if it was not reached, `uploads::LOST` if the line broke on the way).
#[allow(clippy::too_many_arguments)] // suppress-ok: the line's four parts, what goes where, and what it says
pub fn attach(
    host: &str,
    port: u16,
    pin: &Arc<Pin>,
    token: &str,
    task: &str,
    path: &Path,
    progress: &dyn Fn(u64, u64),
    stop: &crate::uploads::Stop,
) -> Result<serde_json::Value, u16> {
    if !plain_id(task) {
        return Err(0);
    }
    put(
        host,
        port,
        pin,
        token,
        &format!("/v1/tasks/{task}/attachments"),
        path,
        progress,
        &|| stop.is_set(),
    )
}

/// A task's file taken off it (`DELETE /v1/attachments/<id>`): whether the hub did.
pub fn detach(host: &str, port: u16, pin: &Arc<Pin>, token: &str, id: &str) -> Option<bool> {
    if !plain_id(id) {
        return Some(false);
    }
    let mut stream = line::open(host, port, pin, Duration::from_secs(5)).ok()?;
    stream
        .sock()
        .set_read_timeout(Some(Duration::from_secs(30)))
        .ok()?;
    let request = format!(
        "DELETE /v1/attachments/{id} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\n\
         Content-Length: 0\r\nConnection: close\r\n\r\n",
        line::authority(host, port)
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut answer = Vec::new();
    match stream.read_to_end(&mut answer) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof && !answer.is_empty() => {}
        Err(_) => return None,
    }
    Some(answer.starts_with(b"HTTP/1.1 2") || answer.starts_with(b"HTTP/1.0 2"))
}

/// `path` put on the hub at `at` (with this computer's token): the hub's answer, or its status if it said no (0: not
/// reached, `LOST`: the line broke on the way, or `stop` said to).
#[allow(clippy::too_many_arguments)] // suppress-ok: the line's four parts, what goes where, and what it says
fn put(
    host: &str,
    port: u16,
    pin: &Arc<Pin>,
    token: &str,
    at: &str,
    path: &Path,
    progress: &dyn Fn(u64, u64),
    stop: &dyn Fn() -> bool,
) -> Result<serde_json::Value, u16> {
    let reached = |_| 0u16;
    let mut file = std::fs::File::open(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => crate::uploads::GONE,
        _ => 0,
    })?;
    let size = file.metadata().map_err(reached)?.len();
    let name = path.file_name().ok_or(0u16)?.to_string_lossy().into_owned();
    let mime = mime_of(&name);
    let mut stream = line::open(host, port, pin, Duration::from_secs(5)).map_err(|_| 0u16)?;
    stream
        .sock()
        .set_read_timeout(Some(Duration::from_secs(120)))
        .map_err(reached)?;
    stream
        .sock()
        .set_write_timeout(Some(Duration::from_secs(120)))
        .map_err(reached)?;
    let request = format!(
        "POST {at}{}name={} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\n\
         Content-Type: {mime}\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n",
        if at.contains('?') { '&' } else { '?' },
        query_escaped(&name),
        line::authority(host, port)
    );
    stream.write_all(request.as_bytes()).map_err(reached)?;
    let mut chunk = vec![0u8; 64 * 1024];
    let mut sent = 0u64;
    progress(0, size);
    loop {
        if stop() {
            return Err(LOST);
        }
        let read = file.read(&mut chunk).map_err(reached)?;
        if read == 0 {
            break;
        }
        if stream.write_all(&chunk[..read]).is_err() {
            // The hub may say no (too big) and close before all of it went: its answer is still read.
            break;
        }
        sent += read as u64;
        progress(sent, size);
    }
    let _ = stream.flush();
    let mut answer = Vec::new();
    match stream.read_to_end(&mut answer) {
        Ok(_) => {}
        Err(_) if !answer.is_empty() => {}
        Err(_) => return Err(LOST),
    }
    let answer = String::from_utf8_lossy(&answer);
    let status: u16 = answer
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(LOST);
    if !(200..300).contains(&status) {
        return Err(status);
    }
    answer
        .split("\r\n\r\n")
        .nth(1)
        .and_then(|body| serde_json::from_str(body).ok())
        .ok_or(status)
}

/// A file's type by its name, as the hub keeps and gives it back.
pub fn mime_of(name: &str) -> &'static str {
    let extension = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "avif" => "image/avif",
        "heic" => "image/heic",
        "pdf" => "application/pdf",
        "txt" | "md" => "text/plain",
        "csv" => "text/csv",
        "zip" => "application/zip",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "mp4" => "video/mp4",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    }
}

/// `text` safe in a URL's query: letters, digits and `-_.~` as they are, every other byte as %XX.
fn query_escaped(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

// The answer to a phone's message: a page of the island (pages/reply.rs).

impl super::App {
    /// «Ответить» on a phone's message: the island opens on the reply page, the field typed in at once.
    pub(super) fn reply_open(&mut self, key: String, who: String, said: String) {
        use super::pages::reply::Message;
        let who = if who.is_empty() {
            super::ru::tr("Phone").into_owned()
        } else {
            who
        };
        let same = self
            .island
            .reply
            .to
            .as_ref()
            .is_some_and(|to| to.key == key);
        if !same {
            self.island.reply.field.edit.clear();
        }
        self.island.reply.to = Some(Message { key, who, said });
        self.open_on(super::pages::Kind::Reply);
        // Opened by a click, not by the pointer coming: it stays open until the pointer moves away.
        self.still_at = Self::cursor();
        self.focus_field((super::pages::Kind::Reply, 0));
    }

    pub(super) fn reply_ask(&mut self, ask: super::pages::reply::Ask) {
        use super::pages::reply::Ask;
        match ask {
            Ask::Field => {}
            Ask::Send => {
                self.reply_send();
            }
            Ask::Close => self.reply_close(),
        }
    }

    /// What the field said; whether typing in it goes on.
    pub(super) fn reply_field(&mut self, said: super::field::Said) -> bool {
        use super::field::Said;
        match said {
            Said::Enter => !self.reply_send(),
            Said::Escape => {
                self.reply_close();
                false
            }
            _ => false,
        }
    }

    /// The words go to the phone, and the island closes; false if nothing is typed.
    fn reply_send(&mut self) -> bool {
        let words = self.island.reply.field.edit.text().trim().to_owned();
        let Some(to) = self.island.reply.to.as_ref() else {
            return false;
        };
        if words.is_empty() {
            return false;
        }
        super::sync::send(
            &serde_json::json!({"t": "command", "to": "phones", "name": "reply",
            "args": {"key": to.key, "text": words}}),
        );
        self.reply_close();
        true
    }

    /// The message let go, and the island back closed (its tab gone with it).
    fn reply_close(&mut self) {
        self.island.reply.to = None;
        self.island.reply.field.edit.clear();
        self.stop_typing(true);
        self.island
            .go(&self.graphics, crate::layout::State::Closed, &self.settings);
        self.follow_ticks();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_escapes_what_a_url_cannot_hold() {
        assert_eq!(super::query_escaped("a b/ё.txt"), "a%20b%2F%D1%91.txt");
    }

    #[test]
    fn file_names_are_made_safe() {
        assert_eq!(safe_name("photo.jpg"), "photo.jpg");
        assert_eq!(safe_name("a/b\\c:d.txt"), "a_b_c_d.txt");
        assert_eq!(safe_name("  ..  "), "file");
    }

    #[test]
    fn a_taken_name_is_numbered() {
        let folder = std::env::temp_dir().join(format!("isle-free-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.txt"), b"").unwrap();
        assert_eq!(free_path(&folder, "a.txt"), folder.join("a (2).txt"));
        assert_eq!(free_path(&folder, "b.txt"), folder.join("b.txt"));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
