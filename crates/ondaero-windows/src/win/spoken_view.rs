// SPDX-License-Identifier: GPL-3.0-or-later

//! What a screen reader is told of Tasks (`spoken`): each thing that can be pressed by the words on it, and by a name
//! of its own where it has only an icon.

use super::super::spoken::{self, Ask, Id, Kind as Spoken, Node, Target};
use super::*;

impl TasksWindow {
    /// The field that is typed in.
    pub(super) fn typed_in(&self) -> Option<Hit> {
        Some(match self.edit? {
            Edit::HubChat => Hit::HubChatField,
            Edit::Quick => Hit::Quick,
            Edit::QuickDay(n) => Hit::QuickDay(n),
            Edit::QuickColumn(i) => Hit::QuickColumn(i),
            Edit::Column => Hit::AddColumn,
            Edit::RenameColumn(i) => Hit::ColumnHead(i),
            Edit::Title => Hit::Title,
            Edit::RowTitle(id) => Hit::RowTitle(id),
            Edit::Note if self.note_link => Hit::NoteAddress,
            Edit::Note => Hit::Note,
            Edit::NewList => Hit::NewList,
            Edit::NewTeamList(anchor) => Hit::NewTeamList(anchor),
            Edit::RenameList(id) => Hit::Nav(View::List(id)),
            Edit::HeadName(id) => Hit::HeadName(id),
            Edit::NewWorkspace => Hit::NewWorkspace,
            Edit::InviteEmail(anchor) => Hit::InviteEmail(anchor),
            Edit::ClaimEmailInvite => Hit::ClaimEmailInvite,
            Edit::Subtask => Hit::SubAdd,
            Edit::RenameStep(i) => Hit::SubTitle(i),
            Edit::Tag => Hit::TagAdd,
            Edit::Search => Hit::SearchField,
            Edit::Dialog => Hit::DialogField,
            Edit::PickTime => Hit::PickTime,
            Edit::Comment => Hit::CommentAdd,
        })
    }

    fn open_one(&self) -> Option<&planner::Task> {
        match self.side {
            Side::Task(id) => self.board.task(id),
            _ => None,
        }
    }

    /// What the value on a line of the open task is of.
    fn spoken_label(hit: Hit) -> Option<String> {
        Some(tr(match hit {
            Hit::ListButton => "List",
            Hit::DueButton => "Due",
            Hit::RemindButton => "Reminder",
            Hit::RepeatButton => "Reminds",
            Hit::Repeat(super::repeat_view::Press::Open) => "Repeat",
            Hit::MyDayButton => "My day",
            Hit::PinButton => "Pin",
            Hit::HotButton => "Hot task",
            Hit::PriorityButton => "Task priority",
            Hit::AssignButton => "Assigned to",
            Hit::StageButton => "Column",
            Hit::SubTitle(_) => "Subtask",
            _ => return None,
        }))
    }

    /// The name of what may have words on it, while it has none.
    fn spoken_spare(&self, hit: Hit) -> Option<String> {
        Some(match hit {
            Hit::Row(id) | Hit::AgendaTask(id) => self.board.task(id)?.title.clone(),
            Hit::EditSave | Hit::NoteAddressSave => tr("Save"),
            Hit::EditCancel => tr("Cancel"),
            Hit::HubChatSend => tr("Send"),
            Hit::HubChatCopy => tr("Copy"),
            Hit::CalDay(n) => planner::long_date(Day::from_number(n), lang()),
            Hit::FilesPress(press) => tr(match press {
                files_view::Press::Close => "Close",
                files_view::Press::Show(_) => "Back",
                files_view::Press::Cancel(_) => "Cancel",
                files_view::Press::Decline(_) => "Decline",
                _ => "Send",
            }),
            Hit::Time(press) => return self.time_named(press),
            Hit::Past(press) => return self.past_named(press),
            Hit::Auto(press) => return self.auto_named(press),
            Hit::Repeat(press) => return self.repeat_named(press),
            Hit::Routine(press) => return self.routine_named(press),
            Hit::Approval(press) => tr(match press {
                approvals_view::Press::Open => "Show",
                approvals_view::Press::Close => "Close",
                approvals_view::Press::Again => "Try again",
                approvals_view::Press::Yes(_) => "Approve",
                approvals_view::Press::No(_) => "Reject",
            }),
            _ => return None,
        })
    }

