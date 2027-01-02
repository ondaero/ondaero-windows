// SPDX-License-Identifier: GPL-3.0-or-later

//! The island's alerts for those who don't see them (`spoken`): the one on show is said as it comes, and its words and
//! buttons can be read and pressed while it shows.

use super::alert::Alert;
use super::pages::{Action, Rect};
use super::spoken::{self, Ask, Id, Kind, Node};
use super::{App, State, ru};

/// What was said last: the alert, and the answer given to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    key: &'static str,
    id: String,
    title: String,
    answer: Option<String>,
}

fn plain(words: &str) -> String {
    ru::tr(words).replace('\u{2060}', "")
}

/// Whether it is said: not what only passes (Windows says the volume itself), nor a new song over its own sound.
fn aloud(alert: &Alert) -> bool {
    !alert.passing() && alert.key != "track"
}

impl Said {
    fn of(alert: &Alert) -> Self {
        let answered = alert.decision.as_ref().and_then(|d| d.answered.as_ref());
        Self {
            key: alert.key,
            id: alert.id.clone(),
            title: alert.title.clone(),
            answer: answered.map(|a| plain(&a.word)),
        }
    }

    /// The words to say now that `alert` shows, this having been said before: none for the same again, whose line
    /// counts on.
    fn next(before: Option<&Self>, alert: &Alert) -> Option<String> {
        let now = Self::of(alert);
        let same = before
            .is_some_and(|was| (was.key, &was.id, &was.title) == (now.key, &now.id, &now.title));
        if same {
            let was = before.and_then(|was| was.answer.as_ref());
            return now.answer.filter(|answer| Some(answer) != was);
        }
        let code = alert.decision.as_ref().and_then(|d| d.code.clone());
        let all = [
            plain(&alert.title),
            plain(&alert.subtitle),
            code.unwrap_or_default(),
        ];
        let all: Vec<String> = all.into_iter().filter(|s| !s.trim().is_empty()).collect();
        (!all.is_empty()).then(|| all.join(". "))
    }
}

/// Its buttons: the word on each, and what it does.
fn buttons(alert: &Alert) -> Vec<(String, Action)> {
    match &alert.decision {
        Some(decision) if decision.answered.is_some() => Vec::new(),
        Some(decision) => {
            let buttons = decision.buttons.iter().enumerate();
            buttons
                .map(|(i, button)| (plain(&button.label), Action::Decide(i)))
                .collect()
        }
        // `decide` does a plain alert's own too, wherever it is drawn.
        None => alert
            .action
            .iter()
            .map(|(word, _)| (plain(word), Action::Decide(0)))
            .collect(),
    }
}

fn number(alert: &Alert, what: &str) -> Id {
    spoken::id((alert.key, &alert.id, what))
}

/// What is in the island while `alert` shows: its words, then its buttons. `whole` is where it is, `place` tells where
/// a button was drawn.
fn nodes(alert: &Alert, whole: [f64; 4], place: impl Fn(&Action) -> Option<[f64; 4]>) -> Vec<Node> {
    let node = |what: &str, name: String, kind, rect| Node {
        id: number(alert, what),
        name,
        help: String::new(),
        kind,
        rect,
        enabled: true,
    };
    let words = Said::next(None, alert).map(|words| node("words", words, Kind::Words, whole));
    let buttons = buttons(alert).into_iter().map(|(word, action)| {
        let own = alert.action.as_ref().map(|(_, own)| own);
        let rect = place(&action).or_else(|| own.and_then(&place));
        let what = format!("{action:?}");
        node(&what, word, Kind::Button, rect.unwrap_or(whole))
    });
    words.into_iter().chain(buttons).collect()
}

