// SPDX-License-Identifier: GPL-3.0-or-later

//! The catalogue of the window's shared parts, for tests only: each part in every state it has, dark, light and in
//! high contrast, drawn to pictures (`parts-<part>-<shade>-<percent>.bmp`). docs/design.md says when to use each; what
//! is drawn here and what is said there are kept the same by a test. `packaging/windows/Looks.ps1` compares the
//! pictures with the ones kept before a change.

use std::path::Path;

use super::super::graphics::pictures;
use super::super::icons::Icons;
use super::super::settings_window::tests::hidden;
use super::blocks::{self, Go, RailItem};
use super::*;

type Draw = Box<dyn Fn(&Ink, [f64; 4])>;

struct Part {
    name: &'static str,
    /// Cells in a row, and a cell's width and height; its state's name stands over it.
    grid: (usize, f64, f64),
    /// Each state and how it is drawn. No two of a part may look the same.
    states: Vec<(String, Draw)>,
}

const LABEL: f64 = 22.0;
const GAP: f64 = 20.0;

const REST: State = State {
    selected: false,
    hover: false,
    pressed: false,
    focus: false,
};
const HOVER: State = State {
    hover: true,
    ..REST
};
const PRESSED: State = State {
    pressed: true,
    ..REST
};
const FOCUS: State = State {
    focus: true,
    ..REST
};
const CHOSEN: State = State {
    selected: true,
    ..REST
};
const WAYS: [(&str, State); 4] = [
    ("at rest", REST),
    ("under the pointer", HOVER),
    ("pressed", PRESSED),
    ("keyboard", FOCUS),
];

/// `ink` as what cannot be pressed now is drawn.
fn waiting<'a>(ink: &Ink<'a>) -> Ink<'a> {
    Ink {
        ui: ink.ui.greyed(),
        ..*ink
    }
}

/// The height `tall` in the middle of `r`, a little in from its left.
fn row(r: [f64; 4], tall: f64) -> [f64; 4] {
    [r[0], r[1] + (r[3] - tall) / 2.0, r[2], tall]
}

fn state(words: impl Into<String>, draw: impl Fn(&Ink, [f64; 4]) + 'static) -> (String, Draw) {
    (words.into(), Box::new(draw))
}

