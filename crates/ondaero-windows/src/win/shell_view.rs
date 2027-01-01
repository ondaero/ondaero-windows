// SPDX-License-Identifier: GPL-3.0-or-later

//! What is round the page in the Tasks window: the black island with the places at its top, the rail with the spaces
//! and lists at its left (a drawer in a narrow window), and the person's own menu under their circle.

use super::nav::blocks::Go;
use super::*;

/// The rail's items: their left, their width, and the room between two.
const LEFT: f64 = blocks::RAIL_LEFT;
const GAP: f64 = 2.0;
/// A label's room above it, and its own height.
const LABEL: (f64, f64) = (8.0, 34.0);
/// The drawer: its left, and how much wider than the rail's items it is on each side.
const DRAWER: f64 = 8.0;

/// What the person's own menu offers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Own {
    SignIn,
    Files,
    Settings,
    Theme(Theme),
}

/// The rail's things one under another.
struct Column {
    y: f64,
    s: f64,
    /// How wide what stands in it is.
    wide: f64,
}

impl Column {
    fn item(&mut self) -> [f64; 4] {
        let r = [LEFT * self.s, self.y, self.wide, blocks::ROW * self.s];
        self.y += (blocks::ROW + GAP) * self.s;
        r
    }

    fn label(&mut self) -> [f64; 4] {
        self.y += LABEL.0 * self.s;
        let r = [LEFT * self.s, self.y, self.wide, LABEL.1 * self.s];
        self.y += LABEL.1 * self.s;
        r
    }
}

/// The two round buttons at a label's end: its last, and the one before it.
fn label_buttons(r: [f64; 4], s: f64) -> [[f64; 4]; 2] {
    let d = 28.0 * s;
    let y = r[1] + (r[3] - d) / 2.0;
    let last = r[0] + r[2] - 34.0 * s;
    [[last, y, d, d], [last - 28.0 * s, y, d, d]]
}

/// Who the person is and whether something waits for them, for the island of every half of the window.
pub fn tell_island(board: &Board) {
    let me = &board.me.1;
    blocks::set_person((!me.trim().is_empty()).then(|| (initials(me), person_color(me))));
    blocks::set_unread(board.unseen() > 0);
    blocks::set_hot(board.any_hot());
}

impl TasksWindow {
    /// Whether the page shows what is assigned to the person.
    pub(super) fn mine(&self) -> bool {
        self.view == View::All
            && self.scope.is_none()
            && !self.board.me.0.is_empty()
            && self.assignee.as_deref() == Some(&self.board.me.0)
    }

    /// The island's place the page is, if it is one of them.
    pub(super) fn place(&self) -> Option<Go> {
        Some(match self.view {
            View::MyDay => Go::MyDay,
            View::Next7 => Go::Next7,
            View::All if self.mine() => Go::Assigned,
            View::All => Go::All,
            View::Hot => Go::Hot,
            View::Calendar => Go::Calendar,
            _ => return None,
        })
    }

    /// What a place of the island is among the window's own targets.
    pub(super) fn go_hit(go: Go) -> Hit {
        match go {
            Go::Drawer => Hit::Collapse,
            Go::MyDay => Hit::Nav(View::MyDay),
            Go::Next7 => Hit::Nav(View::Next7),
            Go::All => Hit::Nav(View::All),
            Go::Hot => Hit::Nav(View::Hot),
            Go::Assigned => Hit::Mine,
            Go::Calendar => Hit::Nav(View::Calendar),
            Go::Search => Hit::Search,
            Go::New => Hit::NewTask,
            Go::Bell => Hit::Bell,
            Go::Person => Hit::Person,
        }
    }

    /// The island's place pressed in Settings: this window shows it.
    pub fn go_to(&mut self, go: Go) {
        if self.over.is_some() {
            self.close_over(false);
        }
        self.activate(Self::go_hit(go), false);
    }

    /// How many open tasks the place in sight has.
    fn place_count(&self, p: &Painter) -> usize {
        let mine = self.mine();
        if self.view == View::Calendar {
            return 0;
        }
        self.board
            .tasks_in(self.view, p.now.day)
            .iter()
            .filter(|t| !t.done && (!mine || t.assignees.contains(&self.board.me.0)))
            .filter(|t| self.view != View::All || mine || self.board.in_all(t.list))
            .count()
    }

