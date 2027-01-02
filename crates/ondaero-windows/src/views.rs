// SPDX-License-Identifier: GPL-3.0-or-later

//! What a person narrowed All tasks to, kept under a name: on this computer, and at their hub for all of their devices
//! (ondaero-hub's docs/saved-views.md). An older hub knows none of it: then they stay here, as they were.

use serde_json::{Value, json};

use crate::calendar::Day;
use crate::planner::{Filter, SavedView};

/// How the tag of a device begins.
pub const DEVICE: &str = "ondaero-";

/// When it was done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Period {
    Today,
    /// Seven days and thirty, today among them.
    Week,
    Month,
    /// An end left out is open.
    Range(Option<i64>, Option<i64>),
}

impl Period {
    pub fn has(self, day: Day, today: Day) -> bool {
        match self {
            Self::Today => day == today,
            Self::Week => day > today.add(-7),
            Self::Month => day > today.add(-30),
            Self::Range(from, to) => {
                from.is_none_or(|from| day.number() >= from)
                    && to.is_none_or(|to| day.number() <= to)
            }
        }
    }

    fn of(value: &Value) -> Option<Self> {
        let end = |key: &str| value[key].as_str().and_then(Day::parse).map(Day::number);
        match value["kind"].as_str()? {
            "today" => Some(Self::Today),
            "week" => Some(Self::Week),
            "month" => Some(Self::Month),
            "range" => Some(Self::Range(end("from"), end("to"))),
            _ => None,
        }
    }

    fn value(self) -> Value {
        let day = |number: Option<i64>| number.map(|number| Day::from_number(number).key());
        match self {
            Self::Today => json!({"kind": "today"}),
            Self::Week => json!({"kind": "week"}),
            Self::Month => json!({"kind": "month"}),
            Self::Range(from, to) => json!({"kind": "range", "from": day(from), "to": day(to)}),
        }
    }
}

/// What narrows besides the state, the tag and the space.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct More {
    /// `Some(None)`: those without one.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "there")]
    pub priority: Option<Option<u8>>,
    pub period: Option<Period>,
    /// `pc` or `phone`: shown at sign-in there.
    pub device: Option<String>,
    /// Only hot ones.
    pub hot: bool,
}

/// What is written is meant, `null` too: that is "no priority".
fn there<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<Option<u8>>, D::Error> {
    serde::Deserialize::deserialize(from).map(Some)
}

fn state(filter: Filter) -> &'static str {
    match filter {
        Filter::Everything => "all",
        Filter::Overdue => "overdue",
        Filter::NoDate => "nodate",
        // My day is asked of one list, and only All tasks is kept under a name.
        Filter::Open | Filter::Today => "open",
        Filter::Completed => "done",
    }
}

/// One of the hub's, for `me`.
fn read(value: &Value, me: &str) -> Option<SavedView> {
    let words = |key: &str| value[key].as_str().map(str::to_owned);
    Some(SavedView {
        id: 0,
        who: me.to_owned(),
        name: words("name")?,
        filter: match value["status"].as_str() {
            Some("all") => Filter::Everything,
            Some("overdue") => Filter::Overdue,
            Some("nodate") => Filter::NoDate,
            Some("done") => Filter::Completed,
            _ => Filter::Open,
        },
        // Here a device is its tag, as in the filters.
        tag: words("tag").or_else(|| words("device").map(|one| format!("{DEVICE}{one}"))),
        scope: words("space").map(|id| if id == "own" { String::new() } else { id }),
        person: words("person").map(|id| match id.as_str() {
            "me" => me.to_owned(),
            "none" => String::new(),
            _ => id,
        }),
        more: More {
            priority: words("priority")
                .map(|one| one.strip_prefix('P').and_then(|n| n.parse().ok())),
            period: Period::of(&value["period"]),
            device: words("device").filter(|_| value["tag"].is_string()),
            hot: value["hot"] == true,
        },
        hub: words("id")?,
        unsent: false,
        gone: false,
    })
}