fn parts() -> Vec<Part> {
    let mut parts = Vec::new();

    let mut states = Vec::new();
    for (kind, name) in [
        (Push::Primary, "Primary"),
        (Push::Plain, "Plain"),
        (Push::Quiet, "Quiet"),
        (Push::Danger, "Danger"),
    ] {
        let button = move |p: &Ink, r: [f64; 4], now| {
            let words = if kind == Push::Danger {
                "Delete"
            } else {
                "Add list"
            };
            let icon = (kind == Push::Plain).then_some("isle-plus-symbolic");
            let at = [
                r[0],
                r[1] + 2.0 * p.s,
                p.capsule_width(icon.is_some(), words),
                CONTROL * p.s,
            ];
            p.capsule(at, kind, icon, words, now);
        };
        for (way, now) in WAYS {
            states.push(state(format!("{name}, {way}"), move |p, r| {
                button(p, r, now)
            }));
        }
        states.push(state(format!("{name}, waits"), move |p, r| {
            button(&waiting(p), r, REST);
        }));
    }
    states.push(state("words too long", |p, r| {
        p.capsule(
            row(r, CONTROL * p.s),
            Push::Plain,
            None,
            "Move everything to another list",
            REST,
        );
    }));
    parts.push(Part {
        name: "parts-buttons",
        grid: (5, 180.0, 44.0),
        states,
    });

    let states = WAYS.map(|(way, now)| {
        state(way, move |p, r| {
            let side = CONTROL * p.s;
            p.button([r[0], r[1] + 2.0 * p.s, side, side], "isle-more", now);
        })
    });
    parts.push(Part {
        name: "parts-round",
        grid: (4, 180.0, 44.0),
        states: states.into(),
    });

    let mut states = Vec::new();
    for on in [false, true] {
        let name = if on { "On" } else { "Off" };
        for (way, now) in WAYS {
            // A done tick and a switch that is on have nothing more to say under the pointer.
            if now == FOCUS || !on && now != PRESSED {
                states.push(state(format!("Tick {name}, {way}"), move |p, r| {
                    p.tick((r[0] + 12.0 * p.s, r[1] + r[3] / 2.0), on, now);
                }));
            }
            if now != FOCUS && !(on && now == HOVER) {
                states.push(state(format!("Switch {name}, {way}"), move |p, r| {
                    let at = (r[0] + SWITCH.0 * p.s, r[1] + r[3] / 2.0);
                    switch(p.c, at, on, now, &p.ui, p.s);
                }));
            }
        }
        states.push(state(format!("Switch {name}, waits"), move |p, r| {
            let at = (r[0] + SWITCH.0 * p.s, r[1] + r[3] / 2.0);
            switch(p.c, at, on, REST, &waiting(p).ui, p.s);
        }));
    }
    states.push(state("Tick On", |p, r| {
        p.tick((r[0] + 12.0 * p.s, r[1] + r[3] / 2.0), true, REST);
    }));
    for (name, now) in [
        ("Choice, at rest", REST),
        ("Choice, under the pointer", HOVER),
        ("Choice, chosen", CHOSEN),
    ] {
        states.push(state(name, move |p, r| {
            let at = row([r[0], r[1], 110.0 * p.s, r[3]], CONTROL * p.s);
            let ink = lit(p.c, at, RADIUS * p.s, now, &p.ui, p.s);
            p.words("Weekly", &p.f.body, at[0] + 14.0 * p.s, at, ink, at[2]);
        }));
    }
    parts.push(Part {
        name: "parts-choices",
        grid: (5, 180.0, 44.0),
        states,
    });

    let states = [
        ("at rest", (false, false, false), ""),
        ("under the pointer", (false, false, true), ""),
        ("typed in", (true, false, false), "Order flour"),
        ("wrong", (false, true, false), "31 February"),
        (
            "words too long",
            (false, false, false),
            "Order flour, sugar and everything for Friday",
        ),
    ]
    .map(|(name, now, typed)| {
        state(name, move |p, r| {
            let at = row(r, CONTROL * p.s);
            field_box(p.c, at, now, &p.ui, p.s);
            let (words, ink) = if typed.is_empty() {
                ("Name", p.ui.muted)
            } else {
                (typed, p.ui.text)
            };
            p.words(
                words,
                &p.f.body,
                at[0] + 12.0 * p.s,
                at,
                ink,
                at[2] - 24.0 * p.s,
            );
        })
    });
    parts.push(Part {
        name: "parts-fields",
        grid: (5, 200.0, 44.0),
        states: states.into(),
    });

    let mut states = Vec::new();
    for danger in [false, true] {
        for (way, now) in WAYS {
            let name = if danger { "Deletes" } else { "Row" };
            states.push(state(format!("{name}, {way}"), move |p, r| {
                p.raised(r, blocks::MENU_RADIUS);
                let inside = [
                    r[0] + 6.0 * p.s,
                    r[1] + 6.0 * p.s,
                    r[2] - 12.0 * p.s,
                    CONTROL * p.s,
                ];
                let (icon, words) = if danger {
                    ("isle-trash", "Delete")
                } else {
                    ("isle-pencil", "Rename")
                };
                p.menu_row(inside, Some(icon), words, danger, now);
            }));
        }
    }
    parts.push(Part {
        name: "parts-menu",
        grid: (4, 200.0, 48.0),
        states,
    });

    let more = |now| Some(now);
    let base = RailItem {
        words: "Shopping",
        count: 12,
        ..RailItem::default()
    };
    let mut states: Vec<_> = WAYS
        .iter()
        .map(|&(way, now)| {
            state(way, move |p, r| {
                p.rail_item(row(r, blocks::ROW * p.s), base, now)
            })
        })
        .collect();
    for (name, item, now) in [
        ("chosen", base, CHOSEN),
        (
            "something new",
            RailItem {
                fresh: true,
                ..base
            },
            REST,
        ),
        ("inside another", RailItem { depth: 1, ..base }, REST),
        (
            "with an icon",
            RailItem {
                icon: Some("isle-settings"),
                count: 0,
                ..base
            },
            REST,
        ),
        (
            "with a mark",
            RailItem {
                mark: Some("isle-lock"),
                ..base
            },
            REST,
        ),
        (
            "its menu",
            RailItem {
                more: more(REST),
                ..base
            },
            HOVER,
        ),
        (
            "its menu, under the pointer",
            RailItem {
                more: more(HOVER),
                ..base
            },
            HOVER,
        ),
        (
            "chosen, its menu",
            RailItem {
                more: more(REST),
                ..base
            },
            CHOSEN,
        ),
        (
            "words too long",
            RailItem {
                words: "Everything for the new shop window",
                ..base
            },
            REST,
        ),
    ] {
        states.push(state(name, move |p, r| {
            p.rail_item(row(r, blocks::ROW * p.s), item, now)
        }));
    }
    states.push(state("a label", |p, r| {
        p.rail_label(row(r, blocks::ROW * p.s), "My lists")
    }));
    parts.push(Part {
        name: "parts-rail",
        grid: (4, 220.0, 44.0),
        states,
    });

    let mut states = Vec::new();
    for (name, width, chosen, unread, at) in [
        ("wide, a place chosen", 1240.0, Some(Go::MyDay), false, None),
        (
            "something unread, a place under the pointer",
            1240.0,
            Some(Go::MyDay),
            true,
            Some((Go::All, HOVER)),
        ),
        (
            "keyboard",
            1240.0,
            Some(Go::MyDay),
            true,
            Some((Go::Search, FOCUS)),
        ),
        (
            "no place chosen, a person pressed",
            1240.0,
            None,
            false,
            Some((Go::Person, PRESSED)),
        ),
        (
            "narrow: the chosen one alone has words",
            900.0,
            Some(Go::All),
            true,
            None,
        ),
        ("the narrowest", 560.0, Some(Go::All), false, None),
    ] {
        states.push(state(name, move |p, r| {
            let items: Vec<Go> = Go::PLACES.into();
            let bar = blocks::bar(width * p.s, p.s, &items, (chosen, 5), &|words, bold| {
                p.bar_words(words, bold)
            });
            within_cell(p, r, || {
                p.island(&bar, 5, unread, &|go| match at {
                    Some((there, now)) if there == go => now,
                    _ if chosen == Some(go) => CHOSEN,
                    _ => REST,
                });
            });
        }));
    }
    parts.push(Part {
        name: "parts-island",
        grid: (1, 1240.0, 64.0),
        states,
    });

    let mut states = Vec::new();
    for black in [false, true] {
        let on = if black { "On black" } else { "On a block" };
        for (way, now) in WAYS {
            states.push(state(format!("{on}, {way}"), move |p, r| {
                ground_of(p, r, black, |p, r| {
                    p.property(
                        row(r, CONTROL * p.s),
                        "isle-calendar",
                        "Due date",
                        "Tomorrow",
                        now,
                    );
                });
            }));
        }
        states.push(state(format!("{on}, words too long"), move |p, r| {
            ground_of(p, r, black, |p, r| {
                let value = "Everything for the new shop window";
                p.property(row(r, CONTROL * p.s), "isle-list", "List", value, REST);
            });
        }));
        states.push(state(format!("{on}, a button and a tick"), move |p, r| {
            ground_of(p, r, black, |p, r| {
                let at = [
                    r[0],
                    r[1] + (r[3] - CONTROL * p.s) / 2.0,
                    90.0 * p.s,
                    CONTROL * p.s,
                ];
                p.capsule(at, Push::Primary, None, "Save", REST);
                let plain = [at[0] + 100.0 * p.s, at[1], at[2], at[3]];
                p.capsule(plain, Push::Plain, None, "Cancel", REST);
                p.tick((at[0] + 216.0 * p.s, r[1] + r[3] / 2.0), true, REST);
            });
        }));
    }
    parts.push(Part {
        name: "parts-properties",
        grid: (3, 300.0, 64.0),
        states,
    });

    let mut states = vec![
        state("block", |p, r| p.block(r)),
        state("black", |p, r| p.black(r)),
        state("raised, a menu", |p, r| p.raised(r, blocks::MENU_RADIUS)),
        state("raised, a dialog", |p, r| p.raised(r, blocks::BLOCK_RADIUS)),
        state("a person", |p, r| {
            let side = blocks::PERSON * p.s;
            p.person([r[0], r[1], side, side], "AB", [0.31, 0.36, 0.72]);
        }),
    ];
    for (name, tone) in COLOURS {
        states.push(state(name, move |p, r| {
            let _ = paint::pill(p.c, r[0], r[1], r[2], r[3], 12.0 * p.s, tone(&p.ui));
        }));
    }
    for (name, font) in TEXTS {
        states.push(state(name, move |p, r| {
            p.words("Order flour", font(p.f), r[0], r, p.ui.text, r[2]);
        }));
    }
    parts.push(Part {
        name: "parts-surfaces",
        grid: (5, 180.0, 64.0),
        states,
    });
    parts
}

