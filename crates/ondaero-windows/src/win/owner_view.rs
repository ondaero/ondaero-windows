// SPDX-License-Identifier: GPL-3.0-or-later

//! A shared space handed over to another of its people: whom, what it means, and the offer that waits for their
//! answer. Nobody becomes its owner before they say yes (`owner_offer` in ondaero-hub).

use super::{Dialog, Edit, Hit, Over, Painter, RADIUS, TasksWindow, member_role, tr};
use crate::invites::Given;
use crate::planner::{self, Lang, Member};

/// The most people shown at once; the arrows lead to the others.
const ROWS: usize = 5;
const ROW: f64 = 42.0;
const TICK: f64 = 42.0;
const PAGER: f64 = 36.0;

impl TasksWindow {
    /// Who may become the owner of `space`.
    fn heirs(&self, space: &str) -> Vec<&Member> {
        let of = |m: &&Member| m.space == space && m.person != self.board.me.0 && m.role != "owner";
        self.board.members.iter().filter(of).collect()
    }

    pub(super) fn may_hand_over(&self, space: &str) -> bool {
        self.board.teams()
            && self.board.team.is_some_and(|team| team.owner_offers)
            && self.board.role(space) == "owner"
            && !self.heirs(space).is_empty()
    }

    fn handed(&self) -> &str {
        self.managed_space["space_id"].as_str().unwrap_or_default()
    }

    fn offered(&self) -> Option<&Given> {
        self.board.invites.given_for(self.handed())
    }

    pub(super) fn open_hand_over(&mut self, space: &str) {
        if !self.may_hand_over(space) {
            return;
        }
        self.finish_edit(true);
        self.managed_space = serde_json::json!({"space_id": space});
        self.recipient = None;
        self.team_page = 0;
        self.dialog_sure = false;
        self.dialog = Some(Dialog::HandOver);
        self.over = Some(Over::Dialog);
        self.focus = Some(if self.offered().is_some() {
            Hit::DialogNo
        } else {
            Hit::DialogPick(0)
        });
    }

    /// The dialog's words and its two buttons.
    pub(super) fn hand_over_words(&self, lang: Lang) -> (String, &'static str, &'static str) {
        let place = self.board.space_name(self.handed());
        let Some(given) = self.offered() else {
            let words = tr(
                "Who becomes the owner of \u{201C}{place}\u{201D}? If they agree, you become an editor: you can no \
                 longer invite or remove people, or rename or delete the space, and only the new owner can give \
                 this back. Lists, tasks and files stay as they are.",
            );
            return (
                words.replace("{place}", &place),
                "Offer ownership",
                "Cancel",
            );
        };
        let day = super::super::tasks_hub::day_of(given.until_ms)
            .map(|day| planner::plain_date(day, lang))
            .unwrap_or_default();
        let words = tr(
            "{name} becomes the owner of \u{201C}{place}\u{201D} if they agree. Until then you own it. The offer \
             lasts until {day}.",
        );
        let words = words
            .replace("{name}", &given.name)
            .replace("{place}", &place)
            .replace("{day}", &day);
        (words, "Cancel the offer", "Close")
    }

    /// The people on the page in sight (their places among all), how many pages, and which one.
    fn heirs_page(&self, count: usize, room: f64) -> (std::ops::Range<usize>, usize, usize) {
        let fit = |room: f64| ((room / ROW).floor().max(1.0) as usize).min(ROWS);
        let mut per = fit(room);
        if count > per {
            per = fit(room - PAGER);
        }
        let pages = count.div_ceil(per).max(1);
        let page = self.team_page.min(pages - 1);
        (page * per..((page + 1) * per).min(count), pages, page)
    }