    /// What a button belongs to: a task, a list, a file, where several have the same one.
    fn whose(&self, hit: Hit) -> Option<String> {
        let task = |id| self.board.task(id).map(|t| t.title.clone());
        match hit {
            Hit::RowMenu(id)
            | Hit::RowDelete(id)
            | Hit::CardDay(id)
            | Hit::CardDue(id)
            | Hit::CardAssign(id)
            | Hit::SuggestAdd(id)
            | Hit::Check(id) => task(id),

            Hit::ListMenu(id) => self
                .board
                .list(id)
                .map(|l| super::super::ru::list_name(&l.name)),
            Hit::WorkspaceMenu(i) | Hit::EmptyList(i) => {
                self.board.shared_spaces().get(i).map(|s| s.name.clone())
            }
            Hit::NewTeamList(anchor) => {
                let space = &self.board.list(anchor)?.space;
                Some(self.board.space_name(space))
            }
            Hit::ColumnMenu(i) | Hit::QuickColumn(i) => {
                let columns = &self.board.list(self.board_shown()?)?.columns;
                columns.get(i).map(|c| super::super::ru::own(&c.name))
            }
            Hit::SubCheck(i) | Hit::SubRemove(i) => {
                let one = self.open_one()?.subtasks.get(i);
                one.map(|s| s.title.clone())
            }
            Hit::FileRemove(i) => {
                let one = self.open_one()?.attachments.get(i);
                one.map(|f| f.name.clone())
            }
            Hit::TagRemove(i) => self.open_one()?.tags.get(i).map(|t| tag_label(t)),
            Hit::CommentRemove(i) => {
                let one = self.board.comments.get(&self.open_one()?.id)?.get(i);
                one.map(|c| c.text.clone())
            }
            Hit::Approval(press) => self.approval_named(press),
            Hit::Time(press) => self.time_whose(press),
            Hit::Past(press) => self.past_whose(press),
            Hit::Auto(press) => self.auto_whose(press),
            Hit::Routine(press) => self.routine_whose(press),
            Hit::UploadStop(number) | Hit::UploadAgain(number) => {
                self.board.uploads.get(number).map(|one| one.name())
            }
            _ => None,
        }
    }

    /// The name of what has no words on it, or whose words do not say enough.
    fn spoken_name(&self, hit: Hit) -> Option<String> {
        let words = match hit {
            Hit::Check(_) | Hit::SubCheck(_) => Some(tr("Done")),
            Hit::TagRemove(_) => Some(tr("Remove tag")),
            Hit::SuggestAdd(_) => Some(tr("Add to My day")),
            Hit::UploadAgain(_) => Some(tr("Try again")),
            Hit::QuickColumn(_) => Some(tr("New task")),
            _ => self.tip(hit),
        };
        if let Some(whose) = self.whose(hit) {
            return Some(match words {
                Some(words) => format!("{words}: {whose}"),
                None => whose,
            });
        }
        Some(match hit {
            Hit::Title | Hit::RowTitle(_) => tr("Title"),
            Hit::Note => tr("Note"),
            Hit::Quick | Hit::QuickDay(_) => tr("New task"),
            Hit::SubAdd => tr("Add subtask"),
            Hit::TagAdd => tr("Add tag"),
            Hit::CommentAdd => tr("Write a comment"),
            Hit::SearchField => tr("Search"),
            Hit::PickTime => tr("Time"),
            Hit::NoteAddress => tr("Link address"),
            Hit::HubChatField => tr("Message"),
            Hit::DueClear => tr("Clear the due date"),
            Hit::RemindOff => tr("Turn the reminder off"),
            Hit::PickMonth(false) => tr("Previous month"),
            Hit::PickMonth(true) => tr("Next month"),
            Hit::PickMinute(step) => tr(if step < 0 { "Earlier" } else { "Later" }),
            Hit::Edge(Wide::Menu) => tr("Width of the lists"),
            Hit::Edge(Wide::Task) => tr("Width of the task"),
            Hit::NoteCheck(_) => tr("Done"),
            Hit::Pan(false) => tr("Columns to the left"),
            Hit::Pan(true) => tr("Columns to the right"),
            Hit::Symbol(i) => SYMBOLS.get(i)?.trim().to_string(),
            Hit::PickDate(n) => planner::long_date(Day::from_number(n), lang()),
            _ => return words,
        })
    }

