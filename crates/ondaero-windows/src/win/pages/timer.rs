// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use ondaero_core::pomodoro::{Phase, PomodoroConfig, PomodoroView};

use super::{Action, Cx, HOVER, Rect};
use crate::my_time::Do;
use crate::timer::{self, Auto, Length};
use crate::win::field::{Field, FieldLook};
use crate::win::text::Style;

/// The clock and what stands beside it: a row as tall as the clock's line; the track of sessions under it; the
/// lengths' rows (a control's height); and the room between them.
const HEAD: f64 = 44.0;
const TOP: f64 = 8.0;
const HEAD_GAP: f64 = 10.0;
const GAP: f64 = 20.0;
const ROW: f64 = 36.0;
const ROW_GAP: f64 = 8.0;
/// The track: a part for each session up to the long break.
const TRACK: f64 = 6.0;
const TRACK_GAP: f64 = 4.0;
/// Between the clock and the phase's words.
const CLOCK_GAP: f64 = 16.0;
/// Start: its sides, its icon and the room after it.
const START_SIDE: f64 = 18.0;
const START_ICON: f64 = 14.0;
const START_GAP: f64 = 8.0;
const BUTTON_ICON: f64 = 16.0;
/// A row's inside: its name's start, its end, and a stepper's buttons and number.
const ROW_START: f64 = 14.0;
const ROW_END: f64 = 8.0;
const STEP: f64 = 24.0;
const STEP_ICON: f64 = 14.0;
const VALUE: f64 = 2.4 * 14.0 + 2.0 * crate::calendar::FIELD_INSET;
/// On the wide page the two lengths' rows, "More" the rest.
const STEPPER_WIDTH: f64 = 204.0;

/// What a click on the page asks of the timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Start, Pause or Resume.
    Toggle,
    /// Start, only if it isn't running (an alert's button).
    Begin,
    Reset,
    /// One shorter (-1) or longer (+1).
    Step(Length, i32),
    /// A length's number: a field, typed in once pressed (see field.rs).
    Field(Length),
    /// Every length and what starts on its own in the steppers' and Start's place, or back to them.
    More(bool),
    /// Whether breaks, or focus sessions, start on their own.
    Auto(Auto, bool),
}

/// The task worked on, as its row says it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Work {
    title: Option<String>,
    running: bool,
    /// Its whole minutes, in milliseconds.
    spent: i64,
    /// Without the hub it is only seen.
    online: bool,
}

/// The phase's colour, on its track and the small rings: white while focusing (or before), green on a break.
pub fn color(phase: Phase) -> [f64; 3] {
    match phase {
        Phase::Idle | Phase::Focus => crate::look::TEXT,
        Phase::ShortBreak | Phase::LongBreak => crate::look::GREEN,
    }
}

pub struct TimerPage {
    pub view: Option<PomodoroView>,
    pub config: PomodoroConfig,
    /// Every length on show (after "More") in place of the two steppers and Start.
    pub more: bool,
    /// The task this person works on, started by hand in Tasks or on the site.
    work: Option<Work>,
    /// The lengths' numbers, by `Length::index`.
    fields: [Field; 4],
}

impl Default for TimerPage {
    fn default() -> Self {
        Self {
            view: None,
            config: PomodoroConfig::default(),
            more: false,
            work: None,
            // Three digits, as the longest length has.
            fields: std::array::from_fn(|_| Field::new("", 3)),
        }
    }
}

impl TimerPage {
    /// Its time moves while the timer runs.
    pub fn ticks(&self) -> bool {
        self.view.as_ref().is_some_and(|v| v.running)
    }

    /// The person's own time on a task, at `now`; whether the page shows something else for it.
    pub fn set_work(&mut self, time: &crate::my_time::MyTime, online: bool, now: i64) -> bool {
        let work = time.current.as_ref().map(|current| Work {
            title: current.title.clone(),
            running: current.running,
            spent: time.current_ms(now) / 60_000 * 60_000,
            online,
        });
        let changed = work != self.work;
        self.work = work;
        changed
    }

    /// How much taller the page is for the task worked on.
    pub fn growth(&self) -> f64 {
        if self.work.is_some() && !self.more {
            ROW + ROW_GAP
        } else {
            0.0
        }
    }

