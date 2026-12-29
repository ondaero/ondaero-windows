// SPDX-License-Identifier: GPL-3.0-or-later

//! Starts Claude Code or Codex for a task in a window of its own (`handoff.rs` says what of it is kept), and tells the
//! island when that window closes. Nothing of the program is read or typed for the person: it asks in its window, and
//! its hooks ask on the island as they do for any other.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Mutex, PoisonError};

use ondaero_assistant::provider::Provider;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{
    GetProcessTimes, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::agents::Agent;
use crate::ai::{self, Launch};
use crate::handoff::{self, Run, Store};

/// Its window is one of its own.
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

/// The island's window, told when an agent's closes.
static ISLAND: AtomicIsize = AtomicIsize::new(0);
/// Whether each agent has Ondaero's hook: without it Ondaero does not hear that it is done.
static HOOKED: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
static STORE: Mutex<Option<Store>> = Mutex::new(None);

pub fn folder() -> PathBuf {
    super::paths::local().join("handoffs")
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

/// The runs, read from the disk the first time.
pub fn with<T>(use_it: impl FnOnce(&mut Store) -> T) -> T {
    let mut store = STORE.lock().unwrap_or_else(PoisonError::into_inner);
    use_it(store.get_or_insert_with(|| Store::open(folder(), now_ms())))
}

/// Ondaero started: agents still at work from before are watched again.
pub fn start(island: HWND) {
    ISLAND.store(island.0 as isize, Ordering::Relaxed);
    let open: Vec<(u32, u64)> = with(|store| {
        store
            .runs()
            .iter()
            .filter(|run| open(run))
            .map(|run| (run.pid, run.began))
            .collect()
    });
    for (pid, began) in open {
        watch(pid, began);
    }
}

pub fn set_hooked(hooked: [bool; 2]) {
    for (kept, now) in HOOKED.iter().zip(hooked) {
        kept.store(now, Ordering::Relaxed);
    }
}

pub fn hooked(agent: Agent) -> bool {
    HOOKED[agent as usize].load(Ordering::Relaxed)
}

/// What is known of an agent's program on this computer, as last looked for (never waits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ready {
    pub installed: bool,
    pub signed_in: bool,
}

fn provider(agent: Agent) -> Provider {
    match agent {
        Agent::Claude => Provider::Claude,
        Agent::Codex => Provider::Codex,
    }
}

pub fn ready(agent: Agent) -> Ready {
    ai::lookup::last_looked()
        .into_iter()
        .find(|(found, _)| found.provider == provider(agent))
        .map_or(
            Ready {
                installed: false,
                signed_in: false,
            },
            |(found, launch)| Ready {
                installed: launch.is_some(),
                signed_in: found.signed_in,
            },
        )
}

fn launch(agent: Agent) -> Option<Launch> {
    ai::lookup::last_looked()
        .into_iter()
        .find(|(found, _)| found.provider == provider(agent))
        .and_then(|(_, launch)| launch)
}

/// Why it cannot run in `folder`, in a line for the dialog.
pub fn refused(folder: &Path) -> Option<&'static str> {
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default();
    if super::paths::network(folder) {
        return None;
    }
    handoff::refused(folder, &home, Path::is_dir)
}

/// Starts `agent` on a task: `told` is all it is told. `list` keeps the folder for its next task.
pub fn give(
    task: &str,
    list: &str,
    agent: Agent,
    folder: &Path,
    told: &str,
) -> Result<(), &'static str> {
    let launch = launch(agent).ok_or("It is not on this computer")?;
    give_with(&launch, task, list, agent, folder, told)
}

fn give_with(
    launch: &Launch,
    task: &str,
    list: &str,
    agent: Agent,
    folder: &Path,
    told: &str,
) -> Result<(), &'static str> {
    if with(|store| store.of(task).is_some_and(open_and_working)) {
        return Err("It is being worked on already");
    }
    // Two agents in one folder would write over each other.
    if with(|store| {
        store
            .runs()
            .iter()
            .any(|run| run.folder == folder && open_and_working(run))
    }) {
        return Err("Another agent is at work in this folder. Wait for it or choose another");
    }
    let id = format!("{:x}{:08x}", now_ms(), std::process::id());
    let (pid, began) = spawn(launch, &id, folder, &handoff::arguments(agent, told, None))?;
    with(|store| {
        store.add(
            Run {
                id,
                task: task.to_owned(),
                agent: agent.id().to_owned(),
                folder: folder.to_owned(),
                started_ms: now_ms(),
                pid,
                began,
                ..Run::default()
            },
            list,
        );
    });
    watch(pid, began);
    Ok(())
}

/// The task's conversation opened again, to go on with it.
pub fn go_on(task: &str) -> Result<(), &'static str> {
    let run = with(|store| store.of(task).cloned()).ok_or("It is not on this computer")?;
    if open(&run) {
        return Err("Its window is open already");
    }
    if !handoff::is_session(&run.session) {
        return Err("It could not be started");
    }
    if let Some(why) = refused(&run.folder) {
        return Err(why);
    }
    let launch = launch(run.agent()).ok_or("It is not on this computer")?;
    let arguments = handoff::arguments(run.agent(), "", Some(&run.session));
    let (pid, began) = spawn(&launch, &run.id, &run.folder, &arguments)?;
    with(|store| store.change(task, |run| (run.pid, run.began) = (pid, began)));
    watch(pid, began);
    Ok(())
}

fn open_and_working(run: &Run) -> bool {
    run.said.is_empty() && open(run)
}

fn spawn(
    launch: &Launch,
    run: &str,
    folder: &Path,
    arguments: &[String],
) -> Result<(u32, u64), &'static str> {
    let child = Command::new(&launch.program)
        .args(&launch.before)
        .args(arguments)
        .current_dir(folder)
        .env(handoff::VARIABLE, run)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map_err(|_| "It could not be started")?;
    let began = began(child.id()).unwrap_or_default();
    Ok((child.id(), began))
}

struct Process(HANDLE);

impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn process(pid: u32) -> Option<Process> {
    if pid == 0 {
        return None;
    }
    unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            pid,
        )
    }
    .ok()
    .map(Process)
}

fn began_of(process: &Process) -> Option<u64> {
    let mut times = [FILETIME::default(); 4];
    let [created, exited, kernel, user] = &mut times;
    unsafe { GetProcessTimes(process.0, created, exited, kernel, user) }.ok()?;
    Some(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
}

fn began(pid: u32) -> Option<u64> {
    process(pid).and_then(|process| began_of(&process))
}

/// Whether the run's window is still open.
pub fn open(run: &Run) -> bool {
    process(run.pid).is_some_and(|process| {
        began_of(&process) == Some(run.began) && unsafe { WaitForSingleObject(process.0, 0) }.0 != 0
    })
}

/// Tells the island once the process is gone.
fn watch(pid: u32, began: u64) {
    let _ = std::thread::Builder::new()
        .name("isle-handoff".into())
        .stack_size(64 * 1024)
        .spawn(move || {
            if let Some(process) = process(pid).filter(|p| began_of(p) == Some(began)) {
                unsafe {
                    WaitForSingleObject(process.0, INFINITE);
                }
            }
            let island = ISLAND.load(Ordering::Relaxed);
            if island != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(island as *mut _)),
                        super::agents::MESSAGE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        });
}