type Tone = fn(&Palette) -> D2D1_COLOR_F;
/// The colours by their names in the shared contract (docs/design-tokens.json of ondaero-web). `text` is also `solid`.
const COLOURS: [(&str, Tone); 9] = [
    ("colour: bg", |ui| ui.background),
    ("colour: surface", |ui| ui.surface),
    ("colour: raised", |ui| ui.raised),
    ("colour: line", |ui| ui.line),
    ("colour: text", |ui| ui.text),
    ("colour: muted", |ui| ui.muted),
    ("colour: accent", |ui| ui.accent),
    ("colour: success", |ui| ui.success),
    ("colour: danger", |ui| ui.danger),
];

type Font = fn(&Fonts) -> &Format;
const TEXTS: [(&str, Font); 5] = [
    ("text: page", |f| &f.page),
    ("text: block", |f| &f.block),
    ("text: strong", |f| &f.strong),
    ("text: body", |f| &f.body),
    ("text: label", |f| &f.label),
];

/// `draw` with the cell's top left as the window's, nothing of it outside the cell.
fn within_cell(p: &Ink, r: [f64; 4], draw: impl FnOnce()) {
    use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
    use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED;
    use windows_numerics::Matrix3x2;
    let cell = D2D_RECT_F {
        left: r[0] as f32,
        top: r[1] as f32,
        right: (r[0] + r[2]) as f32,
        bottom: (r[1] + r[3]) as f32,
    };
    unsafe { p.c.PushAxisAlignedClip(&cell, D2D1_ANTIALIAS_MODE_ALIASED) };
    let mut before = Matrix3x2::default();
    unsafe {
        p.c.GetTransform(&mut before);
        p.c.SetTransform(&Matrix3x2 {
            m31: before.m31 + r[0] as f32,
            m32: before.m32 + r[1] as f32,
            ..before
        });
    }
    draw();
    unsafe {
        p.c.SetTransform(&before);
        p.c.PopAxisAlignedClip();
    }
}

