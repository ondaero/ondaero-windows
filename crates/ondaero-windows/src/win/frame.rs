// SPDX-License-Identifier: GPL-3.0-or-later

//! The frame of Ondaero's window: no title bar of Windows' own, so that the island hangs from the window's very top
//! edge, and its minimize, maximize and close drawn beside it. Windows still does what it does with a frame: it is
//! moved by the free part of its top, resized at its edges, snapped from the maximize button, and has its menu.

use std::sync::atomic::{AtomicU32, Ordering};

use windows::UI::Composition::{
    CompositionDrawingSurface, CompositionStretch, ContainerVisual, SpriteVisual,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext5;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ScreenToClient,
};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetClientRect, GetWindowRect, HTCAPTION, HTCLIENT, HTCLOSE, HTMAXBUTTON,
    HTMINBUTTON, HTTOP, HTTOPLEFT, HTTOPRIGHT, IsIconic, IsZoomed, NCCALCSIZE_PARAMS, PostMessageW,
    SC_CLOSE, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE, SM_CXPADDEDBORDER, SM_CYSIZEFRAME,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    WM_NCCALCSIZE, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP,
    WM_NCMOUSELEAVE, WM_NCMOUSEMOVE, WM_SYSCOMMAND,
};
use windows::core::Result;
use windows_numerics::{Vector2, Vector3};

use super::graphics::Graphics;
use super::nav;
use super::paint::{self, color};
use super::settings_window::high_contrast;

/// One button, and the room the three take at the window's top right (pixels at 96 DPI).
pub const BUTTON: (f64, f64) = (46.0, 32.0);
pub const ROOM: f64 = 3.0 * BUTTON.0;
/// The window's top edge, which resizes it.
const EDGE: f64 = 6.0;

const BUTTONS: [u32; 3] = [HTMINBUTTON, HTMAXBUTTON, HTCLOSE];

/// How large the window's contents are, in hundredths of Windows' own size (Settings' Size).
static ZOOM: AtomicU32 = AtomicU32::new(100);

pub fn set_zoom(percent: u32) {
    ZOOM.store(percent, Ordering::Relaxed);
}

/// What everything in the window is drawn at: its display's scale, and the size chosen in Settings.
pub fn scale(hwnd: HWND) -> f64 {
    let dpi = f64::from(unsafe { GetDpiForWindow(hwnd) }.max(96)) / 96.0;
    dpi * f64::from(ZOOM.load(Ordering::Relaxed)) / 100.0
}

/// The least a window may be made, `size` at scale 1: never more than its display's work area.
pub fn least(hwnd: HWND, size: (f64, f64)) -> POINT {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work = unsafe {
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
        info.rcWork
    };
    let s = scale(hwnd);
    let most = |want: f64, room: i32| {
        if room > 0 {
            (want as i32).min(room)
        } else {
            want as i32
        }
    };
    POINT {
        x: most(size.0 * s, work.right - work.left),
        y: most(size.1 * s, work.bottom - work.top),
    }
}

