// SPDX-License-Identifier: GPL-3.0-or-later

//! What the hub finds in comments and reports (its docs/project-search.md), which this program does not hold: asked
//! as the person types into the search.

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// The task it is under, by its hub id.
    pub task: String,
    pub report: bool,
    pub words: String,
    pub by: Option<String>,
    pub at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub number: u64,
    /// The path to read.
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Search {
    asked: u64,
    /// Asked, and the hub has not answered yet.
    pub waits: bool,
    pub failed: bool,
    pub found: Vec<Said>,
    /// The hub has more than it told.
    pub more: bool,
}

impl Search {
    /// Other words are looked for; what is to be asked. `online`: whether the hub is there to ask.
    pub fn look(&mut self, query: &str, online: bool) -> Option<Request> {
        let query = query.trim();
        // A tag is asked of tasks only.
        let asks = query.chars().count() > 1 && !query.contains('#');
        *self = Self {
            asked: self.asked + 1,
            waits: asks && online,
            failed: asks && !online,
            ..Self::default()
        };
        self.waits.then(|| Request {
            number: self.asked,
            path: format!(
                "/api/v1/search?kind=discussion&limit=20&q={}",
                crate::desk::encoded(query)
            ),
        })
    }

    /// The hub's answer (`status` 0: it could not be reached); whether it was to what is looked for now.
    pub fn heard(&mut self, number: u64, status: u64, said: &Value) -> bool {
        if number != self.asked || !self.waits {
            return false;
        }
        self.waits = false;
        // An older hub has no such search: nothing to say of it.
        self.failed = !(200..300).contains(&status) && status != 404;
        // Only some of the words: not what was asked for.
        if said["all_words"] != true {
            return true;
        }
        self.more = said["more"] == true;
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let all = said["sources"].as_array().into_iter().flatten();
        self.found = all
            .filter_map(|one| {
                Some(Said {
                    task: text(&one["task_id"])?,
                    report: one["kind"] == "report",
                    words: text(&one["excerpt"])?,
                    by: text(&one["agent"]).or_else(|| text(&one["by"])),
                    at_ms: one["at"].as_str().map_or(0, crate::usage::rfc3339_ms),
                })
            })
            .collect();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_answer_to_the_last_words_counts() {
        let mut search = Search::default();
        assert!(search.look("м", true).is_none() && search.look("#дом", true).is_none());
        assert!(!search.failed);
        let first = search.look("мо", true).unwrap();
        let last = search.look(" молоко & хлеб ", true).unwrap();
        assert!(last.path.ends_with("%20%26%20%D1%85%D0%BB%D0%B5%D0%B1"));
        let answer = json!({"all_words": true, "more": true, "sources": [{"id": "c", "kind": "comment",
            "task_id": "t1", "excerpt": "Молоко и хлеб", "by": "Анна", "at": "2026-12-30T10:00:00Z"}]});
        assert!(!search.heard(first.number, 200, &answer) && search.waits);
        assert!(search.heard(last.number, 200, &answer));
        assert!(search.more && !search.waits && !search.failed);
        assert_eq!(
            (search.found.len(), search.found[0].task.as_str()),
            (1, "t1")
        );
        assert_eq!(search.found[0].by.as_deref(), Some("Анна"));
        // Not all of the words, an older hub, no hub, no line.
        let some = json!({"all_words": false, "sources": answer["sources"]});
        for (status, said, failed) in [
            (200, &some, false),
            (404, &Value::Null, false),
            (0, &Value::Null, true),
        ] {
            let ask = search.look("хлеб", true).unwrap();
            assert!(search.found.is_empty());
            assert!(search.heard(ask.number, status, said));
            assert_eq!((search.failed, search.found.len()), (failed, 0));
        }
        assert!(search.look("хлеб", false).is_none() && search.failed);
    }
}
