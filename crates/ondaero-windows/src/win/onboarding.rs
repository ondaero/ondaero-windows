// SPDX-License-Identifier: GPL-3.0-or-later

//! Onboarding, profile, approvals and person invites (onboarding-spec.md, C1–C8): what each card and button of the
//! Welcome screens (welcome_window.rs) and of the Devices page does. The steps themselves are sums
//! (crate::onboarding), the screens welcome.rs's and the rows panel.rs's; talking to the hub runs
//! on threads of its own, which note what happened (`panel::note_hub`) and ask for a redraw, or hand what touches the
//! app to its thread as a local message (`sync::tell`).

use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Value, json};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

use super::sync::{refresh, send, tell};
use super::{App, Mode, with_app};
use crate::onboarding::{self, Act, CodeKind, Entry, FoundHub, Step};
use crate::panel::{self, Approval, HubNote, PersonInvite, Section};

/// The `request_id`s of the profile change and the person invite waiting for the hub's answer.
static PROFILE_REQUEST: Mutex<Option<String>> = Mutex::new(None);
static PERSON_REQUEST: Mutex<Option<String>> = Mutex::new(None);

/// Local messages from the threads here to the app's.
const ONBOARDED: &str = "onboarded";
const ANSWERED: &str = "join_answered";

fn note(change: impl FnOnce(&mut HubNote)) {
    panel::note_hub(change);
    refresh();
}

/// A problem in the onboarding's words, the buttons back.
fn failed(words: &str) {
    note(|n| n.flow.failed(words));
}

/// A problem with what is typed in `entry`, said under it.
fn failed_at(entry: Entry, words: &str) {
    note(|n| n.flow.failed_at(entry, words));
}

/// `act` pressed on a Welcome screen or the Devices page.
pub(super) fn press(act: Act) {
    let now = panel::hub_note();
    // While the hub is asked, only what doesn't ask it again.
    // (An account's device waiting for its other devices may give up on them: Recover.)
    if now.flow.busy
        && now.flow.step.is_some()
        && !matches!(act, Act::Allow | Act::Deny | Act::Recover)
    {
        return;
    }
    match act {
        Act::Local => {
            with_app(|app| {
                app.onboarding_done();
                panel::note_hub(|n| n.flow.close());
                app.open_main(Mode::Tasks);
            });
        }
        Act::Join | Act::Next => {
            note(|n| n.flow.go(Step::Find));
            search();
        }
        Act::Cloud => {
            if now.flow.cloud_ready {
                // Straight to the e-mail: the cloud hub's certificate is a public one (line.rs, `Trust::Public`).
                note(|n| n.flow.cloud());
            } else {
                note(|n| n.flow.go(Step::Cloud));
            }
        }
        Act::CreateAccount => note(|n| n.flow.creating(true)),
        Act::HaveAccount => note(|n| n.flow.creating(false)),
        Act::Terms => open_page("terms"),
        Act::Privacy => open_page("privacy"),
        Act::SelfHost => note(|n| n.flow.go(Step::SelfHost)),
        Act::NewHub => note(|n| n.flow.go(Step::NewHub)),
        Act::Guide => unsafe {
            let _ = ShellExecuteW(
                None,
                w!("open"),
                &HSTRING::from(panel::HUB_GUIDE),
                None,
                None,
                SW_SHOWNORMAL,
            );
        },
        Act::CopyCommand => {
            copy(panel::HUB_COMMAND);
            note(|n| n.flow.say("Copied: paste it on the server"));
        }
        Act::Search => search(),
        Act::Hub(place) => {
            if let Some(hub) = now.flow.found.get(place).cloned() {
                choose(hub);
            }
        }
        Act::UseAddress => use_address(&now.text(Entry::Address)),
        Act::UseLink => match onboarding::parse_link(&now.text(Entry::Link)) {
            Some(link) => {
                let code = link.code.clone();
                note(|n| {
                    n.flow.hub = Some(link.hub());
                    n.flow.code(CodeKind::Device);
                    n.texts.insert(Entry::Code, code);
                });
                sign_in();
            }
            None => failed_at(
                Entry::Link,
                "That is not an ondaero://join link. Copy it again",
            ),
        },
        Act::SetUp => set_up(&now),
        Act::ShowQr
            if now.flow.step.is_none()
                && now.hub.is_none()
                && !now.stale
                && crate::cloud::ready() =>
        {
            panel::note_hub(|n| {
                n.flow.open_from_settings();
                n.flow.cloud();
            });
            phone_login();
            with_app(|app| app.open_main(Mode::Welcome));
        }
        Act::ShowQr if now.flow.is_cloud() => phone_login(),
        Act::AcceptQr if now.flow.step == Some(Step::PhoneQr) && now.flow.qr_account.is_some() => {
            note(|n| {
                if n.flow.qr_account.is_some() {
                    n.flow.busy = true;
                    n.flow.status = Some("Signing in…".into());
                }
            });
        }
        Act::ShowQr | Act::AcceptQr => {}
        Act::WithDevice => note(|n| {
            n.texts.remove(&Entry::Code);
            n.flow.code(CodeKind::Device);
        }),
        Act::Invited => note(|n| n.flow.code(CodeKind::Invite)),
        Act::WithEmail => note(|n| n.flow.go(Step::Email)),
        Act::SignIn if now.flow.is_cloud() => cloud_sign_in(&now),
        Act::SignIn => sign_in(),
        Act::EnterEmailCode => {
            if !onboarding::email_ok(&now.text(Entry::Email)) {
                return failed_at(Entry::Email, "Check the e-mail");
            }
            note(|n| {
                n.texts.remove(&Entry::AccountCode);
                n.texts.remove(&Entry::EmailCode);
                n.flow.go(Step::EmailCode);
            });
        }
        Act::SendEmail if now.flow.is_cloud() => cloud_send_email(&now),
        Act::SendEmail => send_email(&now),
        Act::SignInEmail if now.flow.is_cloud() => cloud_sign_in(&now),
        Act::Recover if now.flow.recover_open && !now.flow.recovering => {
            note(|n| n.flow.recover());
            cloud_send_email(&panel::hub_note());
        }
        Act::Recover => {}
        Act::SignInEmail => {
            let code = onboarding::plain_code(&now.text(Entry::EmailCode));
            if code.len() == 8 {
                join_with(code, Entry::EmailCode);
            } else {
                failed_at(
                    Entry::EmailCode,
                    "Type the 8 letters and digits from the e-mail",
                );
            }
        }
        // Answered at Done (or on the Devices page): from Done, on to Tasks.
        Act::Move | Act::Keep => {
            let done = now.flow.step == Some(Step::Done);
            note(|n| n.flow.moving = None);
            with_app(|app| {
                if act == Act::Move {
                    app.local_move_now();
                } else {
                    app.local_keep();
                }
                if done {
                    app.welcome_finished();
                }
            });
        }
        Act::Finish => {
            with_app(App::welcome_finished);
        }
        Act::Back => note(|n| n.flow.back()),
        Act::Cancel => {
            with_app(|app| {
                panel::note_hub(|n| n.flow.close());
                app.show_devices();
            });
        }
        Act::Advanced => note(|n| n.flow.advanced = !n.flow.advanced),
        Act::SaveProfile => save_profile(&now),
        Act::InvitePerson => note(|n| {
            n.person_form = true;
            n.person_invite = None;
            n.person_status = None;
            n.person_space = 0;
            n.texts.remove(&Entry::InviteName);
            n.texts.remove(&Entry::InviteEmail);
        }),
        Act::CreateInvite => create_invite(&now),
        Act::CopyLink => {
            if let Some(invite) = &now.person_invite {
                copy(&invite.link);
                note(|n| n.person_status = Some("Link copied".into()));
            }
        }
        Act::Allow => answer(&now, true),
        Act::Deny => answer(&now, false),
        Act::ConfirmEmail => super::account::confirm_email(&now),
        Act::DeleteAccount => super::account::delete(&now),
        Act::ApiGuide | Act::MyData | Act::Connected => unsafe {
            let path = match act {
                Act::MyData => "app/settings#settings-data",
                Act::Connected => "app/settings#settings-assistants",
                _ => "developers",
            };
            let page = format!("{}/{path}", crate::cloud::endpoint().origin());
            let _ = ShellExecuteW(
                None,
                w!("open"),
                &HSTRING::from(page),
                None,
                None,
                SW_SHOWNORMAL,
            );
        },
        Act::LoadKeys => super::account::load_keys(true),
        Act::CreateKey => super::account::create_key(&now),
        Act::CopyKey => {
            if let Some(key) = &now.key_made {
                let owner = with_app(|app| app.shell.as_ref().map(|shell| shell.hwnd)).flatten();
                let copied =
                    owner.is_some_and(|owner| super::field::set_secret_clipboard(owner, key));
                note(|n| {
                    n.key_status = Some(
                        if copied {
                            "Copied: paste it where it is needed"
                        } else {
                            "Couldn\u{2019}t copy the key. Try again"
                        }
                        .into(),
                    );
                });
            }
        }
        Act::KeyDone => note(|n| {
            n.key_made = None;
            n.key_status = None;
        }),
    }
}