/// `draw` on a block, or on a black panel with what is drawn there.
fn ground_of(p: &Ink, r: [f64; 4], black: bool, draw: impl Fn(&Ink, [f64; 4])) {
    let pad = 16.0 * p.s;
    let inside = [r[0] + pad, r[1], r[2] - 2.0 * pad, r[3]];
    if black {
        p.black(r);
        draw(&p.on_island(), inside);
    } else {
        p.block(r);
        draw(p, inside);
    }
}

impl Part {
    fn size(&self) -> (f64, f64) {
        let (across, w, h) = self.grid;
        let down = self.states.len().div_ceil(across) as f64;
        (
            GAP + across as f64 * (w + GAP),
            GAP + down * (LABEL + h + GAP),
        )
    }

    fn cell(&self, i: usize) -> [f64; 4] {
        let (across, w, h) = self.grid;
        [
            GAP + (i % across) as f64 * (w + GAP),
            GAP + LABEL + (i / across) as f64 * (LABEL + h + GAP),
            w,
            h,
        ]
    }

    fn draw(&self, p: &Ink) {
        for (i, (name, draw)) in self.states.iter().enumerate() {
            let r = self.cell(i).map(|n| n * p.s);
            let over = [r[0], r[1] - LABEL * p.s, r[2], LABEL * p.s - 4.0 * p.s];
            p.words(name, &p.f.label, r[0], over, p.ui.muted, r[2]);
            draw(p, r);
        }
    }
}

