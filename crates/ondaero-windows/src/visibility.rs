// SPDX-License-Identifier: GPL-3.0-or-later

//! What a person keeps out of their own sight, as their hub keeps it for all of their devices (ondaero-hub's
//! docs/visibility.md): a space or a list hidden from the menu, or left out of All tasks. Nobody else sees a change, and
//! reminders come as before.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Space,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Switch {
    Hidden,
    InAll,
}

/// One switch of one space or list, turned here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    pub kind: Kind,
    pub id: String,
    pub switch: Switch,
    pub on: bool,
}

impl Turn {
    pub fn same_switch(&self, other: &Self) -> bool {
        (self.kind, &self.id, self.switch) == (other.kind, &other.id, other.switch)
    }

    pub fn message(&self, request: &str) -> Value {
        let mut message = json!({"t": "team", "op": "visibility_set", "request_id": request,
            "kind": self.kind, "id": self.id});
        message[match self.switch {
            Switch::Hidden => "hidden",
            Switch::InAll => "in_all",
        }] = json!(self.on);
        message
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub hidden: bool,
    pub in_all: bool,
}

const SHOWN: Choice = Choice {
    hidden: false,
    in_all: true,
};

impl Choice {
    fn of(value: &Value) -> Self {
        Self {
            hidden: value["hidden"] == true,
            in_all: value["in_all"] != false,
        }
    }
}

/// Every choice made; what has none is shown, and is in All tasks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Visibility(HashMap<(Kind, String), Choice>);

impl Visibility {
    pub fn of(value: &Value) -> Self {
        let mut all = HashMap::new();
        for (kind, key) in [(Kind::Space, "spaces"), (Kind::List, "lists")] {
            for (id, choice) in value[key].as_object().into_iter().flatten() {
                all.insert((kind, id.clone()), Choice::of(choice));
            }
        }
        Self(all)
    }

    pub fn choice(&self, kind: Kind, id: &str) -> Choice {
        self.0.get(&(kind, id.to_owned())).copied().unwrap_or(SHOWN)
    }

    pub fn take(&mut self, turn: &Turn) {
        let choice = self.0.entry((turn.kind, turn.id.clone())).or_insert(SHOWN);
        match turn.switch {
            Switch::Hidden => choice.hidden = turn.on,
            Switch::InAll => choice.in_all = turn.on,
        }
    }

    /// The hub's `team_visibility_changed`.
    pub fn heard(&mut self, message: &Value) {
        let kind = match message["kind"].as_str() {
            Some("space") => Kind::Space,
            Some("list") => Kind::List,
            _ => return,
        };
        if let Some(id) = message["id"].as_str() {
            self.0.insert((kind, id.to_owned()), Choice::of(message));
        }
    }

    pub fn space_hidden(&self, space: &str) -> bool {
        self.choice(Kind::Space, space).hidden
    }

    /// Its own choice, or its whole space's.
    pub fn hidden(&self, list: &str, space: &str) -> bool {
        self.space_hidden(space) || self.choice(Kind::List, list).hidden
    }

    /// Both it and its space are shown, and say so.
    pub fn in_all(&self, list: &str, space: &str) -> bool {
        !self.hidden(list, space)
            && self.choice(Kind::Space, space).in_all
            && self.choice(Kind::List, list).in_all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mix_of_a_space_s_and_a_list_s_switches() {
        for mix in 0..16 {
            let on = |bit: u8| mix & (1 << bit) != 0;
            let seen = Visibility::of(&json!({
                "spaces": {"s": {"hidden": on(0), "in_all": on(1)}},
                "lists": {"l": {"hidden": on(2), "in_all": on(3)}}}));
            assert_eq!(seen.hidden("l", "s"), on(0) || on(2), "{mix}");
            assert_eq!(
                seen.in_all("l", "s"),
                !on(0) && !on(2) && on(1) && on(3),
                "{mix}"
            );
            // A list made in the space later has the space's word only.
            assert_eq!(seen.hidden("new", "s"), on(0));
            assert_eq!(seen.in_all("new", "s"), !on(0) && on(1));
            assert!(seen.in_all("l2", "other"));
        }
    }
}