    pub(super) fn draw_island(&self, p: &Painter) {
        tell_island(&self.board);
        // The page in sight keeps its place, its last task done too.
        if self.view == View::Hot {
            blocks::set_hot(true);
        }
        let ink = p.ink();
        let mut items: Vec<Go> = Vec::new();
        if self.narrow() {
            items.push(Go::Drawer);
        }
        items.extend(Go::places());
        let chosen = self.place();
        let count = chosen.map_or(0, |_| self.place_count(p));
        let bar = blocks::bar(
            f64::from(self.size.0),
            p.s,
            &items,
            (chosen, count),
            &|words, bold| ink.bar_words(words, bold),
        );
        ink.island(&bar, count, blocks::unread(), &|go| nav::State {
            selected: chosen == Some(go),
            ..p.state(Self::go_hit(go))
        });
        p.hit(bar.body, Hit::Scrim.not_scrim());
        for (go, r, _) in &bar.items {
            p.hit(*r, Self::go_hit(*go));
        }
        // In a window with room for the rail, what folds it is over it.
        if !self.narrow() {
            let r = [16.0 * p.s, 10.0 * p.s, 36.0 * p.s, 36.0 * p.s];
            p.button_icon(r, "isle-panel", Hit::Collapse);
        }
    }

    /// The spaces with their lists, the person's own lists and views, and what else is reached from here. `over`: as
    /// a drawer over the page.
    pub(super) fn draw_rail(&self, p: &Painter, over: bool) {
        let (s, ui) = (p.s, p.ui);
        let ink = p.ink();
        let h = f64::from(self.size.1);
        let top = BAR * s;
        let wide = (self.menu_units() - LEFT) * s;
        let mut clip = [0.0, top, self.rail_width(over), h - top];
        if over {
            let wide = self.rail_width(true) - DRAWER * s;
            let r = [DRAWER * s, top + 2.0 * s, wide, h - top - 12.0 * s];
            ink.raised(r, blocks::BLOCK_RADIUS);
            p.hit(r, Hit::Scrim.not_scrim());
            clip = [r[0], r[1] + 6.0 * s, r[2], r[3] - 12.0 * s];
        }
        // What is not a list stands at the menu's foot; a low window has no room for that, and it goes by with the rest.
        let lines = self.rail_foot();
        let foot = (lines.len() as f64 * (blocks::ROW + GAP) + 13.0) * s;
        let stands = !lines.is_empty() && clip[3] > foot + 260.0 * s;
        if stands {
            clip[3] -= foot;
            let y = clip[1] + clip[3];
            p.fill(
                [
                    LEFT * s + blocks::RAIL_PAD * s,
                    y,
                    wide - 2.0 * blocks::RAIL_PAD * s,
                    s,
                ],
                0.0,
                ui.line,
            );
            let mut column = Column {
                y: y + 7.0 * s,
                s,
                wide,
            };
            self.draw_foot(p, &mut column, &lines);
        }
        p.clip(clip);
        let from = top + 16.0 * s;
        let mut column = Column {
            y: from - self.menu_scroll,
            s,
            wide,
        };
        self.rail_state(p, &mut column);
        self.rail_pinned(p, &mut column);
        self.rail_spaces(p, &mut column);
        self.rail_lists(p, &mut column);
        self.rail_views(p, &mut column);
        self.rail_rest(p, &mut column);
        if !stands {
            column.y += 10.0 * s;
            self.draw_foot(p, &mut column, &lines);
        }
        p.unclip();
        let used = column.y + self.menu_scroll + 20.0 * s;
        let most = (used - clip[1] - clip[3]).max(0.0);
        self.most_menu.set(most);
        if most > 0.0 && self.pointer.0 < clip[0] + clip[2] && self.pointer.1 > top {
            let track = clip[3] - 16.0 * s;
            let thumb = (track * clip[3] / (clip[3] + most)).max(32.0 * s);
            let at = (track - thumb) * (self.menu_scroll / most).min(1.0);
            let bar = [
                clip[0] + clip[2] - 5.0 * s,
                clip[1] + 8.0 * s + at,
                3.0 * s,
                thumb,
            ];
            p.fill(bar, 1.5 * s, ui.line);
        }
    }

