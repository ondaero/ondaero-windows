// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use std::cell::RefCell;
use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext5, ID2D1SvgDocument};

use super::paint;

mod lucide;

/// Every icon the island draws, by its file's name: ondaero-core's, which the GNOME extension shares.
static FILES: &[(&str, &str)] = ondaero_core::assets::ICONS;

/// The icons drawn here rather than from a file the extension ships: Settings' sections' own, in colour as
/// Windows 11's Settings has one for each.
static UNMASKED: &[(&str, &str)] = &[
    // Settings' sections, in colour, as Windows 11's Settings has its own: Isle's, drawn here.
    (
        "isle-nav-island",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 48 48"><defs><linearGradient id="f" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#A7B0BA"/><stop offset="1" stop-color="#5D6670"/></linearGradient><linearGradient id="s" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#6CC4FF"/><stop offset="1" stop-color="#1D6FE0"/></linearGradient></defs><rect x="3" y="7" width="42" height="29" rx="5" fill="url(#f)"/><rect x="5.5" y="9.5" width="37" height="24" rx="3" fill="url(#s)"/><path d="M18 9.5H30V12.5A3.5 3.5 0 0 1 26.5 16H21.5A3.5 3.5 0 0 1 18 12.5Z" fill="#0C1117"/><path d="M5.5 26L16 19L26 25L33 21L42.5 27V30.5A3 3 0 0 1 39.5 33.5H8.5A3 3 0 0 1 5.5 30.5Z" fill="#ffffff" fill-opacity="0.18"/><rect x="20" y="36" width="8" height="4.5" fill="#6E7782"/><rect x="13" y="40" width="22" height="3.5" rx="1.75" fill="#8A939E"/></svg>"##,
    ),
    (
        "isle-nav-pages",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 48 48"><defs><linearGradient id="a" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#6CC4FF"/><stop offset="1" stop-color="#2A78E4"/></linearGradient><linearGradient id="b" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#C39BFF"/><stop offset="1" stop-color="#7B4BE6"/></linearGradient><linearGradient id="c" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#7FE3A0"/><stop offset="1" stop-color="#24A85A"/></linearGradient><linearGradient id="d" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#FFC56B"/><stop offset="1" stop-color="#F0832A"/></linearGradient></defs><rect x="5" y="5" width="17" height="17" rx="5" fill="url(#a)"/><rect x="26" y="5" width="17" height="17" rx="5" fill="url(#b)"/><rect x="5" y="26" width="17" height="17" rx="5" fill="url(#c)"/><rect x="26" y="26" width="17" height="17" rx="5" fill="url(#d)"/></svg>"##,
    ),
    (
        "isle-nav-calendar",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 48 48"><defs><linearGradient id="r" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#FF7A6E"/><stop offset="1" stop-color="#E23B33"/></linearGradient><linearGradient id="p" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#FFFFFF"/><stop offset="1" stop-color="#DDE3EA"/></linearGradient></defs><rect x="5" y="9" width="38" height="34" rx="6" fill="url(#p)"/><path d="M5 15A6 6 0 0 1 11 9H37A6 6 0 0 1 43 15V19H5Z" fill="url(#r)"/><rect x="14" y="5" width="4" height="9" rx="2" fill="#6E7782"/><rect x="30" y="5" width="4" height="9" rx="2" fill="#6E7782"/><rect x="11" y="24" width="6" height="5" rx="1.5" fill="#B9C2CC"/><rect x="21" y="24" width="6" height="5" rx="1.5" fill="#B9C2CC"/><rect x="31" y="24" width="6" height="5" rx="1.5" fill="#E23B33"/><rect x="11" y="32" width="6" height="5" rx="1.5" fill="#B9C2CC"/><rect x="21" y="32" width="6" height="5" rx="1.5" fill="#B9C2CC"/><rect x="31" y="32" width="6" height="5" rx="1.5" fill="#B9C2CC"/></svg>"##,
    ),
    (
        "isle-nav-alerts",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 48 48"><defs><linearGradient id="y" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#FFD966"/><stop offset="1" stop-color="#F59E0B"/></linearGradient><linearGradient id="k" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#F2A33A"/><stop offset="1" stop-color="#C86A10"/></linearGradient></defs><path d="M24 5C16.3 5 11.5 11 11.5 18.3V25.6L8 31.6A2.1 2.1 0 0 0 9.8 34.8H38.2A2.1 2.1 0 0 0 40 31.6L36.5 25.6V18.3C36.5 11 31.7 5 24 5Z" fill="url(#y)"/><path d="M18.5 37.5A5.5 5.5 0 0 0 29.5 37.5Z" fill="url(#k)"/><path d="M16 17.5C16.6 13.6 19.3 10.6 23 10" stroke="#FFFFFF" stroke-opacity="0.55" stroke-width="2.4" stroke-linecap="round" fill="none"/></svg>"##,
    ),
    (
        "isle-nav-usage",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 48 48"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#2FBF71"/><stop offset="0.6" stop-color="#F5C542"/><stop offset="1" stop-color="#F0533F"/></linearGradient><linearGradient id="d" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#FFFFFF"/><stop offset="1" stop-color="#D3DAE2"/></linearGradient></defs><circle cx="24" cy="26" r="19" fill="url(#d)"/><path d="M11 32A13.5 13.5 0 0 1 37 32" stroke="url(#g)" stroke-width="5" stroke-linecap="round" fill="none"/><path d="M24 31L31.5 20.5" stroke="#3A4450" stroke-width="3" stroke-linecap="round"/><circle cx="24" cy="31" r="3.4" fill="#3A4450"/></svg>"##,
    ),
    (
        "isle-nav-assistant",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 48 48"><defs><linearGradient id="p" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#C7A4FF"/><stop offset="0.55" stop-color="#7C5CFF"/><stop offset="1" stop-color="#3E8BFF"/></linearGradient><linearGradient id="q" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#9FE7FF"/><stop offset="1" stop-color="#3E8BFF"/></linearGradient></defs><path d="M21 4C22.2 13.4 26.6 17.8 36 19C26.6 20.2 22.2 24.6 21 34C19.8 24.6 15.4 20.2 6 19C15.4 17.8 19.8 13.4 21 4Z" fill="url(#p)"/><path d="M36 27C36.7 31.3 38.7 33.3 43 34C38.7 34.7 36.7 36.7 36 41C35.3 36.7 33.3 34.7 29 34C33.3 33.3 35.3 31.3 36 27Z" fill="url(#q)"/></svg>"##,
    ),
    (
        "isle-nav-devices",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 48 48"><defs><linearGradient id="l" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#7FB6FF"/><stop offset="1" stop-color="#2F6FE0"/></linearGradient><linearGradient id="m" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#6FE3A8"/><stop offset="1" stop-color="#1F9E62"/></linearGradient></defs><rect x="4" y="9" width="30" height="21" rx="3" fill="url(#l)"/><rect x="7.5" y="12.5" width="23" height="14" rx="1.5" fill="#EAF2FF"/><path d="M1 33H37L35 37H3Z" fill="#9AA6B4"/><rect x="30" y="17" width="16" height="27" rx="3.5" fill="url(#m)" stroke="#FFFFFF" stroke-width="2"/><rect x="34.5" y="39" width="7" height="2" rx="1" fill="#FFFFFF"/></svg>"##,
    ),
    (
        "isle-nav-tasks",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 48 48"><defs><linearGradient id="t" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#7FD0FF"/><stop offset="1" stop-color="#2468D6"/></linearGradient></defs><rect x="5" y="5" width="38" height="38" rx="9" fill="url(#t)"/><path d="M14.5 24.5L21 31L34 17.5" stroke="#FFFFFF" stroke-width="4.6" stroke-linecap="round" stroke-linejoin="round" fill="none"/></svg>"##,
    ),
    (
        "isle-nav-about",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 48 48"><defs><linearGradient id="b" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#8FD3FF"/><stop offset="1" stop-color="#2468D6"/></linearGradient></defs><circle cx="24" cy="24" r="19" fill="url(#b)"/><circle cx="24" cy="15" r="3" fill="#FFFFFF"/><rect x="21.5" y="20.5" width="5" height="15" rx="2.5" fill="#FFFFFF"/></svg>"##,
    ),
];