/// A picture's width and its pixels, four bytes each.
fn pixels(file: &Path) -> (usize, Vec<u8>) {
    let bytes = std::fs::read(file).unwrap();
    let width = u32::from_le_bytes(bytes[18..22].try_into().unwrap());
    (width as usize, bytes[54..].to_vec())
}

/// How many pixels are clearly different; all of them when the sizes differ.
fn apart(a: &(usize, Vec<u8>), b: &(usize, Vec<u8>)) -> usize {
    if a.0 != b.0 || a.1.len() != b.1.len() {
        return a.1.len().max(b.1.len()) / 4;
    }
    let differs = |(x, y): &(&[u8], &[u8])| (0..3).any(|i| x[i].abs_diff(y[i]) > 8);
    a.1.chunks(4).zip(b.1.chunks(4)).filter(differs).count()
}

fn cut((width, all): &(usize, Vec<u8>), r: [f64; 4]) -> (usize, Vec<u8>) {
    let [x, y, w, h] = r.map(|n| n.round() as usize);
    let of = |line: usize| &all[(line * width + x) * 4..][..w * 4];
    (w, (y..y + h).flat_map(of).copied().collect())
}

// With ONDAERO_LOOKS every picture is compared with the one kept there; one not kept yet is kept.
#[test]
#[ignore = "draws pictures: ONDAERO_PICTURES"]
fn every_shared_part_is_drawn_to_a_file() {
    let dir = std::path::PathBuf::from(std::env::var_os("ONDAERO_PICTURES").unwrap());
    let kept = std::env::var_os("ONDAERO_LOOKS").map(std::path::PathBuf::from);
    let (g, _, _, _queue) = hidden();
    let surface = g.surface(8, 8).unwrap();
    let mut said = Vec::new();
    for (shade, dark, contrast, s) in [
        ("dark", true, false, 1.0),
        ("light", false, false, 1.0),
        ("dark", true, false, 1.5),
        ("light", false, false, 1.25),
        ("contrast", false, true, 1.0),
    ] {
        set_dark(Some(dark));
        pictures::display(Some(s), contrast);
        let (icons, fonts) = (Icons::window(), Fonts::new(&g, s).unwrap());
        for part in parts() {
            let (w, h) = part.size();
            let name = format!("{}-{shade}-{}.bmp", part.name, (s * 100.0) as u32);
            let file = dir.join(&name);
            pictures::next(file.clone(), ((w * s) as u32, (h * s) as u32));
            g.draw(&surface, |c| {
                let ink = Ink {
                    c,
                    g: &g,
                    icons: &icons,
                    ui: window_colors(dark),
                    s,
                    f: &fonts,
                };
                let _ = paint::pill(c, 0.0, 0.0, w * s, h * s, 0.0, ink.ui.background);
                part.draw(&ink);
            })
            .unwrap();
            let now = pixels(&file);
            // A state that looks like another tells a person nothing (the colours may be near one another).
            let cells: Vec<_> = (0..part.states.len())
                .map(|i| cut(&now, part.cell(i).map(|n| n * s)))
                .collect();
            for (i, a) in cells.iter().enumerate() {
                for (j, b) in cells.iter().enumerate().take(i) {
                    if apart(a, b) < 12 && part.name != "parts-surfaces" {
                        let (a, b) = (&part.states[i].0, &part.states[j].0);
                        said.push(format!("{name}: \"{a}\" looks like \"{b}\""));
                    }
                }
            }
            let Some(before) = kept.as_ref().map(|kept| kept.join(&name)) else {
                continue;
            };
            if !before.exists() {
                std::fs::copy(&file, &before).unwrap();
                continue;
            }
            let n = apart(&now, &pixels(&before));
            if n > 0 {
                said.push(format!("{name}: {n} pixels are not as they were"));
            }
        }
    }
    pictures::display(None, false);
    set_dark(None);
    assert!(said.is_empty(), "\n{}\n", said.join("\n"));
}

