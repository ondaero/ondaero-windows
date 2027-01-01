// SPDX-License-Identifier: GPL-3.0-or-later

//! A finger on Ondaero's window: dragged over a page it moves the page, as everywhere in Windows, instead of carrying
//! off the task under it. A tap is a click and a press held is the other button (a task's menu), by Windows' own hand.

use windows::Win32::Foundation::{HWND, LPARAM, POINT};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::Touch::{
    CloseGestureInfoHandle, GESTURECONFIG, GESTUREINFO, GESTURENOTIFYSTRUCT, GID_PAN,
    GetGestureInfo, HGESTUREINFO, SetGestureConfig,
};

// WinUser.h's, which the `windows` crate leaves out.
const GC_PAN: u32 = 0x01;
const GC_PAN_WITH_SINGLE_FINGER_VERTICALLY: u32 = 0x02;
const GC_PAN_WITH_SINGLE_FINGER_HORIZONTALLY: u32 = 0x04;
const GC_PAN_WITH_INERTIA: u32 = 0x10;

const GF_BEGIN: u32 = 1;

/// Where a drag by a finger has come to (in the window), from where it was told last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pan {
    pub begins: bool,
    pub at: (i32, i32),
    /// How far the page goes with it.
    pub by: (i32, i32),
}

/// The finger's last place.
#[derive(Debug, Default)]
pub struct Finger(Option<(i32, i32)>);

impl Finger {
    fn to(&mut self, at: (i32, i32), begins: bool) -> Pan {
        let last = self.0.filter(|_| !begins).unwrap_or(at);
        self.0 = Some(at);
        Pan {
            begins,
            at,
            by: (at.0 - last.0, at.1 - last.1),
        }
    }

    /// `WM_GESTURE`: a page dragged; none for any other gesture, which Windows answers itself.
    pub fn gesture(&mut self, hwnd: HWND, lparam: LPARAM) -> Option<Pan> {
        let handle = HGESTUREINFO(lparam.0 as *mut _);
        let mut info = GESTUREINFO {
            cbSize: size_of::<GESTUREINFO>() as u32,
            ..Default::default()
        };
        unsafe { GetGestureInfo(handle, &mut info) }.ok()?;
        if info.dwID != GID_PAN.0 {
            return None;
        }
        let at = inside(hwnd, info.ptsLocation.x, info.ptsLocation.y);
        let _ = unsafe { CloseGestureInfoHandle(handle) };
        Some(self.to(at, info.dwFlags & GF_BEGIN != 0))
    }
}

fn inside(hwnd: HWND, x: i16, y: i16) -> (i32, i32) {
    let mut at = POINT {
        x: i32::from(x),
        y: i32::from(y),
    };
    let _ = unsafe { ScreenToClient(hwnd, &mut at) };
    (at.x, at.y)
}

/// `WM_GESTURENOTIFY`: where a finger came down.
pub fn down(hwnd: HWND, lparam: LPARAM) -> (i32, i32) {
    let told = unsafe { &*(lparam.0 as *const GESTURENOTIFYSTRUCT) };
    inside(hwnd, told.ptsLocation.x, told.ptsLocation.y)
}

/// Whether this finger moves the page, or what it is on (a scroll bar, a slider).
pub fn pans(hwnd: HWND, page: bool) {
    let all = GC_PAN
        | GC_PAN_WITH_SINGLE_FINGER_VERTICALLY
        | GC_PAN_WITH_SINGLE_FINGER_HORIZONTALLY
        | GC_PAN_WITH_INERTIA;
    let config = GESTURECONFIG {
        dwID: GID_PAN,
        dwWant: if page { all } else { 0 },
        dwBlock: if page { 0 } else { all },
    };
    let _ = unsafe { SetGestureConfig(hwnd, 0, &[config], size_of::<GESTURECONFIG>() as u32) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_goes_as_far_as_the_finger() {
        let mut finger = Finger::default();
        // Another drag may have ended elsewhere.
        finger.to((500, 500), true);
        assert_eq!(finger.to((100, 300), true).by, (0, 0));
        assert_eq!(finger.to((98, 260), false).by, (-2, -40));
        assert_eq!(finger.to((98, 290), false).by, (0, 30));
    }
}
