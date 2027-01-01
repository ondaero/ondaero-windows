//! A link to a task, from anywhere: an alert, the site, a note, another program. All of them are opened by one place
//! (`win/mod.rs`, `open_task_window`).

/// The site whose links are this program's tasks too.
const SITE: &str = "https://ondaero.com/app";

/// The hub's id of the task a link is to: `ondaero://task/<id>`, or the site's `…/app/…?task=<id>`.
pub fn task_of(link: &str) -> Option<String> {
    let link = link.trim();
    let id = match link.strip_prefix("ondaero://task/") {
        Some(id) => id.trim_end_matches('/'),
        None => {
            let rest = link.strip_prefix(SITE)?;
            if !rest.starts_with(['/', '?']) {
                return None;
            }
            let (_, query) = rest.split('#').next()?.split_once('?')?;
            query
                .split('&')
                .find_map(|part| part.strip_prefix("task="))?
        }
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    ((1..=64).contains(&id.len()) && id.chars().all(plain)).then(|| id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_names_its_task_and_nothing_else_is_one() {
        for (link, id) in [
            ("ondaero://task/5e7f7890a5de3b32", Some("5e7f7890a5de3b32")),
            (" ondaero://task/a-b_c/ ", Some("a-b_c")),
            ("https://ondaero.com/app/lists/l1?task=t1", Some("t1")),
            (
                "https://ondaero.com/app/lists/l1/board?full=1&task=t1#x",
                Some("t1"),
            ),
            ("https://ondaero.com/app?task=t1", Some("t1")),
            ("https://ondaero.com/app/lists/l1", None),
            ("https://ondaero.com/app/lists/l1?task=", None),
            ("https://ondaero.com/application?task=t1", None),
            ("https://ondaero.com.example.test/app?task=t1", None),
            ("http://ondaero.com/app?task=t1", None),
            ("https://ondaero.com/app?task=t1/../x", None),
            ("ondaero://task/a b", None),
            ("ondaero://task/", None),
            ("ondaero://join?c=ABCD", None),
            ("--tasks", None),
        ] {
            assert_eq!(task_of(link).as_deref(), id, "{link}");
        }
        assert!(task_of(&format!("ondaero://task/{}", "a".repeat(65))).is_none());
    }
}