    /// The task worked on and its time, which a press opens in Tasks; pause (or go on) and stop.
    fn draw_work(&self, cx: &Cx, row: Rect) {
        let Some(work) = &self.work else {
            return;
        };
        let step = cx.px(STEP);
        let buttons = if work.online {
            2.0 * step + cx.px(4.0)
        } else {
            0.0
        };
        let end = row.right() - cx.px(ROW_END) - buttons;
        let body = Rect::new(row.x, row.y, end - row.x, row.h);
        cx.pill(row, row.h / 2.0, cx.field(cx.hover(body, HOVER)));
        cx.target(body, Action::MyTime(Do::Show));
        if work.online {
            let toggle = if work.running {
                "isle-pause-symbolic"
            } else {
                "isle-play-symbolic"
            };
            let y = row.y + (row.h - step) / 2.0;
            for (at, icon, what) in [
                (0.0, toggle, Do::Toggle),
                (1.0, "isle-stop-symbolic", Do::Stop),
            ] {
                let place = Rect::new(end + at * (step + cx.px(4.0)), y, step, step);
                cx.flat_button(place, icon, STEP_ICON, 0.8, true, Action::MyTime(what));
            }
        }
        let tr = crate::win::ru::tr;
        let spent = crate::win::tasks_window::time_view::span(work.spent);
        let spent = if work.running {
            spent
        } else {
            tr("Paused: {time}").replace("{time}", &spent)
        };
        let mut end = body.right() - cx.px(ROW_END);
        if let Some(spent) = cx.line(&spent, Style::StepperName) {
            end -= spent.width;
            cx.at(&spent, end, row, cx.muted());
        }
        let mut x = row.x + cx.px(ROW_START);
        // Which of the two timers this one is; a tall tab has no room to say so.
        if work.running
            && !cx.upright
            && let Some(lead) = cx.line("Working on:", Style::StepperName)
        {
            cx.at(&lead, x, row, cx.muted());
            x += lead.width + cx.px(ROW_GAP);
        }
        let title = work.title.as_deref().map_or_else(
            || tr("a task you no longer see").into_owned(),
            crate::win::ru::own,
        );
        let room = (end - x - cx.px(ROW_GAP)).max(1.0);
        if let Some(title) = cx.fitted(&title, Style::StepperName, room) {
            cx.at(&title, x, row, cx.text());
        }
    }

    /// The timer as it is now; the fields show its lengths, but one being typed in.
    pub fn set(&mut self, view: PomodoroView, config: PomodoroConfig) {
        self.view = Some(view);
        self.config = config;
        self.show_lengths();
    }

    /// Every field not typed in shows its length as the timer has it.
    pub fn show_lengths(&mut self) {
        for length in Length::ALL {
            let field = &mut self.fields[length.index()];
            if !field.focused() {
                field.edit.set_text(&length.of(&self.config).to_string());
            }
        }
    }

    /// The field `which` shows its length as the timer has it, typed in or not (typing in it is over).
    pub fn put_back(&mut self, which: u8) {
        if let Some(length) = Length::ALL.get(usize::from(which)) {
            self.fields[length.index()]
                .edit
                .set_text(&length.of(&self.config).to_string());
        }
    }

    /// Whether a session holds `length` still (from Start until Reset).
    fn locked(&self, length: Length) -> bool {
        length.held_in_session() && self.view.as_ref().is_some_and(|v| v.phase != Phase::Idle)
    }

    /// The length the field `which` sets, while that field is on the page and can be typed in.
    pub fn length_of(&self, which: u8) -> Option<Length> {
        let length = *Length::ALL.get(usize::from(which))?;
        let shown = self.more || matches!(length, Length::Work | Length::Break);
        (shown && !self.locked(length)).then_some(length)
    }

    /// The field `which`, while it can be typed in.
    pub fn field_mut(&mut self, which: u8) -> Option<&mut Field> {
        let length = self.length_of(which)?;
        Some(&mut self.fields[length.index()])
    }

    /// What is typed in `length`'s field.
    pub fn typed(&self, length: Length) -> &str {
        self.fields[length.index()].edit.text()
    }

    pub fn draw(&self, cx: &Cx, area: Rect, now_ms: i64) {
        if self.more {
            self.draw_more(cx, area);
            return;
        }
        let view = self
            .view
            .clone()
            .unwrap_or_else(|| timer::idle_view(&self.config));
        let head = Rect::new(area.x, area.y + cx.px(TOP), area.w, cx.px(HEAD));
        self.draw_head(cx, head, &view, now_ms);
        let track = Rect::new(
            area.x,
            (head.bottom() + cx.px(HEAD_GAP)).round(),
            area.w,
            cx.px(TRACK).round(),
        );
        self.draw_track(cx, track, &view, now_ms);

        let mut y = (track.bottom() + cx.px(GAP)).round();
        let row = cx.px(ROW);
        if cx.upright {
            for length in [Length::Work, Length::Break] {
                self.draw_stepper(cx, Rect::new(area.x, y, area.w, row), length);
                y += row + cx.px(ROW_GAP);
            }
            self.draw_more_row(cx, Rect::new(area.x, y, area.w, row));
            y += row + cx.px(ROW_GAP);
            self.draw_work(cx, Rect::new(area.x, y, area.w, row));
            return;
        }
        let gap = cx.px(ROW_GAP);
        let width = cx.px(STEPPER_WIDTH);
        for (at, length) in [Length::Work, Length::Break].into_iter().enumerate() {
            let x = area.x + at as f64 * (width + gap);
            self.draw_stepper(cx, Rect::new(x, y, width, row), length);
        }
        let x = area.x + 2.0 * (width + gap);
        self.draw_more_row(cx, Rect::new(x, y, area.right() - x, row));
        self.draw_work(cx, Rect::new(area.x, y + row + gap, area.w, row));
    }

