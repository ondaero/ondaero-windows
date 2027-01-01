# Before a release of the Windows app

`packaging/windows/Gate.ps1` runs what a machine can check and writes the commit it passed on to `target/gate.json`;
`Pack.ps1` makes an installer by hand only of that commit. A test named below that is gone stops the gate too. What the
other apps must have is in `docs/parity.md` of ondaero-web.

A release also waits for every line of "By a person", with a name and a date in the release's card.

## What must work, and which test says so

| Scenario | Test |
| --- | --- |
| Sign in with a code, a wrong one, sign out | `an_account_signs_in_with_its_e_mail_then_six_digits`, `an_account_s_page_shows_its_e_mail_and_signs_this_device_out` |
| Add, complete, delete a task, and take it back | `quick_device_task`, `a_new_task_being_typed_is_kept_by_a_click_elsewhere`, `undo_takes_the_newest_delete_until_its_time_is_up` |
| Order and columns on a board, dragging | `everything_dragged_lands_where_it_shows`, `an_order_made_by_hand_goes_to_the_hub_and_survives_its_answer`, `reordered_columns_keep_cards_on_both_clients` |
| Several tasks at once | `several_are_changed_at_once_and_put_back` |
| Invite, members, a viewer cannot change, leave | `the_people_of_a_space_are_managed_by_its_owner`, `a_viewer_s_changes_are_undone`, `a_member_may_leave_a_space_but_not_its_only_owner` |
| No connection: kept, shown, sent once, back after a restart | `changes_made_while_away_survive_the_welcome`, `lists_changed_while_away_outlive_the_app`, `what_was_typed_and_files_on_their_way_outlive_the_app` |
| The same task changed in two places | `a_note_changed_here_and_elsewhere_while_apart_keeps_both`, `steps_and_tags_changed_here_and_elsewhere_while_apart_are_all_there` |
| Access taken away: nothing of it is sent | `reconnect_after_revocation_never_replays_a_delete_or_a_private_note`, `unsent_changes_go_to_no_other_person_and_to_nothing_deleted_at_the_hub` |
| Files on a task | `files_go_one_after_another`, `a_file_whose_answer_was_lost_is_not_put_twice` |
| An assistant asks, a person decides | `a_request_is_told_once_and_answered_once`, `every_change_is_shown_as_it_was_and_will_be` |
| Keyboard alone | `the_keyboard_goes_on_where_a_done_task_was`, `a_dialog_keeps_what_is_typed_and_gives_the_focus_back`, `a_menu_offers_what_may_be_done_and_is_found_by_letters` |
| A screen reader: every thing pressed has a name | `a_screen_reader_reads_the_window_and_presses`, `what_is_pressed_is_named_by_the_words_on_it` |
| Sizes, scales, dark, light, high contrast, Russian and English | `every_page_of_tasks_is_drawn_to_a_file`, `every_page_is_drawn_to_a_file` |
| The shared parts look as they did, each state unlike the others | `every_shared_part_is_drawn_to_a_file`, `what_is_said_of_each_part_is_true` |
| A day of use leaves no memory or handles behind | `a_day_of_switching_pages_leaves_nothing_behind` |

## With a hub

Not in the gate: these need a test hub and its settings, said beside each test in the code.
`an_account_is_made_in_the_window` (an account from nothing to invitations, a second device, an assistant's requests),
`a_real_hub_has_every_change_after_the_line_drops`, `a_real_hub_passes_a_file_from_one_person_to_another`.

## By a person

1. Look through the pictures the gate made (`target/gate/run/pictures`): nothing cut off, nothing over another.
2. Install over the version people have: settings and tasks are there, the shortcut opens Tasks, the island shows.
3. With the mouse: add a task, drag it on a board, attach a file, answer a question of an assistant.
4. Narrator: add a task, open it, set a date, complete it.
5. A touch screen, if there is one: scroll a page and a board, hold a task for its menu.

## Only on Windows, or only elsewhere

The island, media and volume, clipboard history, files kept on the island and questions of local coding agents are
Windows' own. Chat of a space, time on a task and the archive of one's data are on the web only; Settings opens the site
for the last.