    /// How tall the people and the tick are, in a window with `room` left for them.
    pub(super) fn hand_over_height(&self, room: f64) -> f64 {
        if self.offered().is_some() {
            return 0.0;
        }
        let count = self.heirs(self.handed()).len();
        let (shown, pages, _) = self.heirs_page(count, room - TICK);
        // As tall on the last page, so that the arrows stay under the pointer.
        let rows = if pages > 1 {
            self.heirs_page_size(count, room - TICK)
        } else {
            shown.len()
        };
        rows as f64 * ROW + if pages > 1 { PAGER } else { 0.0 } + TICK
    }

    fn heirs_page_size(&self, count: usize, room: f64) -> usize {
        let fit = |room: f64| ((room / ROW).floor().max(1.0) as usize).min(ROWS);
        if count > fit(room) {
            fit(room - PAGER)
        } else {
            count
        }
    }

    pub(super) fn draw_hand_over(&self, p: &Painter, [x, mut y, inner]: [f64; 3], room: f64) {
        if self.offered().is_some() {
            return;
        }
        let (s, ui) = (p.s, p.ui);
        let heirs = self.heirs(self.handed());
        let (shown, pages, page) = self.heirs_page(heirs.len(), room - TICK);
        let per = self.heirs_page_size(heirs.len(), room - TICK);
        for (row, i) in shown.enumerate() {
            let person = heirs[i];
            let c = [x, y + row as f64 * ROW * s, inner, 38.0 * s];
            p.choice(c, self.recipient.as_ref() == Some(&person.person));
            p.avatar(
                &person.name,
                [x + 10.0 * s, c[1] + 8.0 * s, 22.0 * s, 22.0 * s],
            );
            let role = tr(member_role(&person.role));
            let right = p.measure(&role, &p.f.small) + 22.0 * s;
            let wide = inner - 56.0 * s - right;
            p.text_mid(&person.name, &p.f.body, x + 44.0 * s, c, ui.text, wide);
            p.text_right(&role, &p.f.small, x + inner - 12.0 * s, c, ui.muted);
            p.hit(c, Hit::DialogPick(i));
            p.ring_if(Hit::DialogPick(i), c, RADIUS * s);
        }
        y += per as f64 * ROW * s;
        if pages > 1 {
            let side = 32.0 * s;
            if page > 0 {
                let c = [x, y, side, side];
                p.button_icon(c, "isle-chevron-left-symbolic", Hit::TeamPage(page - 1));
            }
            if page + 1 < pages {
                let c = [x + inner - side, y, side, side];
                p.button_icon(c, "isle-chevron-right-symbolic", Hit::TeamPage(page + 1));
            }
            let n = format!("{} / {pages}", page + 1);
            let at = x + (inner - p.measure(&n, &p.f.small)) / 2.0;
            p.text_mid(&n, &p.f.small, at, [x, y, inner, side], ui.muted, inner);
            y += PAGER * s;
        }
        self.draw_tick(p, [x, y, inner], "I understand that I stop being the owner");
    }

    /// The one pressed or stepped to in the list.
    pub(super) fn pick_heir(&mut self, at: usize) {
        let space = self.handed().to_owned();
        self.recipient = self.heirs(&space).get(at).map(|m| m.person.clone());
        self.error = None;
    }

    /// The dialog's main button: the offer made, or taken back.
    pub(super) fn hand_over(&mut self) {
        let space = self.handed().to_owned();
        let asked = if let Some(given) = self.offered() {
            let id = given.id.clone();
            self.request_team("owner_cancel", serde_json::json!({"offer_id": id}))
        } else {
            let heir = self
                .recipient
                .clone()
                .filter(|id| self.heirs(&space).iter().any(|m| m.person == *id));
            let Some(person) = heir else {
                self.error = Some((Edit::Dialog, "Choose who becomes the owner"));
                return;
            };
            if !self.dialog_sure {
                self.error = Some((Edit::Dialog, "Tick the box above first"));
                return;
            }
            self.request_team(
                "owner_offer",
                serde_json::json!({"space_id": space, "person_id": person}),
            )
        };
        if asked {
            self.close_over(false);
        } else {
            self.error = Some((Edit::Dialog, "Try again later"));
        }
    }
}