/// Monochrome symbols of both native windows that ondaero-core's set lacks, with its line (1.5 of 16 units) so the two
/// stand side by side. The icon cache tints them for each theme.
macro_rules! symbol {
    ($path:literal) => {
        concat!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24"><path fill="none" stroke="#ffffff" stroke-width="2.25" stroke-linecap="round" stroke-linejoin="round" d=""##,$path,r#""/></svg>"#)
    };
}

static WINDOW_ICONS: &[(&str, &str)] = &[
    // Lucide's "ellipsis" (its dots as heavy as the set's), "maximize-2" and "minimize-2".
    (
        "isle-more",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24"><g fill="#ffffff"><circle cx="5" cy="12" r="2"/><circle cx="12" cy="12" r="2"/><circle cx="19" cy="12" r="2"/></g></svg>"##,
    ),
    (
        "isle-expand",
        symbol!("M15 3h6v6 M21 3l-7 7 M3 21l7-7 M9 21H3v-6"),
    ),
    (
        "isle-shrink",
        symbol!("M14 10l7-7 M20 10h-6V4 M3 21l7-7 M4 14h6v6"),
    ),
    (
        "isle-people",
        symbol!(
            "M2 20v-2a5 5 0 0 1 5-5h4a5 5 0 0 1 5 5v2 M13 7a4 4 0 1 1 -8 0 4 4 0 0 1 8 0 M16 3.5a4 4 0 0 1 0 7.5 M18 14a5 5 0 0 1 4 5v1"
        ),
    ),
    (
        "isle-invite",
        symbol!(
            "M2 20v-2a5 5 0 0 1 5-5h4a5 5 0 0 1 5 5v2 M13 7a4 4 0 1 1 -8 0 4 4 0 0 1 8 0 M19 6v6 M16 9h6"
        ),
    ),
    (
        "isle-member-out",
        symbol!(
            "M2 20v-2a5 5 0 0 1 5-5h4a5 5 0 0 1 5 5v2 M13 7a4 4 0 1 1 -8 0 4 4 0 0 1 8 0 M16 9h6"
        ),
    ),
    (
        "isle-board",
        symbol!("M5 3h14q2 0 2 2v14q0 2-2 2H5q-2 0-2-2V5q0-2 2-2Z M7.5 7v8 M12 7v4 M16.5 7v6"),
    ),
    (
        "isle-filter",
        symbol!(
            "M3 7h4 M11 7h10 M3 17h10 M17 17h4 M11 7a2 2 0 1 1 -4 0 2 2 0 0 1 4 0 M17 17a2 2 0 1 1 -4 0 2 2 0 0 1 4 0"
        ),
    ),
    (
        "isle-view",
        symbol!("M2 12q4.5-7 10-7t10 7q-4.5 7-10 7T2 12Z M15 12a3 3 0 1 1 -6 0 3 3 0 0 1 6 0"),
    ),
    (
        "isle-mail",
        symbol!("M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2Z M3 6l9 7 9-7"),
    ),
    (
        "isle-wallet",
        symbol!("M18 7H5a2 2 0 0 1 0-4h12v4 M3 5v13q0 3 3 3h13q2 0 2-2V9q0-2-2-2 M17 14h1"),
    ),
    (
        "isle-chat",
        symbol!("M6 3h12q3 0 3 3v9q0 3-3 3H9l-6 4V6q0-3 3-3Z M7 8h10 M7 13h6"),
    ),
    (
        "isle-list",
        symbol!("M3 6h1 M3 12h1 M3 18h1 M8 6h13 M8 12h13 M8 18h13"),
    ),
    (
        "isle-order",
        symbol!("M8 20V4 M4 8l4-4 4 4 M16 4v16 M12 16l4 4 4-4"),
    ),
    (
        "isle-group",
        symbol!(
            "M3 7V5q0-2 2-2h2 M17 3h2q2 0 2 2v2 M21 17v2q0 2-2 2h-2 M7 21H5q-2 0-2-2v-2 M7 7h7v5H7Z M10 12h7v5h-7Z"
        ),
    ),
    (
        "isle-devices",
        symbol!("M11 16H3V4h15v3 M1 20h10 M15 10h7v11h-7Z M18 18h1"),
    ),
    (
        "isle-island",
        symbol!("M5 4h14q3 0 3 3v10q0 3-3 3H5q-3 0-3-3V7q0-3 3-3Z M8 4v2q0 2 2 2h4q2 0 2-2V4"),
    ),
    (
        "isle-week",
        symbol!(
            "M5 5h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V7q0-2 2-2Z M7 3v4 M17 3v4 M3 10h18 M10 13h5l-3 5"
        ),
    ),
];