/// Text on the clipboard, from Ondaero's window.
fn copy(text: &str) {
    let owner = with_app(|app| app.shell.as_ref().map(|shell| shell.hwnd)).flatten();
    if let Some(owner) = owner {
        super::field::set_clipboard(owner, text);
    }
}

/// Text pasted into a field (Ctrl+V): a link pasted for a code also says which hub it is.
pub(super) fn paste(entry: Entry, pasted: &str) {
    panel::note_hub(|n| {
        if n.flow.error_at == Some(entry) {
            n.flow.error = None;
            n.flow.error_at = None;
        }
        let link = entry.paste(n.texts.entry(entry).or_default(), pasted);
        if let Some(link) = link {
            n.flow.hub = Some(link.hub());
        }
    });
}

/// The hubs on this network looked for again, on a thread.
fn search() {
    note(|n| {
        n.flow.searching = true;
        n.flow.status = None;
    });
    let _ = std::thread::Builder::new()
        .name("ondaero-search".into())
        .spawn(|| {
            let found: Vec<FoundHub> = super::joining::discover(Duration::from_secs(2))
                .iter()
                .filter_map(|(host, said)| FoundHub::of(host, said))
                .collect();
            note(|n| {
                n.flow.searching = false;
                n.flow.found = found;
            });
        });
}

/// A hub picked: set up if it is new (its name offered), signed in to otherwise.
fn choose(hub: FoundHub) {
    note(|n| {
        if hub.setup && n.text(Entry::HubName).is_empty() {
            n.texts.insert(Entry::HubName, hub.name.clone());
        }
        n.flow.choose(hub);
    });
}

/// The address typed, asked what hub it is.
fn use_address(text: &str) {
    let Some(endpoint) = super::joining::explicit_endpoint(text) else {
        failed_at(Entry::Address, super::joining::Problem::BadAddress.words());
        return;
    };
    note(|n| n.flow.wait("Looking at that address\u{2026}"));
    let _ = std::thread::Builder::new()
        .name("ondaero-look".into())
        .spawn(move || match super::joining::look_at(&endpoint) {
            Ok(hub) => {
                panel::note_hub(|n| n.flow.busy = false);
                choose(hub);
            }
            Err(problem) => failed_at(Entry::Address, problem.words()),
        });
}

/// The code typed (or from a link) used to sign in.
fn sign_in() {
    let code = onboarding::plain_code(&panel::hub_note().text(Entry::Code));
    if code.len() == 12 {
        join_with(code, Entry::Code);
    } else {
        failed_at(Entry::Code, "Type the 12 letters and digits of the code");
    }
}

/// This computer joins the hub chosen with `code` (typed in `entry`, where a problem with it is said), on a thread;
/// asked to confirm on another device, it shows the number to compare.
fn join_with(code: String, entry: Entry) {
    let Some(hub) = panel::hub_note().flow.hub else {
        failed("Choose a hub first");
        return;
    };
    let Some(dir) = super::sync::dir() else {
        return;
    };
    note(|n| n.flow.wait("Signing in\u{2026}"));
    let _ = std::thread::Builder::new()
        .name("ondaero-join".into())
        .spawn(move || {
            let check = |number: &str| note(|n| n.flow.confirm(number));
            match super::joining::join_found(&dir, &hub, &code, &check) {
                Ok(joined) => tell(json!({"t": ONBOARDED, "name": joined.name})),
                Err(problem) => failed_at(entry, problem.words()),
            }
        });
}

