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
    /// Not to come in: to become the owner of a space one is in already.
    pub owner: bool,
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
            owner: false,
            role: text("role"),
            inviter: text("inviter"),
        })
    }
}

/// A space this person offered to another, who has not answered yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Given {
    pub id: String,
    pub space: String,
    pub name: String,
    pub until_ms: i64,
}

/// How an answer of this person's went.
#[derive(Debug, PartialEq, Eq)]
pub enum Said {
    Joined(Invite),
    Declined(Invite),
    /// Taken back or run out before the answer came.
    Gone,
    Failed,
}

#[derive(Debug, Clone, Default)]
pub struct Invites {
    pub items: Vec<Invite>,
    /// The hub takes a no as well as a yes.
    pub may_decline: bool,
    given: Vec<Given>,
    /// The offers of spaces asked for last, counted for as long as the program runs.
    offers: u64,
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
            offers: self.offers + 1,
            ..Self::default()
        };
    }

    /// Asks for what waits now: the message for the hub.
    pub fn ask(&mut self, id: String) -> Value {
        let ask = json!({"t": "team", "op": "invites_list", "request_id": id});
        self.query = Some(id);
        ask
    }

    /// The number of a new question about offers of spaces.
    pub fn ask_offers(&mut self) -> u64 {
        self.offers += 1;
        self.offers
    }

    /// What the hub said to question `number`: the offers made to `me`, and those made by them.
    pub fn offers_heard(&mut self, number: u64, offers: &Value, me: &str) {
        let Some(offers) = offers.as_array().filter(|_| number == self.offers) else {
            return;
        };
        let text = |offer: &Value, key: &str| offer[key].as_str().unwrap_or_default().to_owned();
        self.items.retain(|one| !one.owner);
        self.given.clear();
        for offer in offers {
            let id = text(offer, "id");
            if id.is_empty() {
                continue;
            }
            if offer["to_id"] == me {
                self.items.push(Invite {
                    id,
                    place: text(offer, "space_name"),
                    board: false,
                    owner: true,
                    role: "owner".into(),
                    inviter: text(offer, "from_name"),
                });
            } else if offer["from_id"] == me {
                self.given.push(Given {
                    id,
                    space: text(offer, "space_id"),
                    name: text(offer, "to_name"),
                    until_ms: offer["expires_ms"].as_i64().unwrap_or_default(),
                });
            }
        }
    }

    /// The offer of `space` that waits for its answer.
    pub fn given_for(&self, space: &str) -> Option<&Given> {
        self.given.iter().find(|one| one.space == space)
    }

    pub fn busy(&self) -> bool {
        self.answer.is_some()
    }

    /// Yes or no to one of them: the message for the hub, unless another answer is on its way.
    pub fn answer(&mut self, at: usize, yes: bool, id: String) -> Option<Value> {
        let invite = self.items.get(at)?.clone();
        if self.busy() || !(yes || invite.owner || self.may_decline) {
            return None;
        }
        let (op, key) = match (invite.owner, yes) {
            (false, true) => ("invite_accept", "invite_id"),
            (false, false) => ("invite_decline", "invite_id"),
            (true, true) => ("owner_accept", "offer_id"),
            (true, false) => ("owner_decline", "offer_id"),
        };
        let mut say = json!({"t": "team", "op": op, "request_id": id});
        say[key] = json!(invite.id);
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
                let offers = self
                    .items
                    .drain(..)
                    .filter(|one| one.owner)
                    .collect::<Vec<_>>();
                self.items = items.iter().filter_map(Invite::of).chain(offers).collect();
            }
            return None;
        }
        let (_, invite, yes) = self.answer.take_if(|(asked, ..)| asked == id)?;
        // Taken back meanwhile, it is not there any more either.
        let gone = message["error"] == "not_found";
        if ok || gone {
            self.items.retain(|one| one.id != invite.id);
        }
        Some(match (ok, yes) {
            (false, _) if gone => Said::Gone,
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

    #[test]
    fn an_offer_of_a_space_waits_among_the_invitations() {
        let mut all = Invites::default();
        let asked = all.ask_offers();
        let offer = |id: &str, from: &str, to: &str| {
            json!({"id": id, "space_id": format!("s-{id}"), "space_name": "Studio", "from_id": from,
                   "from_name": "Anna", "to_id": to, "to_name": "Bob", "expires_ms": 5})
        };
        let both = json!([offer("in", "anna", "me"), offer("out", "me", "bob")]);
        all.offers_heard(asked, &both, "me");
        assert!(all.items.len() == 1 && all.items[0].owner && all.items[0].inviter == "Anna");
        assert_eq!(all.given_for("s-out").unwrap().name, "Bob");
        assert!(all.given_for("s-in").is_none());

        // The invitations read again leave it there; what was asked before the line dropped is not listened to.
        all.ask("q".into());
        all.heard(&json!({"request_id": "q", "ok": true, "result": []}));
        assert_eq!(all.items.len(), 1);
        let late = all.ask_offers();
        all.offers_heard(asked, &json!([]), "me");
        assert_eq!(all.items.len(), 1, "an older answer");

        // It may be declined whatever the hub says of invitations.
        let say = all.answer(0, false, "r".into()).unwrap();
        assert_eq!(
            (&say["op"], &say["offer_id"]),
            (&json!("owner_decline"), &json!("in"))
        );
        let said = all.heard(&json!({"request_id": "r", "ok": false, "error": "not_found"}));
        assert!(said == Some(Said::Gone) && all.items.is_empty());

        all.gone();
        all.offers_heard(late, &both, "me");
        assert!(all.items.is_empty() && all.given_for("s-out").is_none());
    }
}