/// Names of the windows' own for what the shared set has already.
const SAME: [(&str, &str); 2] = [
    ("isle-pencil", "isle-edit-symbolic"),
    ("isle-lock", "isle-lock-symbolic"),
];

/// `name`'s SVG as Direct2D draws it.
fn file(name: &str) -> Option<&'static str> {
    if let Some((_, svg)) = lucide::ICONS.iter().find(|(file, _)| *file == name) {
        return Some(svg);
    }
    let name = SAME
        .iter()
        .find(|(ours, _)| *ours == name)
        .map_or(name, |(_, shared)| shared);
    UNMASKED
        .iter()
        .chain(WINDOW_ICONS)
        .chain(FILES)
        .find(|(file, _)| *file == name)
        .map(|(_, svg)| *svg)
}

/// The AI plans' logos (pages/usage.js's LOGOS), drawn in their own colours, as GNOME shows them.
const LOGOS: [&str; 3] = ["isle-claude", "isle-openai", "isle-agy"];

/// `svg` made 16 units square, as it is drawn (its viewBox keeps it whole).
fn squared(svg: &str) -> String {
    let mut svg = svg.to_owned();
    if let Some(start) = svg.find("<svg")
        && let Some(length) = svg[start..].find('>')
    {
        let mut tag = svg[start..start + length].to_owned();
        for name in [" width=\"", " height=\""] {
            if let Some(at) = tag.find(name)
                && let Some(end) = tag[at + name.len()..].find('"')
            {
                tag.replace_range(at + name.len()..at + name.len() + end, "16");
            }
        }
        svg.replace_range(start..start + length, &tag);
    }
    svg
}