    /// What `hit` is and how it stands.
    fn spoken_kind(&self, hit: Hit, pops: &[(String, String, bool)]) -> Spoken {
        if self.typed_in() == Some(hit) {
            return match hit {
                Hit::Note => Spoken::Field(self.note_words(), false),
                _ => Spoken::Field(self.text.clone(), true),
            };
        }
        let task = self.open_one();
        match hit {
            Hit::Title => Spoken::Field(task.map_or_else(String::new, |t| t.title.clone()), true),
            Hit::Note => Spoken::Field(self.note_words(), false),
            Hit::Quick
            | Hit::QuickDay(_)
            | Hit::QuickColumn(_)
            | Hit::SubAdd
            | Hit::CommentAdd
            | Hit::InviteEmail(_)
            | Hit::PickTime
            | Hit::NoteAddress => Spoken::Field(String::new(), true),
            Hit::SearchField | Hit::DialogField | Hit::HubChatField => {
                Spoken::Field(self.text.clone(), true)
            }
            Hit::Check(id) => Spoken::Check(self.board.task(id).is_some_and(|t| t.done)),
            Hit::SubCheck(i) => {
                Spoken::Check(task.is_some_and(|t| t.subtasks.get(i).is_some_and(|s| s.done)))
            }
            Hit::Device(pc) => {
                let tag = if pc { "ondaero-pc" } else { "ondaero-phone" };
                Spoken::Check(task.is_some_and(|t| t.tags.iter().any(|t| t == tag)))
            }
            Hit::DialogSure => Spoken::Check(self.dialog_sure),
            Hit::OwnOrder if !self.board.may_sort_by_priority(self.view) => {
                Spoken::Check(self.board.by_hand(self.view))
            }
            Hit::Pop(i) if pops.iter().any(|(_, _, on)| *on) => {
                Spoken::Pick(pops.get(i).is_some_and(|(_, _, on)| *on))
            }
            Hit::Nav(view) => Spoken::Pick(self.view == view && !self.mine()),
            Hit::Mine => Spoken::Pick(self.mine()),
            Hit::SearchHere(here) => Spoken::Pick(self.searches_here() == here),
            Hit::Look(look) => Spoken::Pick(self.board_look() == look),
            Hit::CalPeriod(n) => Spoken::Pick(self.period == n),
            Hit::TeamTab(add) => Spoken::Pick(self.team_adding == add),
            Hit::InviteRole(view) => Spoken::Pick(self.read_only == view),
            Hit::PickDate(n) => Spoken::Pick(
                self.picker
                    .as_ref()
                    .is_some_and(|p| p.day == Day::from_number(n)),
            ),
            Hit::DialogPick(i) => Spoken::Pick(self.dialog_pick == i),
            Hit::Row(id) | Hit::AgendaTask(id) => Spoken::Pick(match &self.picked {
                Some(picked) => picked.contains(&id),
                None => self.side == Side::Task(id),
            }),
            Hit::NoteLink(_) => Spoken::Link,
            _ => Spoken::Button,
        }
    }

    fn note_words(&self) -> String {
        let note = match &self.pad {
            Some(pad) if self.edit == Some(Edit::Note) => pad.write(),
            _ => self.open_one().map_or_else(String::new, |t| t.note.clone()),
        };
        crate::note::words_of(&note)
    }

    fn board_look(&self) -> BoardLook {
        match self.view {
            View::List(id) => self.look(id),
            _ => BoardLook::Rows,
        }
    }

    /// What a drawing put down, for who listens: none when nobody does.
    /// What opened over the page says of itself: a question whole, of the rest the heading and the line under it. A
    /// menu and the search have none. With it, what tells it from what opened before.
    pub(super) fn opened_words(&self, nodes: &[Node]) -> Option<(String, String)> {
        let over = self.over?;
        let words: Vec<_> = nodes
            .iter()
            // Close and Back stand before the heading.
            .skip_while(|n| n.kind == Spoken::Button && !matches!(over, Over::Pop | Over::Search))
            .take_while(|n| n.kind == Spoken::Words)
            .take(if over == Over::Dialog { usize::MAX } else { 2 })
            .map(|n| n.name.trim())
            .collect();
        let title = words.first()?.to_string();
        let mut all = String::new();
        for one in words {
            if !all.is_empty() {
                let ended = all.ends_with(['.', '?', '!', ':', '\u{2026}']);
                all.push_str(if ended { " " } else { ". " });
            }
            all.push_str(one);
        }
        let which = match (over, self.dialog) {
            // Its heading counts the time.
            (Over::Dialog, Some(Dialog::WorkedTime(stop))) => format!("worked {stop}"),
            (Over::Dialog | Over::Team(_), _) => all.clone(),
            _ => title,
        };
        Some((all, which))
    }