/// The setup form sent (`POST /v1/setup`), on a thread.
fn set_up(now: &HubNote) {
    let code = onboarding::plain_code(&now.text(Entry::SetupCode));
    let owner = now.text(Entry::OwnerName);
    let email = now.text(Entry::OwnerEmail);
    let hub_name = now.text(Entry::HubName);
    if code.len() != 12 {
        return failed_at(
            Entry::SetupCode,
            "Type the 12 letters and digits of the setup code",
        );
    }
    if !onboarding::name_ok(&owner) {
        return failed_at(Entry::OwnerName, "Type your name, up to 40 letters");
    }
    if !email.trim().is_empty() && !onboarding::email_ok(&email) {
        return failed_at(Entry::OwnerEmail, "Check the e-mail, or leave it empty");
    }
    if !hub_name.trim().is_empty() && !onboarding::name_ok(&hub_name) {
        return failed_at(Entry::HubName, "The hub name is up to 40 letters");
    }
    let Some(hub) = now.flow.hub.clone() else {
        return failed("Choose a hub first");
    };
    let Some(dir) = super::sync::dir() else {
        return;
    };
    note(|n| n.flow.wait("Setting up\u{2026}"));
    let _ = std::thread::Builder::new()
        .name("ondaero-setup".into())
        .spawn(move || {
            let asked = super::joining::Setup {
                code: &code,
                owner: &owner,
                email: &email,
                hub_name: &hub_name,
            };
            match super::joining::setup(&dir, &hub, &asked) {
                Ok(joined) => tell(json!({"t": ONBOARDED, "name": joined.name})),
                Err(problem) => failed_at(Entry::SetupCode, problem.words()),
            }
        });
}

/// A code asked for by e-mail, on a thread; then the step for it.
fn send_email(now: &HubNote) {
    let email = now.text(Entry::Email);
    if !onboarding::email_ok(&email) {
        return failed_at(Entry::Email, "Check the e-mail");
    }
    let Some(hub) = now.flow.hub.clone() else {
        return failed("Choose a hub first");
    };
    note(|n| n.flow.wait("Sending\u{2026}"));
    let _ = std::thread::Builder::new()
        .name("ondaero-email-code".into())
        .spawn(move || match super::joining::email_code(&hub, &email) {
            Ok(()) => note(|n| {
                n.flow.busy = false;
                n.texts.remove(&Entry::EmailCode);
                n.flow.go(Step::EmailCode);
            }),
            Err(problem) => failed_at(Entry::Email, problem.words()),
        });
}

/// This moment, in ms since 1970.
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