/// A logo as Direct2D's SVG can draw it: what it masks or blurs left out, Direct2D's SVG having neither: Antigravity's
/// mark is then its shape in its own blue.
fn drawable(svg: &str) -> String {
    let mut svg = squared(svg);
    for (open, close) in [("<mask", "</mask>"), ("<defs", "</defs>")] {
        while let Some(at) = svg.find(open) {
            let Some(length) = svg[at..].find(close) else {
                break;
            };
            svg.replace_range(at..at + length + close.len(), "");
        }
    }
    // A masked group, with every group inside it.
    while let Some(at) = svg.find("<g mask=") {
        let mut depth = 0;
        let mut end = None;
        let mut i = at;
        while i < svg.len() {
            let rest = &svg[i..];
            if rest.starts_with("</g>") {
                depth -= 1;
                if depth == 0 {
                    end = Some(i + 4);
                    break;
                }
                i += 4;
            } else if rest.starts_with("<g ") || rest.starts_with("<g>") {
                depth += 1;
                i += 2;
            } else {
                i += rest.chars().next().map_or(1, char::len_utf8);
            }
        }
        match end {
            Some(end) => svg.replace_range(at..end, ""),
            None => break,
        }
    }
    svg
}

/// `name`'s SVG, its white lines white whatever they are in the file: 16 units square, as it is asked to be drawn.
fn white(name: &str) -> Option<String> {
    let svg = file(name)?;
    Some(paint::white_svg(&if LOGOS.contains(&name) {
        drawable(svg)
    } else {
        squared(svg)
    }))
}

/// The documents read so far, on the island's device.
#[derive(Default)]
pub struct Icons {
    read: RefCell<HashMap<&'static str, ID2D1SvgDocument>>,
    /// Those drawn in a colour of their own (a green timer, a red warning), by name and colour.
    colored: RefCell<HashMap<(&'static str, u32), ID2D1SvgDocument>>,
}

/// The coloured documents kept at most: the colours are a few (the timer's phases, a call's green and red, the
/// alerts' tones), but nothing keeps growing unseen.
const MOST_COLORED: usize = 64;

impl Icons {
    /// Those of the windows: one set with the island's.
    pub fn window() -> Self {
        Self::default()
    }