/// The names of the functions a file's parts are drawn with, its tests left out.
fn drawn_with(source: &str) -> Vec<&str> {
    let code = source.split("mod tests {").next().unwrap();
    let mut inks = false;
    let mut found = Vec::new();
    for line in code.lines() {
        if line.starts_with("impl") {
            inks = line.starts_with("impl Ink");
        } else if line == "}" {
            inks = false;
        }
        let of = |start: &str| line.strip_prefix(start)?.split('(').next();
        found.extend(if inks {
            of("    pub fn ")
        } else {
            of("pub(super) fn ")
        });
    }
    found
}

#[test]
fn what_is_said_of_each_part_is_true() {
    let design = include_str!("../../../../../docs/design.md");
    let rows: Vec<&str> = design
        .lines()
        .filter_map(|line| line.strip_prefix("### `")?.split('`').next())
        .collect();
    let drawn: Vec<&str> = parts().iter().map(|part| part.name).collect();
    assert_eq!(rows, drawn, "docs/design.md and the catalogue");
    let made: Vec<&str> = drawn_with(include_str!("../nav.rs"))
        .into_iter()
        .chain(drawn_with(include_str!("blocks.rs")))
        .collect();
    assert!(made.len() > 20, "{made:?}");
    let silent: Vec<_> = made
        .iter()
        .filter(|name| !design.contains(&format!("`{name}`")))
        .collect();
    assert!(silent.is_empty(), "not in docs/design.md: {silent:?}");
    // And nothing is said of what is gone.
    let named = design
        .lines()
        .filter_map(|line| line.strip_prefix("Drawn by: "))
        .flat_map(|line| line.split('`').skip(1).step_by(2));
    for name in named {
        assert!(made.contains(&name), "{name} is not drawn any more");
    }
}

