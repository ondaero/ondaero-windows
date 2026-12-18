// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 zickrian

//! An Ondaero account's own requests from Settings → Devices, each on a thread of its own: a new e-mail (a code to
//! the new address, then that code), and deleting the account (a code to its e-mail, then that code). Deleted, the
//! account's hub and tasks are forgotten here; this computer's own tasks stay.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::sync::{refresh, tell};
use crate::cloud::{self, AccountProblem, EmailChange, Endpoint};
use crate::line::Hub;
use crate::onboarding::{self, Entry};
use crate::panel::{self, HubNote};

fn note(change: impl FnOnce(&mut HubNote)) {
    panel::note_hub(change);
    refresh();
}

/// Where this computer's account is, and its token; none for a self-hosted hub or none at all.
fn account(dir: &Path) -> Option<(Hub, Endpoint, String)> {
    let hub = Hub::load(dir).filter(Hub::trusted)?;
    let at = Endpoint::of_hub(&hub)?;
    let token = super::secret::token(dir);
    (!token.is_empty()).then_some((hub, at, token))
}

/// `work` on a thread with the account, if this computer has one.
fn with_account(
    name: &str,
    work: impl FnOnce(PathBuf, Hub, Endpoint, String) + Send + 'static,
) -> bool {
    let Some(dir) = super::sync::dir() else {
        return false;
    };
    let Some((hub, at, token)) = account(&dir) else {
        return false;
    };
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || work(dir, hub, at, token))
        .is_ok()
}

/// Whether `typed` is another address than the account's (`now`), told apart as the hub tells them.
pub fn another_email(typed: &str, now: &str) -> bool {
    let typed = typed.trim();
    !typed.is_empty() && !typed.eq_ignore_ascii_case(now.trim())
}

/// A new e-mail for the account (saving the profile with another address): a code goes to it.
pub(super) fn change_email(email: &str) {
    let email = email.trim().to_lowercase();
    if !onboarding::email_ok(&email) {
        note(|n| n.profile_status = Some("Check the e-mail".into()));
        return;
    }
    let asked = with_account("ondaero-email", move |dir, hub, at, token| {
        let said = cloud::change_email(&at, &token, &json!({"email": email}));
        email_answered(&dir, hub, said, Some(&email));
    });
    if asked {
        note(|n| n.profile_status = Some("Sending\u{2026}".into()));
    }
}

/// The code mailed to the new address, typed: it is the account's e-mail now.
pub(super) fn confirm_email(now: &HubNote) {
    let code = now.text(Entry::NewEmailCode);
    if code.len() != onboarding::ACCOUNT_CODE {
        note(|n| n.profile_status = Some("Type the 6 digits from the e-mail".into()));
        return;
    }
    let asked = with_account("ondaero-email", move |dir, hub, at, token| {
        let said = cloud::change_email(&at, &token, &json!({"email_code": code}));
        email_answered(&dir, hub, said, None);
    });
    if asked {
        note(|n| n.profile_status = Some("Saving\u{2026}".into()));
    }
}

/// The hub's answer to a new e-mail (`asked`) or its code: on the page, and a changed address kept in `hub.json`.
fn email_answered(
    dir: &Path,
    mut hub: Hub,
    said: Result<EmailChange, AccountProblem>,
    asked: Option<&str>,
) {
    match said {
        Ok(EmailChange::Pending) => {
            let words = format!("A code is on its way to {}", asked.unwrap_or_default());
            note(|n| {
                n.email_pending = true;
                n.texts.remove(&Entry::NewEmailCode);
                n.profile_status = Some(words);
            });
        }
        Ok(EmailChange::Changed(email)) => {
            if !email.is_empty() && email != hub.email {
                hub.email.clone_from(&email);
                let _ = hub.save(dir);
            }
            note(|n| {
                n.email_pending = false;
                n.texts.remove(&Entry::NewEmailCode);
                if !email.is_empty() {
                    n.texts.insert(Entry::ProfileEmail, email.clone());
                    n.account = email;
                }
                n.profile_status = Some("Your e-mail is changed".into());
            });
        }
        Err(problem) => note(|n| n.profile_status = Some(problem.words().into())),
    }
}

/// The account's e-mail as the hub says it now (`welcome`, `me`: changed here or on another device), kept in
/// `hub.json` for the page.
pub(super) fn heard_email(email: &str) {
    let Some(dir) = super::sync::dir() else {
        return;
    };
    if let Some(mut hub) = Hub::load(&dir).filter(|hub| hub.cloud())
        && !email.is_empty()
        && hub.email != email
    {
        hub.email = email.to_owned();
        let _ = hub.save(&dir);
        panel::note_hub(|n| n.account = hub.email);
    }
}