    /// The documents dropped: the device they were read on is gone (graphics.rs's `recover`).
    pub fn forget(&self) {
        self.read.borrow_mut().clear();
        self.colored.borrow_mut().clear();
    }

    /// `name`'s document (its file's name without ".svg"), read on first use.
    pub fn get(
        &self,
        context: &ID2D1DeviceContext5,
        name: &'static str,
    ) -> Option<ID2D1SvgDocument> {
        if let Some(document) = self.read.borrow().get(name) {
            return Some(document.clone());
        }
        let svg = file(name)?;
        // Settings' sections' own icons, in colour: as they are, their gradients and all.
        let svg = if name.starts_with("isle-nav-") {
            svg.to_owned()
        } else if LOGOS.contains(&name) {
            drawable(svg)
        } else {
            white(name)?
        };
        let document = paint::icon(context, &svg, 16.0).ok()?;
        self.read.borrow_mut().insert(name, document.clone());
        Some(document)
    }

    /// Draws `name` `size` pixels square with its top left at (`x`, `y`), at `opacity`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        context: &ID2D1DeviceContext5,
        name: &'static str,
        x: f64,
        y: f64,
        size: f64,
        opacity: f64,
    ) {
        // On the island under a contrast theme, its white lines in the theme's text colour.
        let white = !name.starts_with("isle-nav-") && !LOGOS.contains(&name);
        if white && paint::shown(paint::WHITE) != paint::WHITE {
            self.draw_colored(context, name, x, y, size, opacity, [1.0; 3]);
            return;
        }
        if let Some(icon) = self.get(context, name) {
            paint::draw_icon(context, &icon, x, y, size, opacity);
        }
    }

    /// Draws `name` in `rgb` (its file's white lines in that colour).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_colored(
        &self,
        context: &ID2D1DeviceContext5,
        name: &'static str,
        x: f64,
        y: f64,
        size: f64,
        opacity: f64,
        rgb: [f64; 3],
    ) {
        let shown = paint::shown(paint::color(rgb[0], rgb[1], rgb[2], 1.0));
        let rgb = [shown.r, shown.g, shown.b].map(f64::from);
        let [r, g, b] = rgb.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u32);
        let key = (name, r << 16 | g << 8 | b);
        let kept = self.colored.borrow().get(&key).cloned();
        let document = kept.or_else(|| {
            let svg = white(name)?.replace("#ffffff", &format!("#{:06x}", key.1));
            let document = paint::icon(context, &svg, 16.0).ok()?;
            let mut colored = self.colored.borrow_mut();
            if colored.len() >= MOST_COLORED {
                colored.clear();
            }
            colored.insert(key, document.clone());
            Some(document)
        });
        if let Some(document) = document {
            paint::draw_icon(context, &document, x, y, size, opacity);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An icon is drawn by its 16 units: a larger one in any colour would stand over the words beside it.
    #[test]
    fn every_icon_is_16_units_square_in_any_colour() {
        let names = lucide::ICONS
            .iter()
            .chain(UNMASKED)
            .chain(WINDOW_ICONS)
            .chain(FILES)
            .map(|(name, _)| *name)
            .filter(|name| !name.starts_with("isle-nav-"));
        for name in names {
            let svg = white(name).unwrap();
            let tag = &svg[svg.find("<svg").unwrap()..];
            let tag = &tag[..tag.find('>').unwrap()];
            for side in [" width=\"16\"", " height=\"16\""] {
                assert!(tag.contains(side), "{name}: {tag}");
            }
        }
    }

    #[test]
    fn the_windows_own_symbols_are_drawn_with_the_sets_line() {
        for (name, svg) in WINDOW_ICONS {
            assert!(!FILES.iter().any(|(shared, _)| shared == name), "{name}");
            assert!(svg.contains(r#"stroke-width="2.25""#) || *name == "isle-more");
        }
        for name in [
            "isle-pencil",
            "isle-lock",
            "isle-more",
            "isle-expand",
            "isle-shrink",
        ] {
            assert!(file(name).is_some(), "{name}");
        }
        for (name, svg) in lucide::ICONS {
            assert!(svg.contains(r#"stroke-width="1.75""#) || *name == "isle-mark");
            assert!(!svg.contains("currentColor"), "{name}");
        }
    }
}