/// As the hub keeps it.
pub fn wire(view: &SavedView) -> Value {
    let mut wire = wire_of(view);
    // An older hub knows no such key.
    if view.more.hot {
        wire["hot"] = json!(true);
    }
    wire
}

fn wire_of(view: &SavedView) -> Value {
    let of_tag = view.tag.as_deref().and_then(|tag| tag.strip_prefix(DEVICE));
    let of_tag = of_tag.filter(|one| matches!(*one, "pc" | "phone"));
    json!({
        "name": view.name,
        "status": state(view.filter),
        "period": view.more.period.map(Period::value),
        "tag": view.tag.as_ref().filter(|_| of_tag.is_none()),
        "space": view.scope.as_ref().map(|id| if id.is_empty() { "own" } else { id }),
        "priority": view.more.priority.map(|one| one.map_or("none".to_owned(), |n| format!("P{n}"))),
        "person": view.person.as_ref().map(|id| match id {
            id if id.is_empty() => "none",
            id if *id == view.who => "me",
            id => id,
        }),
        "device": view.more.device.as_deref().or(of_tag),
    })
}

/// The hub's views as they are now, joined with what is here: what it has not heard of yet stays and is told (`true`:
/// there is something to tell), what it has no more goes.
pub fn join(
    saved: &mut Vec<SavedView>,
    hubs: &[Value],
    me: &str,
    new_id: &mut dyn FnMut() -> String,
) -> bool {
    let hubs: Vec<SavedView> = hubs.iter().filter_map(|one| read(one, me)).collect();
    name_new(saved, me, new_id);
    for view in saved.iter_mut().filter(|view| view.who == me) {
        let Some(there) = hubs.iter().find(|one| one.hub == view.hub) else {
            continue;
        };
        let same = wire(there) == wire(view);
        if same || !view.unsent {
            let (id, gone) = (view.id, view.gone);
            *view = SavedView {
                id,
                gone,
                ..there.clone()
            };
        }
    }
    saved.retain(|view| {
        let there = hubs.iter().any(|one| one.hub == view.hub);
        view.who != me || there || (view.unsent && !view.gone)
    });
    for there in hubs {
        if !saved
            .iter()
            .any(|view| view.who == me && view.hub == there.hub)
        {
            let id = saved.iter().map(|view| view.id).max().unwrap_or(0) + 1;
            saved.push(SavedView { id, ..there });
        }
    }
    saved
        .iter()
        .any(|view| view.who == me && (view.unsent || view.gone))
}

/// Those the hub never heard of get an id it will know them by.
pub fn name_new(saved: &mut [SavedView], me: &str, new_id: &mut dyn FnMut() -> String) {
    let new = saved
        .iter_mut()
        .filter(|view| view.who == me && view.hub.is_empty());
    for view in new {
        view.hub = new_id();
        view.unsent = true;
    }
}

/// The hub took this of a view: unless it was changed again since, there is nothing to tell.
pub fn told(saved: &mut [SavedView], me: &str, id: &str, taken: &Value) {
    let one = saved
        .iter_mut()
        .find(|view| view.who == me && view.hub == id);
    if let Some(view) = one.filter(|view| wire(view) == *taken) {
        view.unsent = false;
    }
}