/// What the apps share (docs/design-tokens.json, the same file as ondaero-web's) is what is drawn here.
#[test]
fn the_window_keeps_to_the_contract_of_the_apps() {
    let all: serde_json::Value =
        serde_json::from_str(include_str!("../../../../../docs/design-tokens.json")).unwrap();
    let hex = |c: D2D1_COLOR_F| {
        let [r, g, b] = [c.r, c.g, c.b].map(|n| (n * 255.0).round() as u8);
        format!("#{r:02x}{g:02x}{b:02x}")
    };
    let number = |group: &str, name: &str| all[group][name].as_f64().unwrap();
    pictures::display(Some(1.0), false);
    let near = |a: f32, b: f64| (f64::from(a) - b).abs() < 1e-6;
    for (dark, theme) in [(true, "dark"), (false, "light")] {
        let ui = window_colors(dark);
        for (name, ink) in [
            ("bg", ui.background),
            ("surface", ui.surface),
            ("raised", ui.raised),
            ("text", ui.text),
            ("muted", ui.muted),
            ("line", ui.line),
            ("accent", ui.accent),
            ("on-accent", ui.on_accent),
            ("success", ui.success),
            ("danger", ui.danger),
            ("solid", ui.solid),
            ("on-solid", ui.on_solid),
            ("island", ui.island),
        ] {
            assert_eq!(all["colors"][name][theme], hex(ink), "{name}, {theme}");
        }
        assert!(near(ui.nav_on.a, number("tints", "chosen")));
        assert!(near(ui.card_hover.a, number("tints", "hover")));
        let black = ui.on_island();
        for (name, ink) in [
            ("text", black.text),
            ("muted", black.muted),
            ("nav", black.island_muted),
            ("sheet", blocks::sheet()),
            ("line", black.line),
            ("field", black.control),
            ("accent", black.accent),
            ("success", black.success),
            ("danger", black.danger),
            ("on-solid", black.on_solid),
        ] {
            assert_eq!(all["island"][name], hex(ink), "{name} on black, {theme}");
        }
        assert!(near(black.nav_on.a, number("tints", "island-chosen")));
        assert!(near(black.card_hover.a, number("tints", "island-hover")));
    }
    for (group, name, here) in [
        ("sizes", "small", blocks::SMALL),
        ("sizes", "body", blocks::BODY),
        ("sizes", "block", blocks::HEADING),
        ("sizes", "task", blocks::TASK),
        ("sizes", "title", blocks::TITLE),
        ("sizes", "page", blocks::PAGE),
        ("radii", "radius-chip", blocks::CHIP_RADIUS),
        ("radii", "radius-row", blocks::ROW_RADIUS),
        ("radii", "radius-field", blocks::FIELD_RADIUS),
        ("radii", "radius-drag", blocks::DRAG_RADIUS),
        ("radii", "radius-menu", blocks::MENU_RADIUS),
        ("radii", "radius-sheet", blocks::SHEET_RADIUS),
        ("radii", "radius-block", blocks::BLOCK_RADIUS),
        ("radii", "radius-panel", blocks::ISLAND_RADIUS),
        ("heights", "island", blocks::ISLAND),
        ("heights", "rail-row", blocks::ROW),
        ("heights", "control", CONTROL),
        ("tints", "scrim", blocks::SCRIM),
        ("shadow", "down", blocks::SHADOW.0),
        ("shadow", "soft", blocks::SHADOW.1),
        ("shadow", "dark", blocks::SHADOW.2),
        ("shadow", "light", blocks::SHADOW.3),
    ] {
        assert_eq!(number(group, name), here, "{group}: {name}");
    }
}

/// A size of words is one of the contract's, by its name: a new one is made there first.
#[test]
fn no_window_has_a_text_size_of_its_own() {
    for (file, source) in [
        ("nav.rs", include_str!("../nav.rs")),
        ("tasks_window.rs", include_str!("../tasks_window.rs")),
        ("note_view.rs", include_str!("../note_view.rs")),
        ("settings_window.rs", include_str!("../settings_window.rs")),
        ("welcome_window.rs", include_str!("../welcome_window.rs")),
    ] {
        let tests = |line: &&str| line.contains("mod ") && line.ends_with("tests {");
        let code = source.lines().take_while(|line| !tests(line));
        for (i, line) in code.enumerate() {
            let by_hand = [" font(", "text(", "text((", "head("].iter().any(|call| {
                line.split(call)
                    .skip(1)
                    .any(|after| after.starts_with(|c: char| c.is_ascii_digit()))
            });
            // A person's letters, a code of six digits and the clock in a picture of the island fit their places.
            let fits = ["initials:", "number:", "text(9.5"]
                .iter()
                .any(|own| line.contains(own));
            assert!(!by_hand || fits, "{file}:{}: {line}", i + 1);
        }
    }
}