    pub(super) fn say(&self, log: Option<Vec<spoken::Said>>) {
        let Some(log) = log else {
            return;
        };
        let targets = self.targets.borrow();
        let from = if self.over.is_some() {
            self.modal_from.get()
        } else {
            0
        };
        let pops = self
            .pop
            .as_ref()
            .filter(|_| self.over == Some(Over::Pop))
            .map(|pop| self.pop_items(&pop.kind, lang(), self.twelve.get()))
            .unwrap_or_default();
        let typed = self.typed_in();
        let mut nodes = spoken::compose(&log, |place| {
            let (rect, hit) = *targets.get(place).filter(|_| place >= from)?;
            if !(hit.stops() || typed == Some(hit)) || hit == Hit::Scrim.not_scrim() {
                return None;
            }
            Some(Target {
                id: spoken::id(hit),
                name: self.spoken_name(hit),
                label: Self::spoken_label(hit),
                spare: self.spoken_spare(hit),
                help: self.explain(hit).unwrap_or_default(),
                kind: self.spoken_kind(hit, &pops),
                rect,
                enabled: true,
            })
        });
        // A name typed where it stood takes no clicks, and is where the keyboard is all the same.
        if let Some(hit) = typed
            && !nodes.iter().any(|n| n.id == spoken::id(hit))
        {
            nodes.push(Node {
                id: spoken::id(hit),
                name: tr("Name"),
                help: String::new(),
                kind: self.spoken_kind(hit, &pops),
                rect: self.caret_at.get().unwrap_or_default(),
                enabled: true,
            });
        }
        let notice = self
            .error
            .map(|(_, words)| tr(words))
            .or_else(|| self.undos.last(Instant::now()).map(|u| tr(&u.words)))
            .or_else(|| self.toast.as_deref().map(tr))
            .or_else(|| self.lost.as_ref().map(|lost| tr(&lost.words)));
        spoken::tell(
            self.hwnd,
            nodes.clone(),
            typed.or(self.focus).map(spoken::id),
            notice.as_deref(),
        );
        let (words, which) = self.opened_words(&nodes).unzip();
        let opened = words.filter(|_| *self.said_over.borrow() != which);
        self.said_over.replace(which);
        for heed in spoken::news(&log, &mut self.said_heeds.borrow_mut()) {
            // What opened says it itself.
            if !opened.as_ref().is_some_and(|all| all.contains(&heed)) {
                #[cfg(test)]
                self.said_news.borrow_mut().push(heed.clone());
                spoken::announce(self.hwnd, heed);
            }
        }
        if let Some(words) = opened {
            spoken::announce(self.hwnd, words);
        }
        #[cfg(test)]
        self.spoken.replace(nodes);
    }

    /// What a screen reader asked of an element in sight.
    pub fn obey(&mut self, ask: Ask) {
        let hit_of = |w: &Self, id: Id| {
            let all = w.focusable();
            all.into_iter().find(|hit| spoken::is(id, spoken::id(hit)))
        };
        match ask {
            Ask::Press(id) => {
                if let Some(hit) = hit_of(self, id) {
                    self.ringed = true;
                    self.focus = Some(hit);
                    self.activate(hit, true);
                }
            }
            Ask::Focus(id) => {
                if let Some(hit) = hit_of(self, id) {
                    self.ringed = true;
                    self.focus = Some(hit);
                    if self.typed_in() != Some(hit)
                        && matches!(self.spoken_kind(hit, &[]), Spoken::Field(..))
                    {
                        self.activate(hit, true);
                    }
                }
            }
            Ask::Write(id, words) => {
                let Some(hit) = hit_of(self, id) else {
                    return;
                };
                if self.typed_in() != Some(hit) {
                    self.activate(hit, true);
                }
                if self.typed_in() == Some(hit) && hit != Hit::Note {
                    self.text.clear();
                    for c in words.chars() {
                        self.typed(c);
                    }
                }
            }
        }
    }
}