/// What the hub has yet to hear of `me`'s views.
pub fn untold(saved: &[SavedView], me: &str) -> Vec<(String, Option<Value>)> {
    saved
        .iter()
        .filter(|view| view.who == me && !view.hub.is_empty() && (view.unsent || view.gone))
        .map(|view| (view.hub.clone(), (!view.gone).then(|| wire(view))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> impl FnMut() -> String {
        let mut n = 0;
        move || {
            n += 1;
            format!("new{n}")
        }
    }

    #[test]
    fn a_view_reads_as_it_was_written() {
        for hub in [
            json!({"id": "a", "name": "Late", "status": "overdue", "period": null, "tag": "flour", "space": "own",
                   "priority": "P1", "person": "me", "device": null}),
            json!({"id": "b", "name": "Done", "status": "done", "period": {"kind": "range", "from": "2027-01-01", "to": null},
                   "tag": null, "space": "s", "priority": "none", "person": "none", "device": "pc"}),
            json!({"id": "c", "name": "All", "status": "all", "period": {"kind": "week"}, "tag": null, "space": null,
                   "priority": null, "person": "boris", "device": null}),
            json!({"id": "d", "name": "Hot", "status": "open", "period": null, "tag": null, "space": null,
                   "priority": "none", "person": null, "device": null, "hot": true}),
        ] {
            let view = read(&hub, "anna").unwrap();
            let mut back = wire(&view);
            back["id"] = json!(view.hub);
            assert_eq!(back, hub);
            let file = serde_json::to_string(&view).unwrap();
            assert_eq!(serde_json::from_str::<SavedView>(&file).unwrap(), view);
        }
    }

    #[test]
    fn this_computers_views_and_the_hubs_become_one() {
        let here = |id: u32, name: &str| SavedView {
            id,
            who: "anna".into(),
            name: name.into(),
            ..SavedView::default()
        };
        let mut saved = vec![
            here(1, "Mine"),
            SavedView {
                who: "boris".into(),
                ..here(2, "His")
            },
        ];
        let late = json!({"id": "h", "name": "Late", "status": "overdue"});
        assert!(join(
            &mut saved,
            std::slice::from_ref(&late),
            "anna",
            &mut ids()
        ));
        assert_eq!(saved.len(), 3);
        assert_eq!((saved[2].id, saved[2].filter), (3, Filter::Overdue));
        let out = untold(&saved, "anna");
        assert_eq!((out.len(), out[0].0.as_str()), (1, "new1"));
        // The hub has it: told no more. Kept again, it makes no second one.
        let mut mine = out[0].1.clone().unwrap();
        mine["id"] = json!("new1");
        let both = [late.clone(), mine.clone()];
        assert!(!join(&mut saved, &both, "anna", &mut ids()));
        assert_eq!(saved.len(), 3);
        // Another name given here while away wins over what the hub still has; then another device's wins.
        (saved[0].name, saved[0].unsent) = ("Here".into(), true);
        assert!(join(&mut saved, &both, "anna", &mut ids()));
        assert_eq!(saved[0].name, "Here");
        mine["name"] = json!("Here");
        assert!(!join(
            &mut saved,
            &[late.clone(), mine.clone()],
            "anna",
            &mut ids()
        ));
        mine["name"] = json!("There");
        join(
            &mut saved,
            &[late.clone(), mine.clone()],
            "anna",
            &mut ids(),
        );
        assert_eq!((saved[0].id, saved[0].name.as_str()), (1, "There"));
        // Deleted here while away: told until it is gone there. Deleted there: gone here.
        saved[2].gone = true;
        assert!(join(&mut saved, &[late, mine.clone()], "anna", &mut ids()));
        assert_eq!(untold(&saved, "anna"), [("h".to_owned(), None)]);
        assert!(!join(&mut saved, &[mine], "anna", &mut ids()));
        assert_eq!(saved.len(), 2);
        join(&mut saved, &[], "anna", &mut ids());
        assert_eq!((saved.len(), saved[0].name.as_str()), (1, "His"));
    }

    #[test]
    fn a_period_ends_today() {
        let day = |d| Day::new(2027, 1, d).unwrap();
        let today = day(20);
        assert!(Period::Week.has(day(14), today) && !Period::Week.has(day(13), today));
        let range = Period::of(&json!({"kind": "range", "to": "2027-01-10"})).unwrap();
        assert!(range.has(day(10), today) && !range.has(day(11), today));
    }
}
