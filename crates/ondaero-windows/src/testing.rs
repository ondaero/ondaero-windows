// SPDX-License-Identifier: GPL-3.0-or-later

//! What several tests share.

use std::time::Duration;

/// How long this thread has worked: what a test times its own work by. Other tests and programs on a busy computer
/// take none of it, as they do of a clock's time.
#[cfg(windows)]
pub fn worked() -> Duration {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
    let [mut made, mut ended, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: this thread's own handle, and four places to write to.
    unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &mut made,
            &mut ended,
            &mut kernel,
            &mut user,
        )
        .unwrap();
    }
    let ticks =
        |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
}

/// Elsewhere (the tests run on Linux too), by the clock.
#[cfg(not(windows))]
pub fn worked() -> Duration {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed()
}