impl App {
    /// A screen reader is told of the alert on show, or that none is.
    pub(super) fn alert_tell(&mut self) {
        let shown = self.island.alerts.shown.as_ref();
        let shown = shown.filter(|alert| {
            self.island.state == State::Alert && !self.island.hidden && aloud(alert)
        });
        if shown.is_none() && self.alert_said.is_none() {
            return;
        }
        let hwnd = self.island.hwnd;
        let Some(alert) = shown else {
            self.alert_said = None;
            spoken::tell(hwnd, Vec::new(), None, None);
            return;
        };
        let words = Said::next(self.alert_said.as_ref(), alert);
        if words.is_some() {
            // The island never has the keyboard: no one asks what is in it, so it speaks first.
            spoken::speaks(hwnd);
        }
        if spoken::wanted(hwnd) {
            let out = |r: &Rect| {
                let (x, y) = self.island.moved();
                [r.x + f64::from(x), r.y + f64::from(y), r.w, r.h]
            };
            let targets = self.island.targets();
            let place = |action: &Action| {
                let there = targets.iter().find(|(_, other)| other == action);
                there.map(|(rect, _)| out(rect))
            };
            let whole = targets
                .iter()
                .map(|(rect, _)| out(rect))
                .reduce(|a, b| {
                    let (left, top) = (a[0].min(b[0]), a[1].min(b[1]));
                    let right = (a[0] + a[2]).max(b[0] + b[2]);
                    let foot = (a[1] + a[3]).max(b[1] + b[3]);
                    [left, top, right - left, foot - top]
                })
                .unwrap_or_default();
            spoken::tell(hwnd, nodes(alert, whole, place), None, None);
        }
        if let Some(words) = words {
            self.alert_said = Some(Said::of(alert));
            spoken::announce(hwnd, words);
        }
    }

    /// What a screen reader pressed in the alert on show.
    pub(super) fn alert_asked(&mut self) {
        for ask in spoken::asked(self.island.hwnd) {
            let Ask::Press(id) = ask else {
                continue;
            };
            // Gone meanwhile, or another in its place: nothing is pressed.
            let shown = self.island.alerts.shown.as_ref();
            let shown = shown.filter(|alert| self.island.state == State::Alert && aloud(alert));
            let pressed = shown.and_then(|alert| {
                let mut all = buttons(alert).into_iter();
                all.find(|(_, action)| number(alert, &format!("{action:?}")) == id)
            });
            if let Some((_, action)) = pressed {
                self.act(action);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::decision::{Answered, Button, Decision};
    use super::*;

    fn asks(id: &str) -> Alert {
        Alert {
            key: "task-ask",
            id: id.into(),
            title: "Claude asks".into(),
            subtitle: "To change a task".into(),
            decision: Some(Box::new(Decision {
                code: Some("Смета".into()),
                buttons: vec![
                    Button::new("Deny", Action::Decide(7)),
                    Button::new("Allow", Action::Decide(8)),
                ],
                ..Decision::default()
            })),
            ..Alert::default()
        }
    }

    #[test]
    fn an_alert_is_said_once() {
        let mut alert = asks("1");
        let words = Said::next(None, &alert).unwrap();
        assert_eq!(words, "Claude asks. To change a task. Смета");
        let mut said = Said::of(&alert);
        // Its line counts on: nothing new.
        alert.subtitle = "9 minutes left".into();
        assert_eq!(Said::next(Some(&said), &alert), None);
        // Another of its kind, and its answer.
        assert!(Said::next(Some(&said), &asks("2")).is_some());
        alert.decision.as_mut().unwrap().answered = Some(Answered {
            allowed: true,
            word: "Allowed".into(),
            at: std::time::Instant::now(),
        });
        assert_eq!(Said::next(Some(&said), &alert).unwrap(), plain("Allowed"));
        said = Said::of(&alert);
        assert_eq!(Said::next(Some(&said), &alert), None);
        assert!(buttons(&alert).is_empty());
    }

    #[test]
    fn a_button_is_the_alerts_own() {
        let (one, other) = (asks("1"), asks("2"));
        let ids = |alert: &Alert| {
            let all = nodes(alert, [0.0; 4], |_| None);
            assert_eq!(all.len(), 3);
            all.into_iter().map(|n| n.id).collect::<Vec<_>>()
        };
        // Pressed as another comes, it does not answer that one.
        assert!(ids(&one).iter().all(|id| !ids(&other).contains(id)));
    }

    #[test]
    fn the_volume_and_a_song_are_not_said() {
        for key in [super::super::osd::KEY, "keyboard", "track"] {
            let alert = Alert {
                key,
                ..Alert::default()
            };
            assert!(!aloud(&alert));
        }
    }
}