    /// The hub out of reach, said above the lists; and signing in, where this computer has its tasks to itself.
    fn rail_state(&self, p: &Painter, column: &mut Column) {
        // While nothing has come from it yet, the page says so.
        if self.cut_off() && !self.waiting() {
            column.y += 6.0 * p.s;
            self.rail_note(p, column, &self.cut_off_words());
        }
    }

    fn rail_note(&self, p: &Painter, column: &mut Column, words: &str) {
        let s = p.s;
        let x = (LEFT + blocks::RAIL_PAD) * s;
        let wide = column.wide - 2.0 * blocks::RAIL_PAD * s;
        column.y += p.wrapped(words, &p.f.small, x, column.y, wide, p.ui.muted) + 10.0 * s;
    }

    /// A line of words of its own, with the count it has.
    fn rail_line(
        &self,
        p: &Painter,
        column: &mut Column,
        words: &str,
        icon: Option<&'static str>,
        hit: Hit,
        count: usize,
    ) {
        let r = column.item();
        let words = tr(words);
        let item = blocks::RailItem {
            words: &words,
            count,
            icon,
            fresh: hit != Hit::HiddenMenu,
            ..Default::default()
        };
        let on = matches!(hit, Hit::Nav(view) if view == self.view);
        let state = nav::State {
            selected: on,
            ..p.state(hit)
        };
        p.ink().rail_item(r, item, state);
        p.hit(r, hit);
    }

    /// A field in the rail (a new list's name, a code), and what was wrong with what was typed in it.
    fn rail_field(&self, p: &Painter, column: &mut Column, edit: Edit, hint: &str) {
        let s = p.s;
        p.field(column.item(), &self.text, hint, true);
        if matches!(
            edit,
            Edit::NewList | Edit::NewWorkspace | Edit::NewTeamList(_) | Edit::RenameList(_)
        ) {
            p.symbols(column.item());
        }
        let yes = match edit {
            Edit::RenameList(_) => "Save",
            Edit::ClaimEmailInvite => "Join",
            _ => "Create",
        };
        column.y += 2.0 * s;
        self.entry_buttons(p, column.item(), yes);
        if let Some((failed, words)) = self.error
            && failed == edit
        {
            let x = (LEFT + blocks::RAIL_PAD) * s;
            let wide = column.wide - 2.0 * blocks::RAIL_PAD * s;
            column.y += p.wrapped(words, &p.f.small, x, column.y, wide, p.ui.danger) + 6.0 * s;
        }
    }

    /// A list, with its menu's ⋯ under the pointer (Tab reaches it when it doesn't show).
    fn rail_list(&self, p: &Painter, column: &mut Column, list: &planner::List, name: &str) {
        if self.edit == Some(Edit::RenameList(list.id)) {
            self.rail_field(p, column, Edit::RenameList(list.id), "List name");
            return;
        }
        let r = column.item();
        let (hit, menu) = (Hit::Nav(View::List(list.id)), Hit::ListMenu(list.id));
        let actions = !self.list_actions(list.id).is_empty();
        let lit = actions && (p.lit(hit) || p.lit(menu) || p.focus == Some(menu));
        let open = self.board.tasks_in(View::List(list.id), p.now.day);
        let item = blocks::RailItem {
            words: name,
            count: open.iter().filter(|t| !t.done).count(),
            depth: list.depth,
            more: lit.then(|| p.state(menu)),
            // Its space says it for all of its lists.
            mark: (!self.board.list_in_all(list)).then_some("isle-list-x"),
            ..Default::default()
        };
        let state = nav::State {
            selected: self.view == View::List(list.id),
            ..p.state(hit)
        };
        p.ink().rail_item(r, item, state);
        p.hit(r, hit);
        if actions {
            let m = blocks::rail_more(r, p.s);
            if lit {
                p.hit(m, menu);
            } else {
                p.hit_hidden(m, menu);
            }
        }
    }

