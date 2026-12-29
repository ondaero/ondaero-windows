// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

use crate::panel::Key;

/// A question in a row: its words in place of the row's own, and the word on the button that does it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Question {
    pub title: &'static str,
    pub subtitle: &'static str,
    pub action: &'static str,
}

/// What `key`'s button asks before it does its work; nothing for a button that does what it says at once (or can
/// be undone, as moving a tab).
pub fn question(key: Key) -> Option<Question> {
    let (title, subtitle, action) = match key {
        Key::ClearClipboard => (
            "Clear clipboard history?",
            "Everything you copied goes; pinned items stay",
            "Clear history",
        ),
        Key::ClearLeftOut => (
            "Clear copies from these programs?",
            "They go from the history for good; pinned items stay",
            "Clear",
        ),
        Key::ClearAppUsage => (
            "Clear app usage?",
            "Every app\u{2019}s time recorded so far goes; this can\u{2019}t be undone",
            "Clear",
        ),
        Key::ClearChat => (
            "Clear the conversation?",
            "Deleted here and from the AI\u{2019}s own history on this computer",
            "Clear",
        ),
        Key::ResetSettings => (
            "Reset every setting?",
            "Back to how Ondaero came, the Timer\u{2019}s lengths too; your data stays",
            "Reset",
        ),
        Key::LoadSettings => (
            "Load settings from a file?",
            "The ones here are replaced. To be able to go back, save them to a file first",
            "Choose file\u{2026}",
        ),
        Key::HubDevice(_) => (
            "Remove this device?",
            "It stops syncing at once; to come back it needs a new code",
            "Remove",
        ),
        Key::EarlierSignIns => (
            "Remove earlier sign-ins?",
            "Another device with the same name, if you have one, will have to sign in again",
            "Remove",
        ),
        Key::LeaveHub => (
            "Sign out of this hub?",
            "Your tasks stay on the hub. This computer stops syncing and keeps only its own",
            "Sign out",
        ),
        Key::SignOut => (
            "Sign out of this device?",
            "Your tasks stay in your account. This computer stops syncing and keeps only its own",
            "Sign out",
        ),
        Key::DeleteAccount => (
            "Delete your Ondaero account?",
            "A code goes to your e-mail first. The account\u{2019}s tasks, lists and devices are deleted; this computer keeps only its own",
            "Send code",
        ),
        Key::ApiToken(_) => (
            "Revoke this key?",
            "Everything that uses it loses access at once",
            "Revoke",
        ),
        Key::ForgetHub => (
            "Forget the old hub configuration?",
            "Its address and token here are deleted",
            "Forget",
        ),
        _ => return None,
    };
    Some(Question {
        title,
        subtitle,
        action,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_cannot_be_undone_is_asked_and_its_button_names_it() {
        for key in [
            Key::ClearClipboard,
            Key::ClearLeftOut,
            Key::ClearAppUsage,
            Key::ClearChat,
            Key::ResetSettings,
            Key::LoadSettings,
        ] {
            let asked = question(key).unwrap();
            assert!(asked.title.ends_with('?'));
            assert!(!asked.action.is_empty() && asked.action != "OK");
        }
        assert_eq!(question(Key::ResetPageOrder), None);
        assert_eq!(question(Key::BugReport), None);
        assert_eq!(question(Key::IgnoredApp(0)), None);
    }
}