/// "Delete account", asked and answered yes: a code to the account's e-mail.
pub(super) fn ask_delete_code() {
    let asked = with_account("ondaero-delete", |_, _, at, token| {
        let said = cloud::delete_code(&at, &token);
        note(|n| match said {
            Ok(()) => {
                n.delete_sent = true;
                n.texts.remove(&Entry::DeleteCode);
                n.delete_status = Some(format!("A code is on its way to {}", n.account));
            }
            Err(problem) => n.delete_status = Some(problem.words().into()),
        });
    });
    if asked {
        note(|n| n.delete_status = Some("Sending\u{2026}".into()));
    }
}

/// The code to delete the account, typed: deleted, its hub and tasks are forgotten here (this computer's own stay).
pub(super) fn delete(now: &HubNote) {
    let code = now.text(Entry::DeleteCode);
    if code.len() != onboarding::ACCOUNT_CODE {
        note(|n| n.delete_status = Some("Type the 6 digits from the e-mail".into()));
        return;
    }
    let asked = with_account("ondaero-delete", move |dir, _, at, token| {
        match cloud::delete_account(&at, &token, &code) {
            Ok(()) => {
                super::secret::forget(&dir);
                Hub::forget(&dir);
                note(|n| {
                    n.delete_sent = false;
                    n.delete_status = None;
                    n.texts.remove(&Entry::DeleteCode);
                    n.account_deleted = true;
                });
                // As if taken off the hub: only this computer's own tasks stay.
                tell(json!({"t": "removed"}));
            }
            Err(problem) => note(|n| n.delete_status = Some(problem.words().into())),
        }
    });
    if asked {
        note(|n| n.delete_status = Some("Deleting\u{2026}".into()));
    }
}

/// The account's API keys, asked of the hub once (again with `again`): for the page that shows them.
pub(super) fn load_keys(again: bool) {
    let now = panel::hub_note();
    if !now.cloud || !now.online || (now.keys_asked && !again) {
        return;
    }
    // Marked first: the page is drawn again before the answer, and must not ask a second time.
    panel::note_hub(|n| n.keys_asked = true);
    with_account("ondaero-keys", |_, _, at, token| keys_told(&at, &token));
}

/// The keys as the hub has them now, on the page.
fn keys_told(at: &Endpoint, token: &str) {
    let said = cloud::keys(at, token);
    note(|n| match said {
        Ok(keys) => n.keys = Some(keys),
        Err(problem) => n.key_status = Some(problem.words().into()),
    });
}

/// "Create key": the key waits on the page to be copied, shown nowhere and kept nowhere.
pub(super) fn create_key(now: &HubNote) {
    let name = now.text(Entry::KeyName).trim().to_owned();
    if name.is_empty() {
        note(|n| n.key_status = Some("Type what the key is for".into()));
        return;
    }
    if now
        .key_status
        .as_deref()
        .is_some_and(|words| words.ends_with('\u{2026}'))
    {
        return;
    }
    let write = now.key_write;
    let days = panel::KEY_DAYS
        .get(now.key_days)
        .unwrap_or(&panel::KEY_DAYS[0])
        .1;
    // Said before the thread starts, so its answer is never the one overwritten.
    note(|n| n.key_status = Some("Creating\u{2026}".into()));
    let asked = with_account(
        "ondaero-keys",
        move |_, _, at, token| match cloud::create_key(&at, &token, &name, write, days) {
            Ok(secret) => {
                note(|n| {
                    n.key_made = Some(secret);
                    n.key_status = None;
                    n.key_write = false;
                    n.texts.remove(&Entry::KeyName);
                });
                keys_told(&at, &token);
            }
            Err(problem) => note(|n| n.key_status = Some(problem.words().into())),
        },
    );
    if !asked {
        note(|n| n.key_status = Some(AccountProblem::NotReached.words().into()));
    }
}

/// "Revoke", asked and answered yes.
pub(super) fn revoke_key(id: String) {
    with_account(
        "ondaero-keys",
        move |_, _, at, token| match cloud::revoke_key(&at, &token, &id) {
            Ok(()) => note(|n| {
                if let Some(keys) = &mut n.keys {
                    keys.retain(|key| key.id != id);
                }
            }),
            Err(problem) => note(|n| n.key_status = Some(problem.words().into())),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_another_address_is_a_new_e_mail() {
        assert!(another_email("new@example.test", "anna@example.test"));
        assert!(!another_email(" Anna@Example.test ", "anna@example.test"));
        assert!(!another_email("  ", "anna@example.test"));
    }
}
