// SPDX-License-Identifier: GPL-3.0-or-later

//! The people of a shared space or board and the invitations nobody answered yet. Whoever owns the space opens one of
//! them: what they may do here is changed on the spot, they are taken out (their work handed on first, if the hub can),
//! or the invitation is taken back.

use super::{Hit, Over, Painter, RADIUS, TasksWindow, member_role, team_pages, tr};
use crate::planner::{self, Member};
use serde_json::{Value, json};

const ROW: f64 = 42.0;

/// An invitation mailed and not answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Mailed {
    email: String,
    viewer: bool,
    /// The one board it is for, by the hub's id, and its name; else the whole space.
    board: Option<(String, String)>,
    until_ms: i64,
}

/// Whose page is open in the window of people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Opened {
    /// The space (or `board:` and the list) they are in, and who.
    Person {
        space: String,
        person: String,
    },
    Invited(Mailed),
}

enum Line<'a> {
    Member(&'a Member),
    Mailed(&'a Mailed),
}

impl TasksWindow {
    fn owns(&self, space: &str) -> bool {
        self.board.role(space) == "owner" && self.board.teams()
    }

    /// Who is listed: the people, then whoever was invited and did not answer.
    fn lines(&self, anchor: u32) -> Vec<Line<'_>> {
        let Some(space) = self.inviting.as_deref() else {
            return Vec::new();
        };
        let mut lines: Vec<Line> = if self.board_only {
            self.people(anchor).into_iter().map(Line::Member).collect()
        } else {
            let here = self.board.members.iter().filter(|m| m.space == space);
            here.map(Line::Member).collect()
        };
        if self.owns(space) {
            let list = self.board.list(anchor).map(|l| l.hub.as_str());
            let here = self.mailed.iter().filter(|one| {
                !self.board_only || one.board.as_ref().map(|(id, _)| id.as_str()) == list
            });
            lines.extend(here.map(Line::Mailed));
        }
        lines
    }

    pub(super) fn line_count(&self, anchor: u32) -> usize {
        self.lines(anchor).len()
    }

    /// Who of them has a page: whoever this person may change.
    fn opens(&self, line: &Line) -> Option<Opened> {
        match line {
            // On a board's own list, whoever is of the whole team is changed with the team.
            Line::Member(m)
                if m.role != "owner"
                    && m.person != self.board.me.0
                    && self.inviting.as_deref().is_some_and(|s| self.owns(s))
                    && (!self.board_only || m.space.starts_with("board:")) =>
            {
                Some(Opened::Person {
                    space: m.space.clone(),
                    person: m.person.clone(),
                })
            }
            Line::Member(_) => None,
            Line::Mailed(one) => Some(Opened::Invited((*one).clone())),
        }
    }

    pub(super) fn open_line(&mut self, at: usize) {
        let Some(Over::Team(anchor)) = self.over else {
            return;
        };
        let opened = self.lines(anchor).get(at).and_then(|l| self.opens(l));
        if let Some(opened) = opened {
            self.focus = Some(Hit::TeamBack);
            self.team_open = Some(opened);
            self.team_out = false;
            self.recipient = None;
            self.heir_page = 0;
        }
    }

    /// A step back from a person's page; `false` if none was open.
    pub(super) fn team_back(&mut self) -> bool {
        if !matches!(self.over, Some(Over::Team(_))) || self.team_open.is_none() {
            return false;
        }
        if self.team_out {
            self.team_out = false;
            self.recipient = None;
        } else {
            self.team_open = None;
        }
        self.focus = Some(if self.team_open.is_some() {
            Hit::TeamBack
        } else {
            Hit::TeamTab(false)
        });
        true
    }

    /// The hub is asked what was mailed and not answered.
    pub(super) fn ask_mailed(&mut self) {
        let Some(space) = self.inviting.clone().filter(|s| self.owns(s)) else {
            return;
        };
        if self.board.email_invites {
            let id = super::super::tasks_hub::new_id();
            self.board.outbox.push(
                json!({"t": "team", "op": "invites_mailed", "request_id": id, "space_id": space}),
            );
            self.mailed_ask = Some(id);
        }
    }

    /// Its answer. An older hub knows no such question: nothing is listed then.
    pub(super) fn mailed_heard(&mut self, message: &Value) {
        if message["op"] != "invites_mailed"
            || message["request_id"].as_str() != self.mailed_ask.as_deref()
        {
            return;
        }
        self.mailed_ask = None;
        self.mailed = message["result"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|one| {
                Some(Mailed {
                    email: one["email"].as_str()?.to_owned(),
                    viewer: one["role"] == "viewer",
                    board: one["list_id"].as_str().map(|id| {
                        let name = one["list_name"].as_str().unwrap_or_default();
                        (id.to_owned(), name.to_owned())
                    }),
                    until_ms: one["expires_ms"].as_i64().unwrap_or_default(),
                })
            })
            .collect();
    }

    fn opened_member(&self) -> Option<&Member> {
        let Some(Opened::Person { space, person }) = &self.team_open else {
            return None;
        };
        let of = |m: &&Member| m.space == *space && m.person == *person;
        self.board.members.iter().find(of)
    }

    /// What is still to do here by whoever is taken out.
    fn left_by(&self, member: &Member) -> usize {
        let here = |list: u32| {
            self.board.list(list).is_some_and(|l| {
                l.space == member.space || format!("board:{}", l.hub) == member.space
            })
        };
        let tasks = self.board.tasks.iter();
        tasks
            .filter(|t| !t.done && t.assignees.contains(&member.person) && here(t.list))
            .count()
    }

    /// Who could go on with it: whoever may change tasks here.
    fn next_hands(&self, member: &Member) -> Vec<&Member> {
        // A board's guest has nobody to hand to: the hub takes that for a whole space only.
        if member.space.starts_with("board:")
            || !self.board.team.is_some_and(|team| team.space_journal)
            || self.left_by(member) == 0
        {
            return Vec::new();
        }
        let of = |m: &&Member| {
            m.space == member.space && m.person != member.person && m.role != "viewer"
        };
        self.board.members.iter().filter(of).collect()
    }

    /// How tall a person's page is, in pixels at 96 DPI; the list keeps its own height.
    pub(super) fn person_height(&self) -> Option<f64> {
        self.team_open.as_ref()?;
        let hands = match self.opened_member().filter(|_| self.team_out) {
            Some(m) => self.next_hands(m).len(),
            None => 0,
        };
        Some(if hands > 0 {
            300.0 + ROW * (hands + 1).min(5) as f64
        } else {
            290.0
        })
    }

    pub(super) fn draw_members(
        &self,
        p: &Painter,
        anchor: u32,
        [x, mut y, w, end]: [f64; 4],
    ) -> (usize, usize) {
        let (s, ui) = (p.s, p.ui);
        let lines = self.lines(anchor);
        let (page, pages, per) = team_pages(lines.len(), (end - y) / s, self.team_page);
        for (i, line) in lines.iter().enumerate().skip(page * per).take(per) {
            let row = [x, y, w, 40.0 * s];
            let opens = self.opens(line).is_some();
            let hit = Hit::TeamLine(i);
            if opens {
                let wide = [x - 8.0 * s, y, w + 16.0 * s, 40.0 * s];
                p.ink().tint(wide, RADIUS * s, p.state(hit));
                p.hit(wide, hit);
                p.ring_if(hit, wide, RADIUS * s);
            }
            let (name, label) = match line {
                Line::Member(m) => {
                    let role = tr(member_role(&m.role));
                    let label = if self.board_only {
                        let of = if m.space.starts_with("board:") {
                            "Board only"
                        } else {
                            "Entire team"
                        };
                        format!("{} · {role}", tr(of))
                    } else {
                        role
                    };
                    (m.name.as_str(), label)
                }
                Line::Mailed(one) => (one.email.as_str(), tr("No answer yet")),
            };
            let mut right = x + w;
            // Every owner's row keeps the arrow's place, so that the words stay in one column.
            if self.inviting.as_deref().is_some_and(|s| self.owns(s)) {
                if opens {
                    let at = right - 16.0 * s;
                    p.icon(
                        "isle-chevron-right-symbolic",
                        at,
                        y + 12.0 * s,
                        16.0 * s,
                        ui.muted,
                    );
                }
                right -= 24.0 * s;
            }
            if let Line::Member(m) = line
                && self.board.files.ready
            {
                if m.person != self.board.me.0 {
                    // The person's own send button, at the row's end.
                    let to = crate::people_files::key(&m.person);
                    p.button_icon(
                        [right - 32.0 * s, y + 4.0 * s, 32.0 * s, 32.0 * s],
                        "isle-send-symbolic",
                        Hit::FilesPress(super::files_view::Press::To(to)),
                    );
                }
                right -= 38.0 * s;
            }
            let wide = (p.measure(&label, &p.f.small) + 8.0 * s).min((right - x) * 0.5);
            if matches!(line, Line::Member(_)) {
                p.avatar(name, [x, y + 9.0 * s, 22.0 * s, 22.0 * s]);
            } else {
                p.icon("isle-mail", x + 2.0 * s, y + 11.0 * s, 18.0 * s, ui.muted);
            }
            let room = right - wide - x - 44.0 * s;
            p.text_mid(name, &p.f.body, x + 34.0 * s, row, ui.text, room);
            p.text_right(&label, &p.f.small, right, row, ui.muted);
            y += ROW * s;
        }
        (page, pages)
    }

    /// One person's page, or one invitation's, in the window of people: `r` is what is inside its edges.
    pub(super) fn draw_person(&self, p: &Painter, [x, mut y, w, end]: [f64; 4]) {
        let (s, ui) = (p.s, p.ui);
        p.button_icon(
            [x - 6.0 * s, y, 32.0 * s, 32.0 * s],
            "isle-chevron-left-symbolic",
            Hit::TeamBack,
        );
        let title = |words: &str| {
            let row = [x + 34.0 * s, y, w - 76.0 * s, 32.0 * s];
            p.text_mid(words, &p.f.title, row[0], row, ui.text, row[2]);
        };
        let foot = [x, end - 38.0 * s, w, 38.0 * s];
        if let Some(Opened::Invited(one)) = &self.team_open {
            title(&one.email);
            y += 46.0 * s;
            let day = super::super::tasks_hub::day_of(one.until_ms)
                .map(|day| planner::plain_date(day, p.lang))
                .unwrap_or_default();
            let place = match &one.board {
                Some((_, name)) => {
                    format!("{} \u{201C}{name}\u{201D}", tr("Invited to the board"))
                }
                None => tr("Invited to the whole workspace"),
            };
            let role = tr(if one.viewer { "View only" } else { "Can edit" });
            let until = tr("No answer yet. The invitation lasts until {day}.");
            for words in [
                format!("{place} · {role}"),
                until.replace("{day}", &day),
                tr("Taken back, the link and the code in the email no longer work."),
            ] {
                y += p.wrapped(&words, &p.f.body, x, y, w, ui.text) + 8.0 * s;
            }
            p.grave_button(foot, "Take back the invitation", Hit::MemberOut);
            return;
        }
        let Some(m) = self.opened_member() else {
            p.text(
                "No longer a member here",
                &p.f.body,
                x,
                y + 46.0 * s,
                ui.muted,
                w,
            );
            return;
        };
        title(&m.name);
        y += 46.0 * s;
        let board = m.space.starts_with("board:");
        if !self.team_out {
            p.text("What they may do here", &p.f.small, x, y, ui.muted, w);
            y += 24.0 * s;
            let half = (w - 8.0 * s) / 2.0;
            let viewer = m.role == "viewer";
            for (i, label) in ["Can edit", "View only"].into_iter().enumerate() {
                let at = [x + i as f64 * (half + 8.0 * s), y, half, 34.0 * s];
                let hit = Hit::MemberRole(i == 1);
                p.pill_button(at, "", label, hit, viewer == (i == 1));
            }
            y += 42.0 * s;
            let words = if viewer {
                "Can only look, not change anything"
            } else {
                "Can add, change and complete tasks"
            };
            y += p.wrapped(words, &p.f.small, x, y, w, ui.muted) + 4.0 * s;
            p.wrapped(
                "A change works at once on all of their devices.",
                &p.f.small,
                x,
                y,
                w,
                ui.muted,
            );
            let label = if board {
                "Remove from the board"
            } else {
                "Remove from the workspace"
            };
            p.pill_button(foot, "isle-member-out", label, Hit::MemberOut, false);
            return;
        }
        let words = tr(if board {
            "{name} loses this board at once. Tasks stay, but are no longer assigned to them. Only a new invitation \
             brings them back."
        } else {
            "{name} loses every list of this workspace at once. Their own tasks and other workspaces are not touched. \
             Only a new invitation brings them back."
        });
        let words = words.replace("{name}", &m.name);
        y += p.wrapped(&words, &p.f.body, x, y, w, ui.text) + 12.0 * s;
        let hands = self.next_hands(m);
        if !hands.is_empty() {
            let asked = tr("Unfinished tasks here: {count}. Who takes them over?");
            let asked = asked.replace("{count}", &self.left_by(m).to_string());
            p.text(&asked, &p.f.small, x, y, ui.muted, w);
            y += 24.0 * s;
            let count = hands.len() + 1;
            let room = foot[1] - 10.0 * s - y;
            let (page, pages, per) = team_pages(count, room / s, self.heir_page);
            for i in (page * per..count).take(per) {
                let hand = i.checked_sub(1).map(|i| hands[i]);
                let c = [x, y, w, 38.0 * s];
                p.choice(c, self.recipient.as_ref() == hand.map(|m| &m.person));
                let name = match hand {
                    None => tr("Nobody: they stay unassigned"),
                    Some(m) if m.person == self.board.me.0 => {
                        format!("{} ({})", m.name, tr("you"))
                    }
                    Some(m) => m.name.clone(),
                };
                let mut left = x + 12.0 * s;
                if let Some(m) = hand {
                    p.avatar(&m.name, [left, y + 8.0 * s, 22.0 * s, 22.0 * s]);
                    left += 32.0 * s;
                }
                p.text_mid(&name, &p.f.body, left, c, ui.text, x + w - left - 12.0 * s);
                p.hit(c, Hit::NextHands(i));
                p.ring_if(Hit::NextHands(i), c, RADIUS * s);
                y += ROW * s;
            }
            self.draw_pager(p, [x, foot[1] - 42.0 * s, w], page, pages);
        }
        let half = (w - 8.0 * s) / 2.0;
        p.pill_button(
            [x, foot[1], half, foot[3]],
            "",
            "Cancel",
            Hit::MemberStay,
            false,
        );
        let yes = [x + half + 8.0 * s, foot[1], half, foot[3]];
        p.grave_button(yes, "Close access", Hit::MemberOutYes);
    }

    /// The arrows to the other pages of people, and which page this is.
    pub(super) fn draw_pager(&self, p: &Painter, [x, y, w]: [f64; 3], page: usize, pages: usize) {
        if pages < 2 {
            return;
        }
        let s = p.s;
        let (wide, row) = (36.0 * s, [x, y, w, 32.0 * s]);
        if page > 0 {
            let c = [x, y, wide, row[3]];
            p.button_icon(c, "isle-chevron-left-symbolic", Hit::TeamPage(page - 1));
        }
        if page + 1 < pages {
            let c = [x + w - wide, y, wide, row[3]];
            p.button_icon(c, "isle-chevron-right-symbolic", Hit::TeamPage(page + 1));
        }
        let n = format!("{} / {pages}", page + 1);
        let at = x + (w - p.measure(&n, &p.f.small)) / 2.0;
        p.text_mid(&n, &p.f.small, at, row, p.ui.muted, w);
    }

    pub(super) fn pick_hands(&mut self, at: usize) {
        let hands = self.opened_member().map(|m| self.next_hands(m));
        let chosen = at
            .checked_sub(1)
            .and_then(|i| hands?.get(i).map(|m| m.person.clone()));
        self.recipient = chosen;
    }

    /// A press on the page of a person or an invitation.
    pub(super) fn member_press(&mut self, hit: Hit) {
        if self.team_request.is_some() {
            return;
        }
        if let Some(Opened::Invited(one)) = self.team_open.clone() {
            let Some(space) = self.inviting.clone() else {
                return;
            };
            if hit == Hit::MemberOut && self.owns(&space) {
                let mut ask = json!({"space_id": space, "email": one.email});
                if let Some((list, _)) = &one.board {
                    ask["list_id"] = json!(list);
                }
                let said = tr("The invitation for {email} is taken back.");
                self.team_said = Some(said.replace("{email}", &one.email));
                self.request_team("invite_email_revoke", ask);
                self.team_back();
            }
            return;
        }
        let Some(m) = self.opened_member().cloned() else {
            return;
        };
        match hit {
            Hit::MemberRole(viewer) => {
                let role = if viewer { "viewer" } else { "editor" };
                if m.role != role {
                    let ask = json!({"space_id": m.space, "person_id": m.person, "role": role});
                    let words = tr("{name}: now \u{201C}{role}\u{201D}.");
                    let words = words.replace("{role}", &tr(member_role(role)));
                    self.team_said = Some(words.replace("{name}", &m.name));
                    self.request_team("member_role", ask);
                }
            }
            Hit::MemberOut => {
                self.team_out = true;
                self.recipient = None;
                self.heir_page = 0;
                self.focus = Some(Hit::MemberStay);
            }
            Hit::MemberOutYes if self.team_out => {
                let mut ask = json!({"space_id": m.space, "person_id": m.person});
                let hands = self.next_hands(&m);
                let to = hands
                    .iter()
                    .find(|h| Some(&h.person) == self.recipient.as_ref());
                let mut said = tr("{name} is no longer here.").replace("{name}", &m.name);
                if let Some(to) = to {
                    ask["hand_to"] = json!(to.person);
                    let words = tr("Tasks handed to {to}: {count}.");
                    let words = words.replace("{to}", &to.name);
                    let words = words.replace("{count}", &self.left_by(&m).to_string());
                    said = format!("{said} {words}");
                }
                self.team_said = Some(said);
                self.request_team("member_remove", ask);
                self.team_out = false;
                self.team_back();
            }
            _ => {}
        }
    }

    /// The window of people open again where it was, for whoever closes what came over it.
    pub(super) fn team_reset(&mut self) {
        self.team_open = None;
        self.team_out = false;
        self.heir_page = 0;
        self.mailed.clear();
        self.mailed_ask = None;
        self.ask_mailed();
    }

    /// What someone who does not own the space may do there.
    pub(super) fn own_rights(&self, space: &str) -> Option<&'static str> {
        match self.board.role(space) {
            "viewer" => {
                Some("You may only look here. To change tasks, ask the owner to let you edit.")
            }
            "editor" => Some(
                "You may change lists and tasks. The owner invites people and sets what they may do.",
            ),
            _ => None,
        }
    }
}