    /// The time left, the phase and which session it is; Start (Pause, Resume) at the right end, Reset before it once
    /// a session has begun.
    fn draw_head(&self, cx: &Cx, head: Rect, view: &PomodoroView, now_ms: i64) {
        let idle = view.phase == Phase::Idle;
        let word = if view.running {
            "Pause"
        } else if idle {
            "Start"
        } else {
            "Resume"
        };
        let icon = if view.running {
            "isle-pause-symbolic"
        } else {
            "isle-play-symbolic"
        };
        let mut right = head.right();
        if let Some(label) = cx.line(word, Style::StartLabel) {
            let size = cx.px(START_ICON);
            let width = label.width + size + cx.px(2.0 * START_SIDE + START_GAP);
            let height = cx.px(ROW);
            let (_, middle) = head.middle();
            let pill = Rect::new(right - width, middle - height / 2.0, width, height);
            let lit = cx.hover(pill, HOVER);
            cx.pill(pill, height / 2.0, cx.solid(lit));
            let x = pill.x + cx.px(START_SIDE);
            cx.icon_in(icon, x, middle - size / 2.0, size, cx.on_solid());
            cx.at(&label, x + size + cx.px(START_GAP), pill, cx.on_solid());
            cx.target(pill, Action::Timer(Ask::Toggle));
            right = pill.x - cx.px(ROW_GAP);
            if !idle {
                let reset = Rect::new(right - height, pill.y, height, height);
                cx.round_button(reset, "isle-reset", BUTTON_ICON, Action::Timer(Ask::Reset));
                right = reset.x - cx.px(ROW_GAP);
            }
        }
        let remaining = timer::clock(timer::remaining(view, now_ms));
        let Some(time) = cx.line(&remaining, Style::TimerTime) else {
            return;
        };
        cx.at(&time, head.x, head, cx.text());
        // What is beside it keeps its place as the digits change.
        let x = head.x + time.width.max(cx.px(76.0)) + cx.px(CLOCK_GAP);
        let room = right - x;
        if room < cx.px(24.0) {
            return;
        }
        let phase = cx.fitted(timer::phase_name(view.phase), Style::AppsName, room);
        let sessions = format!(
            "{} {}/{}",
            crate::win::ru::tr("Sessions"),
            done(view),
            view.sessions_before_long_break
        );
        let sessions = cx.fitted(&sessions, Style::TimerPhase, room);
        if let (Some(phase), Some(sessions)) = (phase, sessions) {
            let y = head.y + (head.h - phase.height - sessions.height) / 2.0;
            let _ = phase.draw(cx.context, x, y, cx.text());
            let _ = sessions.draw(cx.context, x, y + phase.height, cx.muted());
        }
    }

    /// The sessions up to the long break, a part each: those done filled, the one running as far as it is; on a break
    /// one bar, the break's own.
    fn draw_track(&self, cx: &Cx, track: Rect, view: &PomodoroView, now_ms: i64) {
        let share = if view.phase == Phase::Idle || view.duration_ms <= 0 {
            0.0
        } else {
            1.0 - timer::remaining(view, now_ms) as f64 / view.duration_ms as f64
        };
        let resting = matches!(view.phase, Phase::ShortBreak | Phase::LongBreak);
        let (count, done) = if resting {
            (1, 0)
        } else {
            (view.sessions_before_long_break.clamp(1, 12), done(view))
        };
        let gap = cx.px(TRACK_GAP).round();
        let width = (track.w - gap * f64::from(count - 1)) / f64::from(count);
        for index in 0..count {
            let x = track.x + f64::from(index) * (width + gap);
            let part = Rect::new(x, track.y, width, track.h);
            cx.pill(part, track.h / 2.0, cx.hairline());
            let filled = match index.cmp(&done) {
                std::cmp::Ordering::Less => 1.0,
                std::cmp::Ordering::Equal => share.clamp(0.0, 1.0),
                std::cmp::Ordering::Greater => 0.0,
            };
            if filled > 0.0 {
                let part = Rect::new(x, track.y, (width * filled).max(track.h), track.h);
                cx.pill(part, track.h / 2.0, cx.tone(color(view.phase)));
            }
        }
    }

