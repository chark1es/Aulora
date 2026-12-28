# M1, M3 and M5: what the desktop app has to prove

Written 28 December 2026 from [the architecture](architecture.md#milestones-through-release), the open items of
[the 01g mockup](../../mockups/rust-app/01g-ember-loam.html) and the
[release matrix](feature-audit.md#platform-release-matrix). The conditions for the desktop are:

- **M1** stops "on inaccessible controls, p95 frame above 16.7 ms for 100,000 mixed-height messages on any desktop or
  failed identity and encrypted attachment recovery".
- **M3** has to pass "D6 operator benchmark, forced TURN, no-LiveKit mode, revocation and capture consent".
- **M5** has to pass "the client replacement rehearsal".

**How to read it.** "Proved" names the test that fails without it. "By code" means that somebody read it and no test
would notice a mistake. "Nothing" means that. "Owner" means that only real computers can show it. Tests are named by
their function. Those of the shell are in [`ui-gpui`](../../rust/crates/ui-gpui/README.md) and use its samples. Those of
the app are in [`apps/desktop`](../../rust/apps/desktop/src/main.rs) and use the real screens with a made-up server.

**Where they run.** [`rust-shell.yml`](../../.github/workflows/rust-shell.yml) runs all of them on Ubuntu 24.04, macOS
and Windows, without a real display. No test here has seen a graphics card, a screen reader or an input method.

**State.** The tests marked ◦ were written with this page or shortly before, and haven't run yet.

## In short

| Condition | State |
| --- | --- |
| Inaccessible controls | Names, roles and keys proved. **What VoiceOver, NVDA and Orca say: nothing.** Owner |
| p95 frame of 16.7 ms with 100,000 messages | The work for a frame is proved to be the same at any length. **The time: nothing.** Owner |
| Recovery of identity and encrypted attachments | Proved with made-up data, by the `identity` job and the server's import tests |
| Operator benchmark of calls | **Nothing.** [The harness](../../rust/m0e/README.md) runs in CI for 30 seconds a case. Owner |
| Forced TURN | Proved on one machine: `aulora-m0e smoke --path relay`. **On a real network: nothing.** Owner |
| No LiveKit | Proved on the server and in the app |
| Revocation | Proved on the server, against the real LiveKit too, and in the app |
| Capture consent | Proved on the server, in the engine and in the app |
| Replacing 1.x | Proved in parts, with made-up files of 1.x. **The whole way with packages: nothing** |

## M1: the shell

### Frames

| What | State |
| --- | --- |
| A frame does the same work for 1,000 and 100,000 messages of mixed height, while scrolling, resizing, jumping and receiving | Proved: `a_frame_costs_the_same_in_a_conversation_of_any_length`, `a_hundred_thousand_messages_draw_like_a_thousand` |
| Finding and searching don't hold up a frame | Proved: `a_long_conversation_is_searched_beside_the_frames`, `a_key_press_copies_no_messages_again` |
| Many arrivals at once are one frame | Proved: `a_burst_of_messages_is_drawn_in_one_frame` |
| Boards and notes draw only what is in view | Proved: `a_full_board_draws_only_the_cards_in_view`, `a_long_library_draws_only_what_is_in_view` |
| A key in a long text shapes only its paragraph | Proved: `a_key_shapes_only_its_own_paragraph` |
| The 300-second trace: p95 at most 16.7 ms, at most 90 missed frames | **Nothing.** The only trace is from WSLg with software drawing: p95 13.4 ms, but 7,089 of 18,000 missed. It [doesn't count](../../rust/README.md#diagnostic-evidence-only). Owner |
| A key in a note of 100,000 characters with a screen reader on | **Nothing.** `how_long_a_key_takes_in_the_longest_note` prints it, and [nobody has run it](../../rust/BACKLOG.md#desktop-client-slices-6-and-later) |

### Tabs, splits, windows and restoring

| What | State |
| --- | --- |
| Up to four panes, their least sizes, dividers by pointer and by keys | Proved: `every_shape_keeps_order_minimums_and_independent_dividers`, `four_panes_are_made_and_joined_from_the_keyboard` |
| Narrow windows fold tabs and hide panes, and wider ones bring them back | Proved: `compact_panes_stay_reachable_and_return_unchanged`, `narrow_tabs_reach_the_hidden_pane_and_follow_resize` |
| Reordering, merging, splitting and detaching by dragging, and by keys | Proved: `tab_interactions`, `a_drop_in_the_middle_joins_a_pane_in_either_window`, `dragging_between_windows_keeps_what_the_tab_showed` |
| A tab never goes to another account | Proved: `only_current_tabs_of_the_same_server_move` |
| Each server has its own panes, tabs and history, also after a restart | Proved: `restart_restores_servers_and_duplicate_tabs_without_draft_text`, `a_server_keeps_its_tabs_wherever_it_stands` |
| A damaged or too large layout costs only itself | Proved: `windows_restore_together_and_a_damaged_one_costs_only_itself`, `panes_beyond_the_limit_join_the_last_one` |
| Rights are asked again when a place comes back | Proved: `a_restart_follows_each_routes_policy`, `lost_access_leaves_only_what_the_person_wrote` |
| Unsaved work survives closing, moving, quitting and the tray, or somebody is asked | Proved: `unsaved_work_survives_every_way_out`, `work_that_cannot_move_stays_where_it_is_on_every_way_out` |
| The same field after the tray | Proved for conversations and notes: `someone_goes_on_in_the_same_field_after_the_tray` ◦. The field over the list of conversations and other pages: not built |
| Signing out names all that would be lost | Proved: `signing_out_names_a_message_that_is_half_written`, `signing_out_names_a_note_that_no_tab_shows` ◦, `the_question_names_every_place_once` ◦. Each place finds its own in the store: the tests of notes, people, boards, Drive and connections ◦ |
| Windows on several displays, with several scales | By code and by the rules in `window.rs`. Real displays: **nothing.** Owner |

### Accessibility

| What | State |
| --- | --- |
| Every control has an ID, a role and a name | Proved on the shell's screens: `every_control_on_every_screen_has_an_id_a_role_and_a_name`. On the real screens each test checks it on every page that it looks at: `what_can_be_used_has_a_role_and_a_name` ◦ |
| IDs stay the same | Proved: `ids_stay_the_same_when_the_theme_changes` |
| Tab reaches all, in both directions | Proved on the shell's screens: `tab_goes_once_round_every_screen_and_shift_tab_comes_back`. On the real ones by the tests that work "with the keyboard alone", which is at least one for each feature |
| The row that has the keyboard stays while others come and go | Proved: `virtualized_message_focus`, `focus_moves_to_the_composer_when_a_snapshot_drops_the_focused_row` |
| New messages are announced once, older ones never | Proved: `announces_incoming_rows_once_per_batch`, `overlapping_snapshot_keeps_anchor_focus_divider_and_pending_speech` |
| Channels, cards and folders move without dragging | Proved: `a_channel_goes_into_a_category_with_the_keyboard_alone`, `a_card_moves_with_the_keyboard_alone`, `the_menu_of_a_card_does_what_dragging_does` |
| Contrast in both themes: 4.5 for text, 3 for focus, borders and status | Proved on the tokens: `text_contrast`, `focus_contrast`, `control_and_status_contrast` |
| Text from 80% to 250% keeps everything within reach | Proved for the settings, the frame and the server list: `every_text_size_keeps_the_essential_controls_inside_the_window`. The other screens: **nothing** |
| Less motion | Proved: `motion_follows_the_system_and_the_reader` |
| **VoiceOver, NVDA, Narrator, Orca: what they say, and whether they follow** | **Nothing.** [The protocol](../../rust/crates/ui-gpui/fixtures/reader.md) is ready. Owner |

### Languages, direction and input methods

| What | State |
| --- | --- |
| Carets, selections and lines in Hebrew, Arabic and mixed text | Proved: `arrows_follow_the_screen_in_right_to_left_text`, `mixed_text_moves_steadily_across_the_screen`, `mixed_text_has_an_accessible_run_for_each_direction` |
| Emoji and marks stay whole | Proved: `delete_removes_whole_emoji_and_accents`, `an_emoji_drawn_in_parts_is_one_stop` |
| How a message, a card or a name from right to left is drawn outside a field | **Nothing.** The tests cover fields only |
| The interface itself from right to left | Isn't built. It has only English |
| Composing a word in the composer and the palette, whose Enter sends nothing | Proved with GPUI's own events: `marked_text_replacement`, `preedit_precedes_commands`. In Find: **nothing** |
| **Real input methods for Japanese, Chinese and Korean, and dictation** | **Nothing.** Owner |
| Shortcuts on German, French, Dvorak, Czech and Cyrillic keyboards | Shift with a digit is proved: `shifted_digits_follow_the_keyboard_layout`. Keys by their place aren't built, because GPUI 0.3 doesn't pass them on |
| Changing a shortcut | Proved: `a_shortcut_is_changed_with_the_keyboard_alone` ◦, `changes_survive_a_restart_including_a_swap`. [Keys inside editors](../../rust/BACKLOG.md#desktop-shell-m1) can't be changed |

### The system around it

| What | State |
| --- | --- |
| Themes, also with the system's | Proved: `only_the_system_theme_follows_the_system`, `a_field_made_after_a_theme_change_draws_with_it` |
| Tray and closing, with and without a call | Proved: `the_menu_keeps_its_order_in_and_outside_a_call`, `the_icon_follows_the_tray_host_as_it_comes_and_goes` on Linux. An Explorer that restarts, and real desktops: Owner |
| Menu bar and Dock of macOS | The contents are proved: `every_menu_item_names_a_command_that_runs`. That the keys arrive: Owner |
| Links that open the app, and a second start | Proved: `a_second_start_hands_its_link_to_the_first`, `hostile_or_unknown_links_are_refused_by_kind`. That the window comes to the front on Wayland: Owner |
| Logging out of the computer waits for unsaved work | Proved for each system's own part: `an_app_that_does_not_answer_in_time_holds_the_logout`, `the_delegate_answers_for_the_app`, `the_hidden_window_answers_for_the_app`. A real one: Owner |
| Reports keep nothing private | Proved: `neither_the_log_nor_a_report_keeps_anything_private` |

## Offline, and keeping accounts apart

| What | State |
| --- | --- |
| Sending without a connection, in order, once, also after a restart | Proved: `sends_pipeline_in_order_and_reconnect_replays_the_prefix_first`, `unfinished_work_survives_a_restart_and_not_the_loss_of_access` |
| A crash at any step leaves a store that fits together | Proved with a process that is ended: `a_crash_at_any_step_leaves_a_consistent_store` |
| Older messages above don't move what someone reads | Proved: `history_loaded_above_does_not_move_what_is_being_read`, `a_prepended_page_keeps_the_message_being_read_in_place` |
| Nothing readable is on the disk | Proved: `nothing_readable_reaches_the_disk`. A film is an exception: its copy lies in a folder that only this person can open, until it is closed |
| Lost access takes content, search and files away | Proved: `lost_access_leaves_nothing_on_the_device`, `lost_access_takes_the_files_too_and_hands_the_words_back` |
| Stored content ends after the offline lease | Proved: `cached_content_is_unreadable_after_the_offline_lease`, `turning_the_clock_back_expires_the_lease_across_a_restart` |
| Signing out leaves nothing, also if the disk refuses | Proved: `signing_out_revokes_and_removes_everything`, `if_the_disk_refuses_every_write_the_destroyed_key_still_protects_the_data`, `nothing_of_an_account_stays_once_somebody_signs_out` |
| Two accounts on one server share nothing | Proved: `a_store_copied_to_another_account_is_refused`, `each_server_shows_its_own_account` |
| The key stores of macOS and Windows with a real person signed in | **Nothing** beyond what CI's computers have. Owner |

## M3: chat, files, search and notices

| What | State |
| --- | --- |
| Reading, writing, editing, deleting, reacting, pinning and threads with the keyboard | Proved: `messages_are_read_written_and_sent`, `everything_about_a_message_works_with_the_keyboard`, `a_thread_opens_beside_the_channel` |
| Only what somebody sees counts as read | Proved: `only_what_someone_sees_counts_as_read` |
| Files are chosen, sent, shown and saved, and an upload goes on after a restart | Proved: `files_are_chosen_sent_shown_and_saved`, `an_upload_and_its_message_go_on_after_a_restart` |
| A photo doesn't say where it was taken | Proved: `someone_is_asked_before_a_place_can_leave` |
| Sound and films | The controls are proved with a made-up player: `a_film_plays_in_its_row_until_a_call_begins_or_its_message_goes`. **What each system plays, and how smoothly: nothing.** Owner |
| A film that plays while it loads | The order of its parts, what is shown, and a second try once all is here are proved: `a_film_begins_before_all_of_it_is_here` ◦, `a_film_that_only_plays_as_a_whole_begins_once_it_is_here` ◦. Each system reads a short sound in parts ◦, Windows only if CI's computer has Media Foundation. A real film: Owner |
| Search over all that someone may read, also unopened conversations | Proved: `the_search_finds_what_nobody_has_opened`, `a_message_is_found_from_anywhere_and_opens_in_its_place` |
| Conversations, groups, joining, profiles and invites | Proved: `a_channel_can_be_found_and_joined`, `a_group_begins_with_whoever_is_chosen`, `whoever_wrote_a_message_has_a_page`, `an_invite_says_what_it_is_good_for_before_someone_joins` ◦ |
| Moving channels with the mouse | Proved with made-up mouse events: `a_channel_goes_where_somebody_lets_go_of_it` ◦. How it feels: Owner |
| Notices with do not disturb, a click that leads there, and the badge | Proved: `a_mention_is_announced_and_a_click_leads_to_it`, and on Linux against a real D-Bus: `a_notice_is_shown_replaced_clicked_and_taken_away`. What macOS and Windows show: Owner |
| Scheduling and meetings | Proved: `someone_joins_a_meeting_and_agrees_to_what_it_takes`, `a_meeting_gets_a_note_after_reading_who_sees_it` |

## M3: calls

| What | State |
| --- | --- |
| Joining, leaving, ringing and one ring for all devices | Proved: `someone_joins_with_the_keyboard_and_leaves_again`, `a_ringing_call_takes_no_focus_and_goes_when_it_is_declined`, `the_ringtone_ends_when_another_device_answers` |
| **A call between two real computers** | **Nothing.** The engine is proved against the real LiveKit with made-up pictures and sound, by `aulora-m0e smoke`. Owner |
| The operator benchmark: 2 and 8 people for 30 minutes, with and without cameras, direct and through a relay | **Nothing.** `aulora-m0e bench` is ready. It needs the server of M0. Owner |
| Forced TURN | Proved on one machine by `aulora-m0e smoke --path relay`, and that no foreign server is asked. A real network: Owner |
| A server without LiveKit | Proved: `calls_can_be_turned_off_and_need_a_media_server`, `without_livekit_calls_end_after_five_minutes_and_work_again_later`, `a_server_without_calls_says_why`, `no_livekit_means_no_call_and_a_reason` |
| Whoever loses access is out at once and can't come back with an old token | Proved: `whoever_loses_access_is_out_at_once`, and with the real LiveKit: `if_old_tokens_still_work_the_others_move_to_a_new_room` |
| Tokens last at most ten minutes and fit one seat | Proved: `a_token_is_for_one_seat_and_allows_what_its_holder_may_send` |
| Nobody is recorded before they have seen the notice | Proved: `nobody_is_heard_before_the_notice_has_stood`, `the_notice_about_a_transcript_counts_once_it_is_drawn` |
| Letting guests in and putting them out | Proved: `guests_of_a_channel_are_let_in_and_put_out_with_the_keyboard`. With a real guest in a browser: **nothing** |
| The small window on top is independent of the others | Proved: `the_window_on_top_goes_with_the_call_and_never_ends_it`. That it stays on top: Owner |
| Sharing a screen, a window and the system's sound | On Linux proved with X11 in CI. macOS, Windows and Wayland ask the person first, so nothing in CI can answer. Owner |
| Backgrounds of the camera | The engine has tests. What it costs on a real computer: Owner |

## M5: replacing 1.x, packages and updates

| What | State |
| --- | --- |
| Workspaces, looks, sounds and choices of 1.x are taken over | Proved with made-up files: `the_workspaces_are_read_once`, `the_app_looks_as_the_earlier_one_did_until_somebody_changes_that`, `the_choices_of_1x_go_on` |
| Unsent messages come over once, and never leave by themselves | Proved: `unsent_messages_go_into_their_conversation_and_never_by_themselves` |
| Whoever skipped the last 1.x hears what to do, and loses nothing | Proved: `whoever_skipped_the_last_1x_hears_how_to_get_unsent_messages`, `an_older_app_without_files_is_noticed` |
| After somebody deletes their account, what 1.x has of it goes. Signing out changes nothing of that | Proved: `what_1x_has_of_a_deleted_account_goes_and_nothing_of_others` ◦, `it_goes_too_if_the_session_ends_during_the_deletion` ◦, `signing_out_changes_nothing_of_1x` ◦ |
| While 1.x runs nothing goes, the person hears that, and the next start tries again | Proved: `while_1x_runs_nothing_goes_and_somebody_hears_that` ◦, `the_next_start_removes_what_was_still_there` ◦. That it runs is known by what it holds, and on Linux also by its program, proved with stand-ins on Linux and Windows ◦. If nobody can say, the person hears where the rest is: `if_nobody_knows_whether_1x_runs_somebody_hears_where_it_is` ◦. A real 1.x: Owner |
| The store of 1.x goes with its last account, and nothing else does | Proved: `the_store_of_the_earlier_app_goes_with_its_last_account` ◦, `a_name_that_nobody_knows_keeps_everything_in_its_place` ◦, `a_link_in_the_place_of_a_store_or_inside_one_leads_nowhere` ◦. If it has to stay, the person hears where it is: `whoever_shared_the_store_of_1x_hears_where_it_stays` ◦. **The names come from the code of 1.x. A used app has to confirm them.** Owner |
| **1.x installed, then the update, then 2.0, and the way back** | **Nothing.** The steps are proved one by one. It needs the last 1.x and signed packages |
| Only the signed file of the named version is installed, after somebody agrees | Proved: `only_the_signed_file_of_the_named_version_is_good`, `nothing_is_installed_before_somebody_agrees`, and with real programs in [the workflow for packages](../../.github/workflows/rust-release-desktop.yml) |
| No update during a call | Proved: `no_update_restarts_the_app_during_a_call` |
| Signing by Apple and Microsoft, and what each system says about the package | **Nothing.** It needs the owner's keys |
| Administration, bots, webhooks and licences | Proved for each page's main way: `whoever_deploys_a_bot_reads_first_what_is_different` ◦, `half_a_list_of_channels_is_not_proof_that_nothing_is_written`, `whoever_loses_a_right_keeps_only_their_own_words` |
| Licences of all that is in the app can be read there | Proved: `settings_lead_to_every_licence_with_the_keyboard_alone` |

## What only the owner's computers can show

One session on a Mac, a Windows and a Linux computer covers it. Those that end a milestone come first.

1. **Frame time.** [The runbook](../../rust/README.md#reference-hardware-qualification-runbook), on each of the three.
2. **Screen readers.** [The protocol](../../rust/crates/ui-gpui/fixtures/reader.md), with VoiceOver, NVDA and Orca. Then
   on the real screens: read a channel, write, answer in a thread, move a card, change a setting.
3. **Input methods.** Japanese, Chinese and Korean in the composer, Find, a note and a card.
4. **A call between two of them,** then through a relay on another network, then with a guest in a browser. Share a
   screen and a window from each, once with sound.
5. **Films and sounds** from a phone and from a computer: one from an iPhone, one of more than 100 MB, a voice message.
   Move the position while it still loads.
6. **1.x with things in it,** then 2.0 over it. Which files are in its folders afterwards?
7. **The frame of the app:** the tray, the menu bar and the Dock, two displays, logging out with unsaved work, a link from
   a browser, a click on a notice, and a tab let go on the other display.
8. **The mouse:** move a channel into another category, a card onto a column, a tab into another window. Open the menu of
   each with the right button.
9. **A real GitHub App and Google account:** a link to a pull request in a message, and a comment that is refused.

## Still open without a computer

| What | Who |
| --- | --- |
| The same field after the tray on boards, in Drive, GitHub and the calendar | The worker of each. [It is in the backlog](../../rust/BACKLOG.md#desktop-shell-m1) |
| Right to left outside of fields, and text at 250% on every real screen | Desktop worker, after 2.0 unless the session shows that it is broken |
| Composing a word in Find | Desktop worker |
| Replacing 1.x from beginning to end with real packages | Whoever builds the packages, once the last 1.x is out |