    /// A group's name, which folds it (`fold`: whether it is open), and what is done with it at its end: `plus`
    /// always in sight, `more` under the pointer. `left`: how much is open in it while folded.
    #[allow(clippy::too_many_arguments)]
    fn rail_label(
        &self,
        p: &Painter,
        column: &mut Column,
        words: &str,
        fold: Option<(Hit, bool)>,
        plus: Option<Hit>,
        more: Option<Hit>,
        (left, here, icon): (usize, bool, Option<&'static str>),
    ) {
        let (s, ui) = (p.s, p.ui);
        let ink = p.ink();
        let r = column.label();
        let [last, before] = label_buttons(r, s);
        let slot = if plus.is_some() { before } else { last };
        let hit = fold.map(|(hit, _)| hit);
        let lit = hit.is_some_and(|hit| p.lit(hit) || p.focus == Some(hit))
            || more.is_some_and(|more| p.lit(more) || p.focus == Some(more));
        let end = if more.is_some() { slot[0] } else { last[0] };
        let press = [r[0], r[1] + 3.0 * s, end - r[0], r[3] - 6.0 * s];
        if let Some(hit) = hit {
            p.hit(press, hit);
            p.ring_if(hit, press, press[3] / 2.0);
        }
        let x = r[0] + blocks::RAIL_PAD * s;
        let tone = if here || lit { ui.text } else { ui.muted };
        let mark = 20.0 * s;
        let count = if left > 0 {
            left.to_string()
        } else {
            String::new()
        };
        let counted = if left > 0 {
            p.measure(&count, &p.f.small) + 8.0 * s
        } else {
            0.0
        };
        let marks = mark * if icon.is_some() { 2.0 } else { 1.0 } + counted;
        let mut at = x + ink.words(words, &p.f.nav.label, x, r, tone, end - x - marks) + 5.0 * s;
        if let Some(icon) = icon {
            p.icon(icon, at, r[1] + (r[3] - 12.0 * s) / 2.0, 12.0 * s, tone);
            at += 17.0 * s;
        }
        if let Some((_, open)) = fold
            && (!open || lit)
        {
            let icon = if open {
                "isle-chevron-down-symbolic"
            } else {
                "isle-chevron-right-symbolic"
            };
            p.icon(icon, at, r[1] + (r[3] - 14.0 * s) / 2.0, 14.0 * s, tone);
            at += 19.0 * s;
        }
        if left > 0 {
            ink.words(&count, &p.f.small, at, r, ui.muted, counted);
        }
        if let Some(more) = more {
            if lit {
                self.rail_button(p, slot, "isle-more", more);
            } else {
                p.hit_hidden(slot, more);
            }
        }
        if let Some(plus) = plus {
            self.rail_button(p, last, "isle-plus-symbolic", plus);
        }
    }

    fn rail_button(&self, p: &Painter, r: [f64; 4], icon: &'static str, hit: Hit) {
        let state = p.state(hit);
        let ink = p.ink();
        ink.tint(r, r[3] / 2.0, state);
        let size = 15.0 * p.s;
        let inset = (r[2] - size) / 2.0;
        let tone = if state.hover { p.ui.text } else { p.ui.muted };
        p.icon(icon, r[0] + inset, r[1] + inset, size, tone);
        p.hit(r, hit);
        p.ring_if(hit, r, r[3] / 2.0);
    }

    fn rail_pinned(&self, p: &Painter, column: &mut Column) {
        let pinned = self.board.pinned_lists();
        if pinned.is_empty() {
            return;
        }
        let from = column.y;
        self.rail_label(
            p,
            column,
            "Pinned lists",
            None,
            None,
            None,
            (0, false, None),
        );
        for list in pinned {
            // Lists of two spaces may be named alike: a shared one says whose it is.
            let name = if list.kind == Kind::Board {
                format!(
                    "{} \u{b7} {}",
                    list.name,
                    self.board.space_name(&list.space)
                )
            } else {
                list.name.clone()
            };
            self.rail_list(p, column, list, &name);
        }
        let wide = LEFT * p.s + column.wide;
        self.zone(p, [0.0, from, wide, column.y - from], Zone::Pinned);
    }

    /// Each shared space, with its lists; then what a new one takes.
    fn rail_spaces(&self, p: &Painter, column: &mut Column) {
        let teams = self.board.teams();
        for (i, space) in self.board.shared_spaces().into_iter().enumerate() {
            if self.board.space_hidden(&space.id) {
                continue;
            }
            let open = self.space_open_now(&space.id);
            let boards = || {
                self.board
                    .lists
                    .iter()
                    .filter(|l| l.space == space.id && l.kind == Kind::Board)
                    .filter(|l| !self.board.list_hidden(l))
            };
            // Folded, it says how much is open in its lists, and that one of them is in sight.
            let left = if open {
                0
            } else {
                let today = p.now.day;
                boards()
                    .map(|l| self.board.tasks_in(View::List(l.id), today))
                    .map(|tasks| tasks.iter().filter(|t| !t.done).count())
                    .sum()
            };
            let here = !open && self.space_here(&space.id);
            let pin = self.board.space_pinned(&space.id).then_some("isle-pin");
            let out = !self.board.space_in_all(&space.id);
            let pin = if out { Some("isle-list-x") } else { pin };
            self.rail_label(
                p,
                column,
                &space.name,
                Some((Hit::Workspace(i), open)),
                self.new_list_in(i),
                Some(Hit::WorkspaceMenu(i)),
                (left, here, pin),
            );
            if !open {
                continue;
            }
            let anchor = boards().next();
            let single = boards().count() == 1;
            if anchor.is_none() && self.people.as_ref() == Some(&space.id) {
                for m in self.board.members.iter().filter(|m| m.space == space.id) {
                    let words = format!("{} \u{b7} {}", m.name, tr(member_role(&m.role)));
                    self.rail_note(p, column, &words);
                }
            }
            for list in boards() {
                // The server names the initial board after the space.
                let main = tr("Main list");
                let name = if single && list.name == space.name {
                    &main
                } else {
                    &list.name
                };
                self.rail_list(p, column, list, name);
            }
            if let Some(edit) = anchor
                .map(|list| Edit::NewTeamList(list.id))
                .filter(|edit| self.edit == Some(*edit))
            {
                self.rail_field(p, column, edit, "List name");
            }
        }
        if self.edit == Some(Edit::NewWorkspace) {
            column.y += 8.0 * p.s;
            self.rail_field(p, column, Edit::NewWorkspace, "Workspace name");
        } else if teams && self.creating_workspace.is_some() {
            column.y += 8.0 * p.s;
            self.rail_note(p, column, "Creating workspace\u{2026}");
        }
        if !teams {
            return;
        }
        if let Some(status) = self
            .team_request
            .as_ref()
            .and_then(|(_, op, _)| mail_pending_label(op))
        {
            column.y += 8.0 * p.s;
            self.rail_note(p, column, status);
        }
        if self.edit == Some(Edit::ClaimEmailInvite) {
            column.y += 8.0 * p.s;
            self.rail_field(p, column, Edit::ClaimEmailInvite, "Invitation code");
        }
    }

    fn rail_lists(&self, p: &Painter, column: &mut Column) {
        self.rail_label(
            p,
            column,
            "My lists",
            Some((Hit::ListsHead, self.lists_open)),
            Some(Hit::NewList),
            None,
            (0, false, None),
        );
        if !self.lists_open {
            return;
        }
        let own = self.board.lists.iter().filter(|l| l.kind == Kind::Personal);
        for list in own.filter(|l| !self.board.list_hidden(l)) {
            self.rail_list(p, column, list, &crate::win::ru::list_name(&list.name));
        }
        if self.edit == Some(Edit::NewList) {
            self.rail_field(p, column, Edit::NewList, "List name");
        }
    }

    fn rail_views(&self, p: &Painter, column: &mut Column) {
        self.rail_label(
            p,
            column,
            "Views",
            None,
            Some(Hit::CreateView),
            None,
            (0, false, None),
        );
        for view in self.own_views() {
            self.rail_line(
                p,
                column,
                &super::super::ru::own(&view.name),
                None,
                Hit::Nav(View::Custom(view.id)),
                0,
            );
        }
    }

    /// What is at the menu's foot: the hub's chat, people's files and shared spaces' own menu.
    fn rail_foot(&self) -> Vec<(&'static str, &'static str, Hit, usize)> {
        let mut lines = Vec::new();
        let (spaces, lists) = self.board.hidden_ones();
        let hidden = spaces.len() + lists.len();
        if hidden > 0 {
            lines.push(("Hidden", "isle-eye-off", Hit::HiddenMenu, hidden));
        }
        if self.board.hub_chat() {
            lines.push(("Hub chat", "isle-chat", Hit::HubChat, 0));
        }
        if self.board.routine.known {
            let hit = Hit::Routine(super::routine_view::Press::Open);
            lines.push(("My routine", "isle-repeat", hit, 0));
        }
        if self.board.files.ready {
            let waiting = self.board.files.waiting();
            lines.push(("Files", "isle-file", Hit::Files, waiting));
        }
        if self.auto_known() {
            let hit = Hit::Auto(super::auto_view::Press::All);
            lines.push(("Automations", "isle-bolt", hit, 0));
        }
        if self.past_known() {
            let hit = Hit::Past(super::past_view::Press::Bin);
            lines.push(("Bin", "isle-trash", hit, 0));
        }
        if self.board.teams() {
            lines.push(("Spaces", "isle-people", Hit::SpacesMenu, 0));
        } else if self.board.only_local() {
            lines.push(("Sign in to Ondaero", "isle-user", Hit::ConnectHub, 0));
        }
        lines
    }

    fn draw_foot(
        &self,
        p: &Painter,
        column: &mut Column,
        lines: &[(&str, &'static str, Hit, usize)],
    ) {
        for &(words, icon, hit, count) in lines {
            if hit != Hit::SpacesMenu {
                self.rail_line(p, column, words, Some(icon), hit, count);
                continue;
            }
            let r = column.item();
            let words = tr(words);
            let more = p.state(hit);
            let item = blocks::RailItem {
                words: &words,
                icon: Some(icon),
                more: Some(more),
                ..Default::default()
            };
            p.ink().rail_item(r, item, more);
            p.hit(r, hit);
        }
    }

    /// What there is to know of shared spaces where there are none, under the lists.
    fn rail_rest(&self, p: &Painter, column: &mut Column) {
        let words = if self.board.teams() {
            return;
        } else if self.board.only_local() {
            "Sign in to create shared spaces and invite people."
        } else if self.board.online {
            "This hub does not support shared spaces."
        } else {
            return;
        };
        column.y += 10.0 * p.s;
        self.rail_note(p, column, words);
    }

    /// The person's own menu.
    pub(super) fn own_actions(&self) -> Vec<(String, String, Own, bool)> {
        let mut actions = Vec::new();
        if self.board.only_local() {
            actions.push((tr("Sign in to Ondaero"), String::new(), Own::SignIn, false));
        }
        if self.board.files.ready {
            let waiting = self.board.files.waiting();
            let count = if waiting > 0 {
                waiting.to_string()
            } else {
                String::new()
            };
            actions.push((tr("Files"), count, Own::Files, false));
        }
        for (words, theme) in [
            ("Theme: as in Windows", Theme::Auto),
            ("Theme: light", Theme::Light),
            ("Theme: dark", Theme::Dark),
        ] {
            let on = self.board.prefs.theme == theme;
            actions.push((tr(words), String::new(), Own::Theme(theme), on));
        }
        actions.push((tr("Settings"), String::new(), Own::Settings, false));
        actions
    }

    pub(super) fn own_action(&mut self, index: usize, keyboard: bool) {
        match self.own_actions().get(index).map(|(_, _, own, _)| *own) {
            Some(Own::SignIn) => self.activate(Hit::ConnectHub, keyboard),
            Some(Own::Files) => self.activate(Hit::Files, keyboard),
            Some(Own::Settings) => self.activate(Hit::AppSettings, keyboard),
            Some(Own::Theme(theme)) => self.wants_theme = Some(theme),
            None => {}
        }
    }

    /// The rail's width: none where it is folded or there is no room for it; as a drawer (`over`) its own.
    pub(super) fn rail_width(&self, over: bool) -> f64 {
        let s = self.scale();
        if over {
            (self.menu_units() + 12.0) * s
        } else if self.collapsed || self.narrow() {
            0.0
        } else {
            self.menu_units() * s
        }
    }

    /// The rail's width before the scale: as the person left it, while the page keeps its room beside it.
    fn menu_units(&self) -> f64 {
        if self.panels.menu == 0 || self.narrow() {
            return blocks::RAIL;
        }
        let most = (f64::from(self.size.0) / self.scale() * 0.25).max(blocks::RAIL);
        f64::from(self.panels.menu).min(most)
    }

    /// The edges that change how wide the menu and the open task are, each in the room beside the page.
    pub(super) fn draw_edge(&self, p: &Painter, edge: Wide) {
        let s = p.s;
        let h = f64::from(self.size.1);
        let (x, top) = match edge {
            Wide::Menu if self.menu_width() > 0.0 => (self.menu_width(), BAR * s),
            Wide::Task if !self.panel_over() && !self.full_task() => {
                let r = self.side_rect();
                (r[0] - 13.0 * s, r[1])
            }
            _ => return,
        };
        let r = [x, top, 12.0 * s, h - top];
        let hit = Hit::Edge(edge);
        p.hit(r, hit);
        let held = self.widening.is_some_and(|w| w.edge == edge);
        if held || p.lit(hit) || p.focus == Some(hit) {
            let tall = (40.0 * s).min(r[3]);
            let thick = 4.0 * s;
            let line = [
                x + (r[2] - thick) / 2.0,
                top + (r[3] - tall) / 2.0,
                thick,
                tall,
            ];
            p.fill(line, thick / 2.0, p.ui.accent);
        }
    }

    /// The menu or the open task made `to` wide (before the scale), within what each may be; 0: as usual.
    pub(super) fn widen(&mut self, edge: Wide, to: f64) {
        let (least, most) = match edge {
            Wide::Menu => Panels::MENU,
            Wide::Task => Panels::TASK,
        };
        let to = if to == 0.0 {
            0
        } else {
            (to.round().max(0.0) as u32).clamp(least, most)
        };
        match edge {
            Wide::Menu => self.panels.menu = to,
            Wide::Task => self.panels.task = to,
        }
    }

    /// How wide it is now, before the scale.
    pub(super) fn wide_now(&self, edge: Wide) -> f64 {
        match edge {
            Wide::Menu => self.menu_units(),
            Wide::Task => self.panel_width() / self.scale(),
        }
    }

    /// Left and Right move the edge the keys are on, Home and End take it to its least and most.
    pub(super) fn edge_key(&mut self, edge: Wide, key: u16) -> bool {
        let now = self.wide_now(edge);
        let out = if edge == Wide::Menu { 16.0 } else { -16.0 };
        let to = match key {
            0x25 => now - out,
            0x27 => now + out,
            0x24 => 1.0,
            0x23 => 9999.0,
            _ => return false,
        };
        self.widen(edge, to);
        // What the window has no room for is not remembered.
        self.widen(edge, self.wide_now(edge));
        self.ringed = true;
        true
    }

    pub fn panels(&self) -> Panels {
        Panels {
            folded: self.collapsed,
            ..self.panels
        }
    }

    /// Whether an edge is being dragged: its width is not the person's yet.
    pub fn widening(&self) -> bool {
        self.widening.is_some()
    }

    pub fn set_panels(&mut self, panels: Panels) {
        self.collapsed = panels.folded;
        self.panels = panels;
    }
}

/// The first letters of a person's names.
pub(super) fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

/// A person's own colour: white letters read on each.
pub(super) fn person_color(name: &str) -> [f64; 3] {
    const COLORS: [u32; 5] = [0xa4511f, 0x4c5fae, 0x8d5a00, 0x2b7568, 0x8f3f73];
    let at = name
        .bytes()
        .fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize));
    let hex = COLORS[at % COLORS.len()];
    [hex >> 16 & 255, hex >> 8 & 255, hex & 255].map(|c| f64::from(c) / 255.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rail_s_things_go_one_under_another_and_a_label_keeps_its_buttons() {
        for s in [1.0, 1.25, 2.0] {
            let mut column = Column {
                y: 80.0 * s,
                s,
                wide: (blocks::RAIL - LEFT) * s,
            };
            let label = column.label();
            let first = column.item();
            let second = column.item();
            assert!(label[1] + label[3] <= first[1]);
            assert_eq!(second[1], first[1] + (blocks::ROW + GAP) * s);
            assert_eq!(first[0] + first[2], blocks::RAIL * s);
            let [last, before] = label_buttons(label, s);
            assert!(before[0] + before[2] <= last[0]);
            assert!(last[0] + last[2] <= label[0] + label[2]);
        }
    }

    #[test]
    fn a_person_has_two_letters_and_always_the_same_colour() {
        assert_eq!(initials("мария иванова петровна"), "МИ");
        assert_eq!(initials("Anna"), "A");
        assert_eq!(person_color("Anna"), person_color("Anna"));
    }
}