/// The window made as large as its contents need, whole on its display; maximized, it stays as it is.
pub fn make_room(hwnd: HWND, size: (f64, f64)) {
    let least = least(hwnd, size);
    let mut r = RECT::default();
    unsafe {
        if IsZoomed(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || GetWindowRect(hwnd, &mut r).is_err()
            || (r.right - r.left >= least.x && r.bottom - r.top >= least.y)
        {
            return;
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info);
        let work = info.rcWork;
        let (w, h) = (
            (r.right - r.left).max(least.x),
            (r.bottom - r.top).max(least.y),
        );
        let _ = SetWindowPos(
            hwnd,
            None,
            r.left.min(work.right - w).max(work.left),
            r.top.min(work.bottom - h).max(work.top),
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// The buttons' places in a window `width` wide.
fn places(width: f64, s: f64) -> [[f64; 4]; 3] {
    std::array::from_fn(|i| {
        let from = width - (3 - i) as f64 * BUTTON.0 * s;
        [from, 0.0, BUTTON.0 * s, BUTTON.1 * s]
    })
}

/// What of the frame (`x`, `y`) of a window `width` wide is on: a button, or the edge that resizes it (none while
/// it is maximized).
fn part(x: f64, y: f64, width: f64, s: f64, zoomed: bool) -> Option<u32> {
    if y < 0.0 || x < 0.0 || x >= width {
        return None;
    }
    if !zoomed && y < EDGE * s {
        let corner = 2.0 * EDGE * s;
        return Some(if x < corner {
            HTTOPLEFT
        } else if x >= width - corner {
            HTTOPRIGHT
        } else {
            HTTOP
        });
    }
    places(width, s)
        .iter()
        .position(|r| x >= r[0] && x < r[0] + r[2] && y < r[3])
        .map(|i| BUTTONS[i])
}

/// The window's client area up to its top edge: its title bar gone, its other edges as Windows has them.
pub fn calc(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let top = unsafe { (*(lparam.0 as *const NCCALCSIZE_PARAMS)).rgrc[0].top };
    let answer = unsafe { DefWindowProcW(hwnd, WM_NCCALCSIZE, wparam, lparam) };
    // Maximized, the window's edges are past the screen's.
    let hidden = if unsafe { IsZoomed(hwnd) }.as_bool() {
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        unsafe {
            GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi)
                + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
        }
    } else {
        0
    };
    unsafe { (*(lparam.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0].top = top + hidden };
    answer
}

/// The frame asked for anew, once the window is made.
pub fn apply(hwnd: HWND) {
    let flags = SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    unsafe {
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, flags);
    }
}

fn width(hwnd: HWND) -> f64 {
    let mut rect = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rect);
    }
    f64::from(rect.right)
}

/// What of the window is under the pointer. `free` says whether a point of the page is the frame's (nothing to press
/// there, at its top): it moves the window.
pub fn hit(
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
    free: impl FnOnce(f64, f64) -> bool,
) -> LRESULT {
    let own = unsafe { DefWindowProcW(hwnd, WM_NCHITTEST, wparam, lparam) };
    // The other edges are Windows' own.
    if own.0 != HTCLIENT as isize {
        return own;
    }
    let mut at = POINT {
        x: i32::from(lparam.0 as i16),
        y: i32::from((lparam.0 >> 16) as i16),
    };
    unsafe {
        let _ = ScreenToClient(hwnd, &mut at);
    }
    let (x, y) = (f64::from(at.x), f64::from(at.y));
    let zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
    LRESULT(match part(x, y, width(hwnd), scale(hwnd), zoomed) {
        Some(part) => part as isize,
        None if free(x, y) => HTCAPTION as isize,
        None => HTCLIENT as isize,
    })
}

/// The buttons, in a visual of their own over the page.
pub struct Frame {
    hwnd: HWND,
    visual: SpriteVisual,
    surface: CompositionDrawingSurface,
    size: (u32, u32),
    hover: Option<u32>,
    pressed: Option<u32>,
}

impl Frame {
    pub fn new(hwnd: HWND, graphics: &Graphics, root: &ContainerVisual) -> Result<Self> {
        let surface = graphics.surface(1, 1)?;
        let visual = graphics.compositor.CreateSpriteVisual()?;
        let brush = graphics
            .compositor
            .CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        visual.SetBrush(&brush)?;
        root.Children()?.InsertAtTop(&visual)?;
        let mut frame = Self {
            hwnd,
            visual,
            surface,
            size: (1, 1),
            hover: None,
            pressed: None,
        };
        frame.update(graphics)?;
        Ok(frame)
    }

    /// The buttons at the window's size, scale and colours as they are now.
    pub fn update(&mut self, graphics: &Graphics) -> Result<()> {
        let s = scale(self.hwnd);
        let size = ((ROOM * s).ceil() as u32, (BUTTON.1 * s).ceil() as u32);
        if size != self.size {
            self.size = size;
            graphics.resize(&self.surface, size.0, size.1)?;
            self.visual.SetSize(Vector2 {
                x: size.0 as f32,
                y: size.1 as f32,
            })?;
        }
        self.visual.SetOffset(Vector3 {
            x: (width(self.hwnd) - f64::from(size.0)) as f32,
            y: 0.0,
            z: 0.0,
        })?;
        let zoomed = unsafe { IsZoomed(self.hwnd) }.as_bool();
        let lit = self.hover.map(|part| (part, self.pressed == Some(part)));
        graphics.draw(&self.surface, |c| {
            draw(c, f64::from(size.0), s, zoomed, lit);
        })
    }

    /// A message of the frame's: its answer if it is the buttons', the rest is Windows'.
    pub fn message(
        &mut self,
        graphics: &Graphics,
        message: u32,
        wparam: WPARAM,
    ) -> Option<LRESULT> {
        let part = Some(wparam.0 as u32).filter(|part| BUTTONS.contains(part));
        match message {
            WM_NCMOUSEMOVE => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_NONCLIENT,
                    hwndTrack: self.hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut track);
                }
                self.light(graphics, part);
                None
            }
            WM_NCMOUSELEAVE => {
                self.pressed = None;
                self.light(graphics, None);
                None
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
                self.pressed = part;
                let _ = self.update(graphics);
                part.map(|_| LRESULT(0))
            }
            WM_NCLBUTTONUP => {
                let pressed = self.pressed.take();
                let _ = self.update(graphics);
                let part = part?;
                if pressed == Some(part) {
                    let command = match part {
                        HTMINBUTTON => SC_MINIMIZE,
                        HTMAXBUTTON if unsafe { IsZoomed(self.hwnd) }.as_bool() => SC_RESTORE,
                        HTMAXBUTTON => SC_MAXIMIZE,
                        _ => SC_CLOSE,
                    };
                    let command = WPARAM(command as usize);
                    unsafe {
                        let _ = PostMessageW(Some(self.hwnd), WM_SYSCOMMAND, command, LPARAM(0));
                    }
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn light(&mut self, graphics: &Graphics, part: Option<u32>) {
        if self.hover != part {
            self.hover = part;
            let _ = self.update(graphics);
        }
    }
}

/// The three buttons ending at `right`; `lit`: the one under the pointer, and whether it is pressed.
pub fn draw(c: &ID2D1DeviceContext5, right: f64, s: f64, zoomed: bool, lit: Option<(u32, bool)>) {
    let ui = nav::window_colors(nav::dark());
    let contrast = high_contrast();
    for (r, part) in places(right, s).into_iter().zip(BUTTONS) {
        let pressed = lit.filter(|(lit, _)| *lit == part).map(|(_, p)| p);
        let ink = match pressed {
            Some(_) if contrast => ui.on_accent,
            Some(_) if part == HTCLOSE => paint::WHITE,
            _ => ui.text,
        };
        if let Some(pressed) = pressed {
            let mut fill = if contrast {
                ui.accent
            } else if part == HTCLOSE {
                color(0.769, 0.169, 0.110, 1.0)
            } else {
                D2D1_COLOR_F { a: 0.08, ..ui.text }
            };
            if pressed {
                fill.a *= 0.7;
            }
            let _ = paint::pill(c, r[0], r[1], r[2], r[3], 0.0, fill);
        }
        // Ten pixels in the middle, their lines on whole ones.
        let line = paint::line(s);
        let d = (10.0 * s).round();
        let (x, y) = (
            (r[0] + (r[2] - d) / 2.0).round(),
            (r[1] + (r[3] - d) / 2.0).round(),
        );
        let bar = |x: f64, y: f64, w: f64, h: f64| {
            let _ = paint::pill(c, x, y, w, h, 0.0, ink);
        };
        match part {
            HTMINBUTTON => bar(x, y + (d / 2.0).floor(), d, line),
            HTMAXBUTTON if zoomed => {
                let step = (2.0 * s).round();
                let front = [x, y + step, d - step, d - step];
                let _ = paint::outline_pill(c, front, s, ink, line);
                // The one behind it: its top and its right side.
                bar(x + step, y, d - step, line);
                bar(x + d - line, y, line, d - step);
            }
            HTMAXBUTTON => {
                let _ = paint::outline_pill(c, [x, y, d, d], s, ink, line);
            }
            _ => unsafe {
                if let Ok(brush) = paint::solid(c, ink) {
                    let at = |x: f64, y: f64| Vector2 {
                        x: x as f32,
                        y: y as f32,
                    };
                    c.DrawLine(at(x, y), at(x + d, y + d), &brush, line as f32, None);
                    c.DrawLine(at(x + d, y), at(x, y + d), &brush, line as f32, None);
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buttons_and_the_top_edge_are_where_they_are_drawn() {
        for s in [1.0, 1.5, 2.0] {
            let width = 1000.0 * s;
            let r = places(width, s);
            assert_eq!(r[2][0] + r[2][2], width);
            assert_eq!(r[0][0], width - ROOM * s);
            for (r, button) in r.iter().zip(BUTTONS) {
                let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
                assert_eq!(part(x, y, width, s, false), Some(button));
                // Maximized, a throw to the very top still presses; else the edge resizes.
                assert_eq!(part(x, 0.0, width, s, true), Some(button));
            }
            assert_eq!(part(500.0 * s, 1.0, width, s, false), Some(HTTOP));
            assert_eq!(part(1.0, 1.0, width, s, false), Some(HTTOPLEFT));
            assert_eq!(part(width - 1.0, 1.0, width, s, false), Some(HTTOPRIGHT));
            // Under the buttons, and left of them, the page.
            assert_eq!(part(width - 10.0, 33.0 * s, width, s, false), None);
            let beside = width - (ROOM + 1.0) * s;
            assert_eq!(part(beside, 20.0 * s, width, s, false), None);
        }
    }
}
