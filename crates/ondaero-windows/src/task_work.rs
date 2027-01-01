// SPDX-License-Identifier: GPL-3.0-or-later

//! What the hub keeps of an assistant's work on a task, beside who has it: what it is stuck on, when the task counts
//! as done, the checks it ran and the pages it tied to it. Asked for when the task is opened, and when it changes.

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// "passed", "failed" or "partial".
    pub outcome: String,
    pub summary: String,
    pub who: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub url: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Work {
    pub blocked: Option<String>,
    pub acceptance: Option<String>,
    /// The last one, and how many there are.
    pub report: Option<Report>,
    pub reports: usize,
    pub links: Vec<Link>,
}

impl Work {
    pub fn of(work: &Value) -> Self {
        let text = |value: &Value| {
            let text = value.as_str().unwrap_or_default().trim();
            (!text.is_empty()).then(|| text.to_owned())
        };
        let reports = work["reports"].as_array().map_or(&[][..], Vec::as_slice);
        let links = work["links"].as_array().into_iter().flatten();
        Self {
            blocked: text(&work["blocked"]),
            acceptance: text(&work["acceptance"]),
            report: reports.last().map(|one| Report {
                outcome: text(&one["outcome"]).unwrap_or_default(),
                summary: text(&one["summary"]).unwrap_or_default(),
                who: text(&one["agent"]).unwrap_or_default(),
            }),
            reports: reports.len(),
            // An assistant writes them: only pages of the web are ever opened.
            links: links
                .filter_map(|one| {
                    let url = text(&one["url"])?;
                    let web = url.starts_with("https://") || url.starts_with("http://");
                    web.then(|| Link {
                        title: text(&one["title"]).unwrap_or_else(|| url.clone()),
                        url,
                    })
                })
                .collect(),
        }
    }
}

/// The work on the open task: only the answer to the last question counts.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    asked: u64,
    /// The task's id on the hub.
    task: String,
    work: Work,
}

impl Shown {
    pub fn ask(&mut self, task: &str) -> u64 {
        if self.task != task {
            self.task = task.to_owned();
            self.work = Work::default();
        }
        self.asked += 1;
        self.asked
    }

    pub fn heard(&mut self, number: u64, work: &Value) {
        if number == self.asked {
            self.work = Work::of(work);
        }
    }

    pub fn of(&self, task: &str) -> Option<&Work> {
        (!task.is_empty() && self.task == task).then_some(&self.work)
    }

    pub fn about(&self, task: &str) -> bool {
        self.of(task).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_open_tasks_last_answer_is_kept() {
        let mut shown = Shown::default();
        assert!(!shown.about(""));
        let first = shown.ask("a");
        let again = shown.ask("a");
        shown.heard(again, &json!({"blocked": "No key", "acceptance": " "}));
        shown.heard(first, &json!({}));
        let work = shown.of("a").unwrap();
        assert_eq!(work.blocked.as_deref(), Some("No key"));
        assert_eq!(work.acceptance, None);
        let other = shown.ask("b");
        assert!(shown.of("a").is_none() && shown.of("b") == Some(&Work::default()));
        shown.heard(
            other,
            &json!({"reports": [{"outcome": "failed", "summary": "one"},
                                {"outcome": "passed", "summary": "two", "agent": "Codex"}],
                    "links": [{"url": "file:///C:/Windows/notepad.exe", "title": "Look"},
                              {"url": "https://example.test/pull/1", "title": ""}]}),
        );
        let work = shown.of("b").unwrap();
        assert_eq!(
            (work.reports, work.report.as_ref().unwrap().summary.as_str()),
            (2, "two")
        );
        assert_eq!(work.links.len(), 1, "never a program");
        assert_eq!(work.links[0].title, "https://example.test/pull/1");
    }
}
