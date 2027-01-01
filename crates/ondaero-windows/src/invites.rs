// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! Invitations to this person: to a shared space, or to one board of it (docs/protocol.md in ondaero-hub, `invites_list`).
//! Nobody is in anywhere before they say yes.

use std::collections::HashSet;

use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invite {
    pub id: String,
    /// The space, or the board if only that is shared.
    pub place: String,
    pub board: bool,
    pub role: String,
    /// Who sent it; empty from an older hub.
    pub inviter: String,
}

impl Invite {
    fn of(value: &Value) -> Option<Self> {
        let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
        Some(Self {
            id: value["id"].as_str().filter(|id| !id.is_empty())?.to_owned(),
            place: text("space_name"),
            board: value["list_id"].is_string(),
            role: text("role"),
            inviter: text("inviter"),
        })
    }
}

/// How an answer of this person's went.
#[derive(Debug, PartialEq, Eq)]
pub enum Said {
    Joined(Invite),
    Declined(Invite),
    Failed,
}

#[derive(Debug, Clone, Default)]
pub struct Invites {
    pub items: Vec<Invite>,
    /// The hub takes a no as well as a yes.
    pub may_decline: bool,
    /// The list asked for last: an answer to an earlier question is out of date.
    query: Option<String>,
    /// The answer given to one of them and not confirmed yet.
    answer: Option<(String, Invite, bool)>,
    /// Those already told of since the program started.
    told: HashSet<String>,
}

impl Invites {
    pub fn gone(&mut self) {
        *self = Self {
            told: std::mem::take(&mut self.told),
            ..Self::default()
        };
    }

    /// Asks for what waits now: the message for the hub.
    pub fn ask(&mut self, id: String) -> Value {
        let ask = json!({"t": "team", "op": "invites_list", "request_id": id});
        self.query = Some(id);
        ask
    }

    pub fn busy(&self) -> bool {
        self.answer.is_some()
    }

    /// Yes or no to one of them: the message for the hub, unless another answer is on its way.
    pub fn answer(&mut self, at: usize, yes: bool, id: String) -> Option<Value> {
        if self.busy() || !(yes || self.may_decline) {
            return None;
        }
        let invite = self.items.get(at)?.clone();
        let op = if yes {
            "invite_accept"
        } else {
            "invite_decline"
        };
        let say = json!({"t": "team", "op": op, "request_id": id, "invite_id": invite.id});
        self.answer = Some((id, invite, yes));
        Some(say)
    }

    /// The hub's `team_result`.
    pub fn heard(&mut self, message: &Value) -> Option<Said> {
        let id = message["request_id"].as_str()?;
        let ok = message["ok"] == true;
        if self.query.as_deref() == Some(id) {
            self.query = None;
            if ok && let Some(items) = message["result"].as_array() {
                self.items = items.iter().filter_map(Invite::of).collect();
            }
            return None;
        }
        let (_, invite, yes) = self.answer.take_if(|(asked, ..)| asked == id)?;
        // Taken back meanwhile, it is not there any more either.
        if ok || message["error"] == "not_found" {
            self.items.retain(|one| one.id != invite.id);
        }
        Some(match (ok, yes) {
            (false, _) => Said::Failed,
            (true, true) => Said::Joined(invite),
            (true, false) => Said::Declined(invite),
        })
    }

    /// Those this person was not told of yet.
    pub fn news(&mut self) -> Vec<Invite> {
        let told = &mut self.told;
        self.items
            .iter()
            .filter(|one| told.insert(one.id.clone()))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invitation_is_told_once_and_answered_once() {
        let mut all = Invites {
            may_decline: true,
            ..Invites::default()
        };
        all.ask("old".into());
        assert_eq!(all.ask("q".into())["op"], "invites_list");
        let list = json!([
            {"id": "a", "space_id": "s", "space_name": "Studio", "role": "editor", "inviter": "Anna"},
            {"id": "board:b", "list_id": "l", "space_name": "Launch", "role": "viewer"},
            {"space_name": "No id"}]);
        // Late words of an earlier question change nothing.
        all.heard(&json!({"request_id": "old", "ok": true, "result": []}));
        all.heard(&json!({"request_id": "q", "ok": true, "result": list}));
        assert_eq!(all.items.len(), 2);
        assert!(!all.items[0].board && all.items[1].board && all.items[1].inviter.is_empty());
        assert_eq!(all.news().len(), 2);
        assert!(all.news().is_empty());

        let say = all.answer(0, true, "r".into()).unwrap();
        assert_eq!(
            (&say["op"], &say["invite_id"]),
            (&json!("invite_accept"), &json!("a"))
        );
        assert!(all.answer(1, false, "r2".into()).is_none(), "one at a time");
        let said = all.heard(&json!({"request_id": "r", "ok": true, "result": {}}));
        assert!(matches!(said, Some(Said::Joined(one)) if one.place == "Studio"));
        assert!(all.answer(0, false, "r3".into()).is_some());
        let said = all.heard(&json!({"request_id": "r3", "ok": false, "error": "internal"}));
        assert_eq!(
            (said, all.items.len()),
            (Some(Said::Failed), 1),
            "it still waits"
        );

        // An older hub takes no "no"; off the hub nothing waits.
        all.may_decline = false;
        assert!(all.answer(0, false, "r4".into()).is_none());
        all.gone();
        assert!(all.items.is_empty() && !all.busy());
    }
}