/// A page of Ondaero's site, in the browser, in the language of Ondaero's words.
fn open_page(page: &str) {
    let lang = crate::cloud::ui_lang();
    let page = format!("https://ondaero.com/{page}?lang={lang}");
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(page),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// An Ondaero account's code asked for, on a thread; then the step for it (with a word if only existing accounts
/// sign in now).
fn cloud_send_email(now: &HubNote) {
    let email = now.text(Entry::Email);
    if !onboarding::email_ok(&email) {
        // Back where the e-mail is typed, if it isn't there.
        return note(|n| {
            n.flow.busy = false;
            n.flow.go(Step::Email);
            n.flow.failed_at(Entry::Email, "Check the e-mail");
        });
    }
    let creating = now.flow.creating;
    let mut attempt = 0;
    note(|n| {
        attempt = n.flow.next_attempt();
        n.flow.wait("Sending\u{2026}");
    });
    let _ = std::thread::Builder::new()
        .name("ondaero-account-code".into())
        .spawn(move || {
            let sent = super::joining::cloud_code(&email, creating);
            note(|n| {
                if n.flow.attempt != attempt {
                    return;
                }
                match sent {
                    Ok(info) => {
                        n.flow.busy = false;
                        n.flow.signup_closed = !info.signup;
                        n.texts.remove(&Entry::AccountCode);
                        n.flow.go(Step::EmailCode);
                    }
                    Err(problem) => {
                        let at = if n.flow.step == Some(Step::Email) {
                            Entry::Email
                        } else {
                            Entry::AccountCode
                        };
                        n.flow.failed_at(at, problem.words());
                    }
                }
            });
        });
}

/// The secret lives on this worker only. Changing screens invalidates this generation,
/// including when a request completes after the user closed and reopened Welcome.
fn phone_login() {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let Some(dir) = super::sync::dir() else {
        return;
    };
    let generation = NEXT.fetch_add(1, Ordering::Relaxed);
    note(|n| {
        n.flow.go(Step::PhoneQr);
        n.flow.qr_generation = generation;
    });
    let run = move || -> Result<(), crate::cloud::Problem> {
        let at = crate::cloud::endpoint();
        let login = super::joining::pc_start(&dir, &at)?;
        let rows = crate::share::qr_rows(&login.link());
        note(|n| {
            if n.flow.qr_generation == generation {
                n.flow.qr_rows = rows;
                n.flow.check = Some(login.check.clone());
            }
        });
        let mut next = std::time::Instant::now() + Duration::from_secs(1);
        let mut missed = 0;
        loop {
            let state = panel::hub_note().flow;
            if state.qr_generation != generation {
                login.cancel(&at);
                return Ok(());
            }
            if login.expired() {
                return Err(crate::cloud::Problem::Expired);
            }
            if state.qr_account.is_some() && state.busy {
                let hub = super::joining::pc_finish(&dir, &at, &login)?;
                tell(json!({"t": ONBOARDED,"name":hub.name}));
                return Ok(());
            }
            if state.qr_account.is_none() && std::time::Instant::now() >= next {
                match login.poll(&at) {
                    Ok(account) => {
                        missed = 0;
                        if account.is_some() {
                            note(|n| {
                                if n.flow.qr_generation == generation {
                                    n.flow.qr_account = account;
                                    n.flow.qr_rows.clear();
                                }
                            });
                        }
                    }
                    Err(crate::cloud::Problem::NotReached) if missed < 2 => missed += 1,
                    Err(problem) => return Err(problem),
                }
                next = std::time::Instant::now() + Duration::from_secs(2);
            }
            std::thread::sleep(Duration::from_millis(180));
        }
    };
    if std::thread::Builder::new()
        .name("ondaero-phone-login".into())
        .spawn(move || {
            if let Err(error) = run() {
                note(|n| {
                    if n.flow.qr_generation == generation {
                        n.flow.failed(error.words());
                    }
                });
            }
        })
        .is_err()
    {
        failed(crate::cloud::Problem::NotReached.words());
    }
}

/// This computer signs in to the account with the six digits typed, on a thread: in at once, or after one of the
/// account's devices allows it (its number shown meanwhile); a no, a wait run out, or a problem said under the code.
fn cloud_sign_in(now: &HubNote) {
    let pair = now.flow.step == Some(Step::Code);
    let field = if pair {
        Entry::Code
    } else {
        Entry::AccountCode
    };
    let code = onboarding::plain_code(&now.text(field));
    if pair && code.len() != 12 {
        return failed_at(field, "Type the 12 letters and digits of the code");
    }
    if !pair && code.len() != onboarding::ACCOUNT_CODE {
        return failed_at(Entry::AccountCode, "Type the 6 digits from the e-mail");
    }
    let email = if pair {
        String::new()
    } else {
        now.text(Entry::Email)
    };
    let recover = !pair && now.flow.recovering;
    let creating = !pair && now.flow.creating;
    let Some(dir) = super::sync::dir() else {
        return;
    };
    let mut attempt = 0;
    note(|n| {
        attempt = n.flow.next_attempt();
        n.flow.wait("Signing in\u{2026}");
    });
    let _ = std::thread::Builder::new()
        .name("ondaero-account".into())
        .spawn(move || {
            let mine = || panel::hub_note().flow.attempt == attempt;
            let pending = |asked: &crate::cloud::Pending| {
                note(|n| {
                    if n.flow.attempt == attempt {
                        n.flow.pending(&asked.check, asked.recover_after_ms, now_ms());
                        n.flow.recovering = false;
                        n.texts.remove(&field);
                        n.flow.recover_at = asked.recover_after_ms.and_then(|ms| {
                            // Round up to the first full minute in which recovery is available.
                            let ms = ms.checked_add(59_999)?.div_euclid(60_000) * 60_000;
                            let (t, _) = super::usage::local(ms)?;
                            Some(format!("{:02}.{:02}.{} {:02}:{:02}", t.wDay, t.wMonth, t.wYear, t.wHour, t.wMinute))
                        });
                        n.flow.status = Some("Waiting for approval\u{2026}".into());
                    }
                });
            };
            let signed = super::joining::cloud_sign_in(
                &dir,
                &email,
                &code,
                creating,
                recover,
                &pending,
                &|| !mine(),
            );
            if !mine() {
                return;
            }
            match signed {
                Ok((hub, _)) => tell(json!({"t": ONBOARDED, "name": hub.name})),
                Err(problem) => note(|n| {
                    if matches!(problem, crate::cloud::Problem::WrongCode) {
                        n.texts.remove(&field);
                    }
                    n.flow.failed_at(field, problem.words());
                    // Nobody said yes: from a day after the first wait, a new code lets this device in without them.
                    if let Some(after) = n.flow.recover_after_ms
                        && matches!(problem, crate::cloud::Problem::Denied | crate::cloud::Problem::Expired)
                    {
                        let now = now_ms();
                        n.flow.recover_open = now >= after;
                        if now < after && n.flow.recover_at.is_none() {
                            let hours = (after - now + 3_599_999) / 3_600_000;
                            n.flow.status = Some(format!(
                                "Can\u{2019}t reach your other devices? In {hours} h a new code signs this device in \
                                 without them"
                            ));
                        }
                    }
                }),
            }
        });
}

/// The profile saved (`profile`), over the line.
fn save_profile(now: &HubNote) {
    let name = now.text(Entry::ProfileName);
    let email = now.text(Entry::ProfileEmail);
    if !onboarding::name_ok(&name) {
        note(|n| n.profile_status = Some("Type your name, up to 40 letters".into()));
        return;
    }
    // An account's e-mail is its sign-in, changed only with a code to the new address (account.rs): that answer is
    // the one said then.
    let new_email = now.cloud && super::account::another_email(&email, &now.account);
    if new_email && !onboarding::email_ok(&email) {
        note(|n| n.profile_status = Some("Check the e-mail".into()));
        return;
    }
    if !now.cloud && !email.trim().is_empty() && !onboarding::email_ok(&email) {
        note(|n| n.profile_status = Some("Check the e-mail, or leave it empty".into()));
        return;
    }
    let id = super::tasks_hub::new_id();
    if let Ok(mut waiting) = PROFILE_REQUEST.lock() {
        *waiting = (!new_email).then(|| id.clone());
    }
    let mut asked = json!({"t": "profile", "name": name.trim(), "request_id": id});
    if !now.cloud {
        asked["email"] = json!(email.trim().to_lowercase());
    }
    send(&asked);
    if new_email {
        super::account::change_email(&email);
    } else {
        note(|n| n.profile_status = Some("Saving\u{2026}".into()));
    }
}

/// A person invite asked for (`person_invite_create`), over the line.
fn create_invite(now: &HubNote) {
    let name = now.text(Entry::InviteName);
    let email = now.text(Entry::InviteEmail);
    if !onboarding::name_ok(&name) {
        note(|n| n.person_status = Some("Type their name, up to 40 letters".into()));
        return;
    }
    if !email.trim().is_empty() && !onboarding::email_ok(&email) {
        note(|n| n.person_status = Some("Check the e-mail, or leave it empty".into()));
        return;
    }
    let id = super::tasks_hub::new_id();
    let mut asked = json!({"t": "team", "op": "person_invite_create", "request_id": id,
        "name": name.trim()});
    if !email.trim().is_empty() {
        asked["email"] = json!(email.trim().to_lowercase());
    }
    if let Some((space, _)) = now
        .person_space
        .checked_sub(1)
        .and_then(|at| now.spaces.get(at))
    {
        asked["space_id"] = json!(space);
        asked["role"] = json!("editor");
    }
    if let Ok(mut waiting) = PERSON_REQUEST.lock() {
        *waiting = Some(id);
    }
    send(&asked);
    note(|n| n.person_status = Some("Creating\u{2026}".into()));
}

/// The owner's answer to the device asking first, on a thread.
fn answer(now: &HubNote, allow: bool) {
    let Some(asking) = now.approvals.first().cloned() else {
        return;
    };
    let (person, new_person) = now.who_answer();
    if allow
        && new_person
            .as_deref()
            .is_some_and(|name| !onboarding::name_ok(name))
    {
        note(|n| n.approving = Some("Type their name first".into()));
        return;
    }
    let Some(dir) = super::sync::dir() else {
        return;
    };
    note(|n| n.approving = Some("Sending\u{2026}".into()));
    let _ = std::thread::Builder::new()
        .name("ondaero-answer".into())
        .spawn(move || {
            let status = super::joining::answer(
                &dir,
                &asking.id,
                allow,
                person.as_deref(),
                new_person.as_deref(),
            );
            let (status, error) = status.unzip();
            tell(json!({"t": ANSWERED, "join_id": asking.id, "status": status, "error": error}));
        });
}

impl App {
    /// Welcome answered for good: it no longer opens by itself.
    pub(super) fn onboarding_done(&mut self) {
        if !self.settings.onboarding_done {
            self.adopt(crate::settings::Settings {
                onboarding_done: true,
                ..self.settings.clone()
            });
        }
    }

    /// Ondaero's window open on Settings → Devices.
    pub(super) fn show_devices(&mut self) {
        self.open_main(Mode::Settings);
        if let Some(window) = &mut self.settings_window {
            window.show_section(Section::Devices);
        }
        self.draw_settings();
    }

    /// The deadline may pass while the window is open, even after the pending request expires.
    pub(super) fn update_recovery(&mut self) {
        if !self.welcome_shown() {
            return;
        }
        let mut changed = false;
        panel::note_hub(|n| {
            let flow = &mut n.flow;
            if flow.is_cloud()
                && flow.step == Some(Step::EmailCode)
                && !flow.recover_open
                && flow.recover_after_ms.is_some_and(|after| now_ms() >= after)
            {
                flow.recover_open = true;
                changed = true;
            }
        });
        if changed {
            self.draw_welcome();
        }
    }

    /// Welcome shown again from Settings → Devices ("Connect to a hub"), from its start, with a way back there.
    pub(super) fn show_welcome(&mut self) {
        panel::note_hub(|n| n.flow.open_from_settings());
        self.open_main(Mode::Welcome);
    }

    /// Welcome left by closing the window: answered for good, as "Only on this device" is (C1). A join under
    /// way goes on: its Done opens the window again.
    pub(super) fn welcome_closed(&mut self) {
        self.onboarding_done();
        let busy = panel::hub_note().flow.busy;
        if !busy {
            panel::note_hub(|n| n.flow.close());
        }
    }

    /// Done with Welcome (a hub joined, its question answered): on to Tasks in the same window.
    pub(super) fn welcome_finished(&mut self) {
        panel::note_hub(|n| n.flow.close());
        self.open_main(Mode::Tasks);
    }

    /// The first start with no hub and no earlier choice opens Welcome once (C1).
    pub(super) fn welcome_first_run(&mut self) {
        if self.settings.onboarding_done || self.settings.hub_skipped {
            return;
        }
        if super::sync::dir().is_some_and(|dir| super::joining::installed_pairing_exists(&dir)) {
            return;
        }
        panel::note_hub(|n| n.flow.open());
        self.open_main(Mode::Welcome);
    }

    /// What the hub (or a thread here) says about onboarding, the profile, approvals and person invites; whether
    /// it was one of those.
    pub(super) fn onboarding_heard(&mut self, message: &Value) -> bool {
        let text = |key: &str| message[key].as_str().unwrap_or_default().to_owned();
        match message["t"].as_str().unwrap_or_default() {
            ONBOARDED => {
                self.onboarding_done();
                let local = {
                    let board = self.planner_mut();
                    board.drop_empty_local();
                    board.local_count()
                };
                self.tasks_tell();
                let name = text("name");
                panel::note_hub(|n| {
                    if n.flow.step.is_none() {
                        n.flow.open();
                    }
                    n.flow.joined(&name, local);
                    for entry in [
                        Entry::Code,
                        Entry::EmailCode,
                        Entry::AccountCode,
                        Entry::SetupCode,
                        Entry::Link,
                    ] {
                        n.texts.remove(&entry);
                    }
                });
                // Done, on its own screen.
                self.open_main(Mode::Welcome);
            }
            "welcome" => {
                let me = &message["me"];
                let team = &message["team_capabilities"];
                let profile = me.get("email").is_some() || team["profile"] == true;
                let person_invites = team["person_invites"] == true;
                let id = me["person_id"].as_str().unwrap_or_default().to_owned();
                let name = me["name"].as_str().unwrap_or_default().to_owned();
                let email = me["email"].as_str().unwrap_or_default().to_owned();
                panel::note_hub(|n| {
                    // Somebody else signed in: nothing typed before is theirs.
                    if n.me_id != id {
                        n.texts.remove(&Entry::ProfileName);
                        n.texts.remove(&Entry::ProfileEmail);
                    }
                    n.me_id = id;
                    n.profile = profile;
                    n.person_invites = person_invites;
                    n.profile_heard(&name, &email);
                });
                super::account::heard_email(&email);
                self.draw_settings();
                return false;
            }
            "me" => self.me_heard(message),
            "profile_result" => {
                let mine = PROFILE_REQUEST
                    .lock()
                    .ok()
                    .and_then(|mut waiting| {
                        (waiting.as_deref() == message["request_id"].as_str())
                            .then(|| waiting.take())
                    })
                    .is_some();
                if !mine {
                    return true;
                }
                if message["me"].is_object() {
                    self.me_heard(&message["me"]);
                }
                let words = if message["ok"] == true {
                    "Saved"
                } else {
                    match message["error"].as_str() {
                        Some("email_taken") => "Someone on this hub already has this e-mail",
                        Some("invalid") => "Check the name and e-mail",
                        _ => "The hub could not save it. Try again",
                    }
                };
                panel::note_hub(|n| n.profile_status = Some(words.into()));
            }
            "team_result" if message["op"] == "person_invite_create" => {
                let mine = PERSON_REQUEST
                    .lock()
                    .ok()
                    .and_then(|mut waiting| {
                        (waiting.as_deref() == message["request_id"].as_str())
                            .then(|| waiting.take())
                    })
                    .is_some();
                if !mine {
                    return true;
                }
                self.person_invited(message);
            }
            "join_request" => {
                let asking = Approval {
                    id: text("join_id"),
                    device: message["name"]
                        .as_str()
                        .filter(|name| !name.is_empty())
                        .unwrap_or("A device")
                        .to_owned(),
                    platform: text("platform"),
                    check: text("check"),
                    people: message["people"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|person| {
                            Some((
                                person["id"].as_str()?.to_owned(),
                                person["name"].as_str().unwrap_or_default().to_owned(),
                            ))
                        })
                        .collect(),
                };
                if asking.id.is_empty() {
                    return true;
                }
                panel::note_hub(|n| {
                    if !n.approvals.iter().any(|known| known.id == asking.id) {
                        if n.approvals.is_empty() {
                            n.who = 0;
                            n.approving = None;
                            n.texts.remove(&Entry::NewPerson);
                        }
                        n.approvals.push(asking);
                    }
                });
                self.show_devices();
            }
            // Answered (here or by another owner), or gone.
            "join_done" => {
                let id = text("join_id");
                panel::note_hub(|n| {
                    n.invite = None;
                    drop_approval(n, &id);
                });
            }
            ANSWERED => {
                let id = text("join_id");
                panel::note_hub(|n| match message["status"].as_u64() {
                    // An account at its most devices: the request stays, for a yes once one is removed.
                    Some(409) if message["error"] == "device_limit" => {
                        n.approving = Some(
                            "Your account has as many devices as it may. Remove one below, then allow it"
                                .into(),
                        );
                    }
                    Some(200 | 404 | 409 | 410) => drop_approval(n, &id),
                    Some(400) => {
                        n.approving = Some("That person is not on the hub any more".into());
                    }
                    Some(403) => {
                        n.approving =
                            Some("Only the hub\u{2019}s owners can let devices in".into());
                    }
                    _ => n.approving = Some("The hub did not answer. Try again".into()),
                });
            }
            "device_signed_in" => {
                let who = message["person_name"]
                    .as_str()
                    .filter(|name| !name.is_empty())
                    .unwrap_or("Someone");
                let device = message["device"]["name"]
                    .as_str()
                    .or(message["device"].as_str())
                    .unwrap_or("a device");
                let how = if message["via"] == "email" {
                    "with a code by e-mail"
                } else {
                    "with an invite"
                };
                let words = if panel::hub_note().cloud {
                    // An account's own device: how it came in, and what to do if it wasn't you.
                    match message["via"].as_str() {
                        Some("recovery") => format!(
                            "{device} signed in to your account without approval. Not you? Remove it below"
                        ),
                        Some("approved") => format!(
                            "{device} signed in to your account, allowed on one of your devices"
                        ),
                        _ => {
                            format!("{device} signed in to your account. Not you? Remove it below")
                        }
                    }
                } else {
                    format!("{who} signed in on {device} {how}")
                };
                panel::note_hub(|n| n.notice = Some(words));
                self.show_devices();
            }
            _ => return false,
        }
        self.draw_settings();
        true
    }

    /// This person's name and e-mail, as the hub now has them (`me`).
    fn me_heard(&mut self, me: &Value) {
        let name = me["name"].as_str().unwrap_or_default().to_owned();
        let email = me["email"].as_str().unwrap_or_default().to_owned();
        panel::note_hub(|n| {
            let name = if name.is_empty() {
                n.me_name.clone()
            } else {
                name
            };
            n.profile_heard(&name, &email);
            n.profile = true;
        });
        super::account::heard_email(&email);
    }

    /// The hub's answer to a person invite: its code, QR code and link (with this hub's addresses where it left
    /// them out), or why not.
    fn person_invited(&mut self, message: &Value) {
        if message["ok"] != true {
            let words = match message["error"].as_str() {
                Some("email_taken") => "Someone on this hub already has this e-mail",
                Some("forbidden" | "not_owner") => "Only the hub\u{2019}s owners invite people",
                _ => "The hub did not make the invite. Try again",
            };
            panel::note_hub(|n| n.person_status = Some(words.into()));
            return;
        }
        let made = &message["result"];
        let hosts = super::sync::dir()
            .and_then(|dir| crate::line::Hub::load(&dir))
            .map(|hub| hub.hosts)
            .unwrap_or_default();
        let link = onboarding::link_with_hosts(made["link"].as_str().unwrap_or_default(), &hosts);
        let code = onboarding::plain_code(made["code"].as_str().unwrap_or_default());
        let emailed = (made["emailed"] == true)
            .then(|| panel::hub_note().text(Entry::InviteEmail).trim().to_owned())
            .filter(|email| !email.is_empty());
        panel::note_hub(|n| {
            n.person_form = false;
            n.person_status = None;
            n.person_invite = Some(PersonInvite {
                code: code
                    .as_bytes()
                    .chunks(4)
                    .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
                    .collect::<Vec<_>>()
                    .join("-"),
                qr: crate::share::qr_rows(&link),
                link,
                emailed,
            });
        });
    }
}

/// An approval no longer asked: the next (if any) shown, from "Mine".
fn drop_approval(n: &mut HubNote, id: &str) {
    let before = n.approvals.len();
    let first = n.approvals.first().is_some_and(|asking| asking.id == id);
    n.approvals.retain(|asking| asking.id != id);
    if first && n.approvals.len() < before {
        n.who = 0;
        n.approving = None;
        n.texts.remove(&Entry::NewPerson);
    }
}

#[cfg(test)]
mod tests {
    use super::super::shelf::tests::{picture, run_for};
    use super::*;

    /// What was changed while the hub was away, sent by the program started anew; after the test below, on its home.
    #[test]
    #[ignore = "needs a hub of its own that is stopped and started: ONDAERO_TEST_SWITCH"]
    fn marks_go_after_a_start() {
        super::super::tasks_window::TasksWindow::marks_go_after_a_start();
    }

    /// The reminders the hub keeps, as they come due and after the program was off (`ONDAERO_TEST_RINGS`: `here`, then
    /// `late`); after the test below, on its home.
    #[test]
    #[ignore = "needs a test hub and an account there: ONDAERO_TEST_RINGS"]
    fn reminders_come_from_the_hub() {
        let late = std::env::var("ONDAERO_TEST_RINGS").unwrap() == "late";
        super::super::tasks_window::TasksWindow::reminders_come_from_the_hub(late);
    }

    /// A link to a task starts the program (`ONDAERO_TEST_LINK`: which); after the test below, on its home.
    #[test]
    #[ignore = "needs a test hub and its tasks: ONDAERO_TEST_LINKS, ONDAERO_TEST_LINK, ONDAERO_TEST_SWITCH"]
    fn a_link_starts_the_program() {
        let what = std::env::var("ONDAERO_TEST_LINK").unwrap();
        super::super::tasks_window::TasksWindow::a_link_starts_the_program(&what);
    }

    /// The code in the last letter to `email`.
    fn code_to(email: &str) -> String {
        let mails =
            std::fs::read_to_string(std::env::var_os("ONDAERO_TEST_MAIL").unwrap()).unwrap();
        let letter = mails.lines().rfind(|line| line.contains(email)).unwrap();
        let letter: Value = serde_json::from_str(letter).unwrap();
        // Its first six digits that stand alone and are no colour.
        letter["body"]
            .as_str()
            .unwrap()
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '#')
            .find(|word| word.len() == 6 && word.bytes().all(|b| b.is_ascii_digit()))
            .unwrap()
            .to_owned()
    }

    /// One person signs out and another makes an account in the same program; after the tests above, on their home.
    #[test]
    #[ignore = "needs a test hub and its tasks: ONDAERO_TEST_LINKS, ONDAERO_TEST_MAIL, ONDAERO_CLOUD_URL"]
    fn another_person_signs_in() {
        use super::super::tasks_window::TasksWindow;
        let (task, before) = TasksWindow::one_person_leaves();
        super::super::settings_asks::press(crate::panel::Key::SignOut);
        TasksWindow::nothing_of_theirs_is_left();
        let email = format!("next{}@example.test", now_ms());
        with_app(App::show_welcome);
        with_app(|app| app.open_linked(&task));
        let settled = || {
            (0..100).any(|_| {
                run_for(100);
                !panel::hub_note().flow.busy
            })
        };
        press(Act::Cloud);
        press(Act::CreateAccount);
        note(|n| {
            n.texts.insert(Entry::Email, email.clone());
        });
        press(Act::SendEmail);
        assert!(settled());
        assert_eq!(
            panel::hub_note().flow.step,
            Some(Step::EmailCode),
            "{:?}",
            panel::hub_note().flow
        );
        let code = code_to(&email);
        note(|n| {
            n.texts.insert(Entry::AccountCode, code);
        });
        press(Act::SignInEmail);
        assert!((0..100).any(|_| {
            run_for(100);
            panel::hub_note().flow.step == Some(Step::Done)
        }));
        press(Act::Finish);
        TasksWindow::the_next_person_has_their_own(&task);
        let home = std::path::PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap());
        TasksWindow::one_is_taken_out_of_a_space(&home);

        // The first one comes back: the link pressed before they signed in opens their task.
        super::super::settings_asks::press(crate::panel::Key::SignOut);
        TasksWindow::nothing_of_theirs_is_left();
        with_app(App::show_welcome);
        with_app(|app| app.open_linked(&task));
        press(Act::Cloud);
        note(|n| {
            n.texts.insert(Entry::Email, before.clone());
        });
        press(Act::SendEmail);
        assert!(settled());
        let flow = panel::hub_note().flow;
        assert_eq!(flow.step, Some(Step::EmailCode), "{flow:?}");
        let code = code_to(&before);
        note(|n| {
            n.texts.insert(Entry::AccountCode, code);
        });
        press(Act::SignInEmail);
        let in_again = (0..150).any(|_| {
            run_for(100);
            panel::hub_note().flow.step == Some(Step::Done)
        });
        assert!(in_again, "{:?}", panel::hub_note().flow);
        press(Act::Finish);
        TasksWindow::the_first_is_back_at_their_task(&task);
        with_app(App::finish);
        super::super::APP.with(|slot| slot.borrow_mut().take());
    }

    /// The whole app's Welcome against a test cloud hub with sign-up open (`ONDAERO_CLOUD_URL`), its data in
    /// `ONDAERO_TEST_HOME`, the hub's mail in the file `ONDAERO_TEST_MAIL` (a line of JSON a letter: `to`, `body`): an
    /// address without an account is told so, the account is made, and signing up with it again is refused. With
    /// `ONDAERO_TEST_SHOTS`, pictures of each screen are asked for.
    #[test]
    #[ignore = "needs a desktop and a test hub: ONDAERO_TEST_HOME, ONDAERO_CLOUD_URL, ONDAERO_TEST_MAIL"]
    fn an_account_is_made_in_the_window() {
        let home = std::path::PathBuf::from(std::env::var_os("ONDAERO_TEST_HOME").unwrap());
        let dir = super::super::paths::roaming();
        assert!(dir.starts_with(&home) && crate::cloud::overridden().is_some());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            r#"{"language": "russian", "check_updates": false, "voice_assistant": false, "clipboard_history": false}"#,
        )
        .unwrap();
        unsafe {
            super::super::RoInitialize(super::super::RO_INIT_SINGLETHREADED).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let app = super::super::start().unwrap();
            super::super::APP.with(|slot| *slot.borrow_mut() = Some(app));
        }
        let shot = |name: &str| {
            run_for(900);
            if let Some(hwnd) = with_app(|app| app.shell.as_ref().map(|s| s.hwnd)).unwrap() {
                picture(name, hwnd);
            }
        };
        let settled = || {
            for _ in 0..100 {
                run_for(100);
                if !panel::hub_note().flow.busy {
                    return panel::hub_note();
                }
            }
            panic!("the hub did not answer");
        };
        with_app(|app| {
            if !app.welcome_shown() {
                app.show_welcome();
            }
        });
        let email = format!("new{}@example.test", now_ms());
        // A link pressed before there is an account: what it leads to is told once signed in.
        let links = std::env::var_os("ONDAERO_TEST_LINKS").is_some();
        if links {
            with_app(|app| app.open_linked("someone-elses"));
        }
        shot("1-welcome");
        press(Act::Cloud);
        shot("2-sign-in");
        note(|n| {
            n.texts.insert(Entry::Email, email.clone());
        });
        press(Act::SendEmail);
        let said = settled().flow;
        assert_eq!(
            said.error.as_deref(),
            Some(crate::cloud::Problem::NoAccount.words())
        );
        shot("3-no-account");
        press(Act::CreateAccount);
        shot("4-create");
        press(Act::SendEmail);
        assert_eq!(settled().flow.step, Some(Step::EmailCode));
        shot("5-code");
        let code = code_to(&email);
        note(|n| {
            n.texts.insert(Entry::AccountCode, code);
        });
        press(Act::SignInEmail);
        for _ in 0..100 {
            run_for(100);
            if panel::hub_note().flow.step == Some(Step::Done) {
                break;
            }
        }
        shot("6-done");
        assert_eq!(panel::hub_note().flow.step, Some(Step::Done));
        assert_eq!(
            crate::cloud::ask_code(&crate::cloud::endpoint(), &email, true),
            Err(crate::cloud::Problem::AccountExists)
        );
        if links {
            press(Act::Finish);
            run_for(900);
            super::super::tasks_window::TasksWindow::a_link_waited_for_the_sign_in();
        }
        if std::env::var_os("ONDAERO_TEST_SECOND").is_some() {
            press(Act::Finish);
            super::super::tasks_window::TasksWindow::a_second_device_comes(&home, &email);
            if std::env::var_os("ONDAERO_TEST_AGENTS").is_some() {
                super::super::tasks_window::TasksWindow::three_write_in_one_task(&home);
            }
            if std::env::var_os("ONDAERO_TEST_HIDING").is_some() {
                super::super::tasks_window::TasksWindow::what_the_web_hides_is_hidden(&home);
            }
        }
        super::super::tasks_window::TasksWindow::a_photo_goes_in_a_note(&home);
        super::super::tasks_window::TasksWindow::a_card_is_done_by_its_column(&email);
        if std::env::var_os("ONDAERO_TEST_ASKS").is_some() {
            a_name_goes_between_devices();
            super::super::tasks_window::TasksWindow::an_assistant_asks();
            super::super::tasks_window::TasksWindow::a_task_is_timed();
            super::super::tasks_window::TasksWindow::a_task_comes_again();
            super::super::tasks_window::TasksWindow::views_are_shared();
            super::super::tasks_window::TasksWindow::what_was_comes_back();
            super::super::tasks_window::TasksWindow::automations_work();
            if let Some(file) = std::env::var_os("ONDAERO_TEST_PHONE") {
                super::super::tasks_window::TasksWindow::a_routine_is_shared(file.as_ref());
            }
        }
        if std::env::var_os("ONDAERO_TEST_SWITCH").is_some() {
            super::super::tasks_window::TasksWindow::marks_wait_for_the_hub();
        }
        if std::env::var_os("ONDAERO_TEST_LINKS").is_some() {
            super::super::tasks_window::TasksWindow::two_change_one_task();
            super::super::tasks_window::TasksWindow::links_are_made_ready();
        }
        if std::env::var_os("ONDAERO_TEST_INVITES").is_some() {
            super::super::tasks_window::TasksWindow::invitations_are_answered(&home, &email);
            super::super::tasks_window::TasksWindow::a_space_changes_hands(&home);
            super::super::tasks_window::TasksWindow::a_space_and_a_board_are_left(&home);
            super::super::tasks_window::TasksWindow::a_member_is_managed(&home);
            super::super::tasks_window::TasksWindow::a_guest_joins_the_whole_space(&home);
        }
        with_app(super::super::App::finish);
        super::super::APP.with(|slot| slot.borrow_mut().take());
    }

    /// The name changed on the site is in Settings here at once, unless another is being typed; that one, saved, is
    /// the hub's.
    fn a_name_goes_between_devices() {
        use super::super::shelf::tests::run_for;
        use super::super::tasks_hub::ask_hub;
        let wait = |what: &str, came: &dyn Fn(&HubNote) -> bool| {
            let came = (0..100).any(|_| {
                run_for(100);
                came(&panel::hub_note())
            });
            assert!(
                came,
                "{what}: {:?}",
                panel::hub_note().text(Entry::ProfileName)
            );
        };
        let elsewhere = |name: &str| {
            ask_hub(
                "PATCH",
                "/api/v1/me",
                None,
                &serde_json::json!({"name": name}),
            )
        };
        elsewhere("Анна с сайта");
        wait("not heard", &|n| {
            n.text(Entry::ProfileName) == "Анна с сайта"
        });
        panel::note_hub(|n| {
            n.texts.insert(Entry::ProfileName, "Анна Пек".into());
        });
        elsewhere("Анна с телефона");
        wait("not heard", &|n| n.me_name == "Анна с телефона");
        assert_eq!(panel::hub_note().text(Entry::ProfileName), "Анна Пек");
        press(Act::SaveProfile);
        wait("not saved", &|n| {
            n.profile_status.as_deref() == Some("Saved")
        });
        assert_eq!(panel::hub_note().me_name, "Анна Пек");
        let has = ask_hub(
            "PATCH",
            "/api/v1/me",
            None,
            &serde_json::json!({"name": "Анна Пек"}),
        );
        assert!(has.to_string().contains("Анна Пек"), "{has}");
    }
}