    /// A row: its field's surface and its name.
    fn draw_row(&self, cx: &Cx, row: Rect, lit: f64, name: &str, room: f64) {
        cx.pill(row, row.h / 2.0, cx.field(lit));
        if let Some(name) = cx.fitted(name, Style::StepperName, room.max(1.0)) {
            cx.at(&name, row.x + cx.px(ROW_START), row, cx.text());
        }
    }

    /// "Work  25  −  +": a length to type, and buttons one down or up; grey and still while a session holds it.
    fn draw_stepper(&self, cx: &Cx, row: Rect, length: Length) {
        let step = cx.px(STEP);
        let buttons = row.right() - cx.px(ROW_END) - 2.0 * step;
        let value = Rect::new(
            buttons - cx.px(VALUE),
            row.y + (row.h - step) / 2.0,
            cx.px(VALUE),
            step,
        );
        let room = value.x - row.x - cx.px(ROW_START);
        self.draw_row(cx, row, 0.0, length.name(), room);
        let locked = self.locked(length);
        let look = FieldLook::stepper(cx.glass, Style::StepperValue);
        let field = &self.fields[length.index()];
        if locked {
            // As the field puts it, in grey: nothing to press.
            if let Some(words) = cx.line(field.edit.text(), Style::StepperValue) {
                let x = Field::end_x(cx, value, &look, words.width);
                cx.at(&words, x, value, cx.muted());
            }
        } else {
            field.draw(cx, value, &look);
            cx.target(value, Action::Timer(Ask::Field(length)));
        }
        let (least, most) = length.limits();
        let now = length.of(&self.config);
        for (at, icon, by, room) in [
            (0.0, "isle-minus-symbolic", -1, now > least),
            (1.0, "isle-plus-symbolic", 1, now < most),
        ] {
            cx.flat_button(
                Rect::new(buttons + at * step, value.y, step, step),
                icon,
                STEP_ICON,
                0.8,
                !locked && room,
                Action::Timer(Ask::Step(length, by)),
            );
        }
    }

    /// "More ›": the rest of what the timer can be set to.
    fn draw_more_row(&self, cx: &Cx, row: Rect) {
        self.draw_row(cx, row, cx.hover(row, HOVER), "More", row.w / 2.0);
        let icon = cx.px(BUTTON_ICON);
        cx.icon_in(
            "isle-chevron-right-symbolic",
            row.right() - cx.px(ROW_END + 4.0) - icon,
            row.y + (row.h - icon) / 2.0,
            icon,
            if cx.hovered(row) {
                cx.text()
            } else {
                cx.muted()
            },
        );
        cx.target(row, Action::Timer(Ask::More(true)));
    }

    /// "Auto-start breaks": a switch, its whole row pressed to flip it.
    fn draw_switch(&self, cx: &Cx, row: Rect, auto: Auto) {
        let on = auto.of(&self.config);
        let ask = Action::Timer(Ask::Auto(auto, !on));
        cx.switch_row(row, None, auto.name(), Some(on), ask);
    }

    /// Every length and what starts on its own: in two columns beside Done, or on a tall tab one under another with
    /// Done under them.
    fn draw_more(&self, cx: &Cx, area: Rect) {
        let row = cx.px(ROW);
        let gap = cx.px(ROW_GAP);
        let top = area.y + cx.px(TOP);
        let done = if cx.upright {
            let y = top + 6.0 * (row + gap);
            Rect::new(area.right() - row, y, row, row)
        } else {
            Rect::new(area.right() - row, top, row, row)
        };
        cx.main_button(
            done,
            "isle-check-symbolic",
            BUTTON_ICON,
            Action::Timer(Ask::More(false)),
        );
        let columns = if cx.upright { 1 } else { 2 };
        let width = if cx.upright {
            area.w
        } else {
            ((done.x - gap - area.x - gap) / 2.0).floor()
        };
        let lengths = [
            Length::Work,
            Length::Break,
            Length::LongBreak,
            Length::Sessions,
        ];
        let place = |index: usize| {
            let (column, line) = (index / (6 / columns), index % (6 / columns));
            Rect::new(
                area.x + column as f64 * (width + gap),
                (top + line as f64 * (row + gap)).round(),
                width,
                row,
            )
        };
        for (index, length) in lengths.into_iter().enumerate() {
            self.draw_stepper(cx, place(index), length);
        }
        for (index, auto) in [Auto::Breaks, Auto::Focus].into_iter().enumerate() {
            self.draw_switch(cx, place(lengths.len() + index), auto);
        }
    }
}

/// How many sessions of this round (up to the long break) are done.
fn done(view: &PomodoroView) -> u32 {
    let round = view.sessions_before_long_break.max(1);
    if view.phase == Phase::LongBreak {
        round
    } else {
        view.completed_sessions % round
    }
}
