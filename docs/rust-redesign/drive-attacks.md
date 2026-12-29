# Google Drive: read as an attacker

Preparation for the security review of 2.0, on 28 December 2026. One person read the server's part of Drive: the commands in
[`backend/src/files`](../../rust/backend/src/files/drive.rs), [connecting](../../rust/backend/src/connections/visit.rs),
[the sync engine](../../rust/files/sync/README.md) and [the adapter for Google](../../rust/files/sync/google/README.md).

**Nothing was tried against a real server or against Google.** "Holds" means: the code says so, and the test named beside it
covers it. "By reading" means that no test shows it.

**Every test named here that was there at `a9d7eaae2` has passed**, on 28 December 2026: those of `rust/files` in the run
[52350940560](https://github.com/chark1es/Aulora/actions/runs/52350940560), all others in `quick` of
[52350940477](https://github.com/chark1es/Aulora/actions/runs/52350940477). Those that came later aren't in these runs.

## Who attacks

- **A member without rights** to a file, who knows or guesses IDs.
- **A reader or an editor** of a linked file, who wants more than that.
- **Somebody outside** who can write to the linked file in Google Drive.
- **Google**, or whoever answers in its place, with answers that lie or never end.

## Found and fixed

| What | Who could use it | Now |
| --- | --- | --- |
| **One person's limit at Google held everybody up.** While a request waited for the end of the limit, up to 16 seconds, it kept one of the 64 places that all people share. Eight people at their limit took all of them | A member with a busy Drive, also without meaning to | A request takes a shared place only once its own wait is over. `quota`, `whoever_waits_for_their_limit_takes_no_place_from_others` |
| **A history without an end.** Before linking, the server read page after page of Drive's list of versions, with no limit | Google's answers | 100 pages of up to 1,000 versions, then it says no. `link`, `a_history_without_an_end_is_not_read_for_ever` |
| **Saves that waited in the queue for ten minutes were given up**, and the link stood until somebody pressed "Try again" | A member who links hundreds of files, and a server that is off for ten minutes | The time in the queue doesn't count. The link and the overview say since when it waits. `link`, `a_push_that_waited_for_its_turn_says_so_and_is_sent` |
| **One person's files could fill the queue.** The jobs of all links were taken by their time alone | A member who links hundreds of files made the saves of others wait | Jobs are taken in turn by the holder of the Google account. `cases_workers`, `whoever_has_one_save_goes_between_those_of_another` |
| **An editor could let a link follow a file that was moved** to a shared drive, where other people may read it. For new readers in Aulora only the holder of the Google account can agree | An editor, together with whoever moved the file | Only the holder can, as decided on 28 December 2026. Nobody can tell whether the readers stayed the same, because Aulora doesn't record them. An editor sees why the link stands and whom to ask. `cases_sharing`, `a_moved_file_is_followed_only_when_asked` |
| **One broken version ended a link for good.** Somebody saves an empty file, one above 100 MiB or a Google document in its place in Drive. Aulora takes none of that and stops. "Go on" then did nothing, also after the file was put right | Whoever can write to the file in Drive | "Go on" looks at it again, and stops again only if it is still wrong. The same after Drive went back to an older version. `link`, `what_is_no_document_stays_in_drive_until_it_is_put_right`, `a_head_that_went_back_waits_until_there_is_a_new_one`, `a_google_document_in_its_place_can_be_put_right` |
| **A channel's file could go to Drive without who manages the workspace.** The holder of the account moved the file out of the channel, agreed to its new readers, and moved it back at the same moment. The server read the place first and compared the readers later | The holder of the account who owns the file | Who agrees is asked in the transaction that compares the readers, and the file stays where it is until that is over. The same when a file is linked, and when a link ends. `files/tests/drive`, `nobody_agrees_for_a_channel_by_moving_the_file_meanwhile`, and `files/tests/picked`, `a_right_that_ends_during_the_download_ends_the_link_too` |
| **The conflicted copy linked a channel's file without who manages the workspace.** Somebody links a file of their own, makes a conflict, and moves the file into a channel while the copy is on its way to Drive. The link stopped, but the copy became a link with the channel for its readers, and got every later version | A member who links a file and can move it into a channel | The readers are compared before each step of the copy, and in the transaction that makes it a link. It takes over the readers that were agreed to for the original. The holder is told of a copy that Drive has by then. `access`, `a_copy_is_no_way_round_the_approval` |
| **Nobody told the holder that the conflicted copy stays shared** when somebody else ended the link. Whoever lost the original could keep the copy | Whoever could see the copy | The notice says so, and that they can delete it in Drive or change who sees it. `cases_end`, `the_holder_hears_of_a_copy_that_stays_shared` |
| **A file whose name in Drive has a line break, or more than 255 bytes, couldn't be linked** | Nobody. It was a nuisance | Aulora's file gets a name that fits, as a copy does. Drive's stays. `link`, `a_name_that_only_drive_takes_is_made_to_fit` |
| **Files kept for reading offline stayed after access had ended.** The app looked at most every ten minutes, one file after another | Whoever lost access, connected for a moment and went offline | One question names all kept files at each new connection, and what the server doesn't name is forgotten. Without a proper answer everything stays. `crates/drive`, `a_moment_of_connection_is_enough_to_forget_files_that_nobody_may_read_any_more` and `an_answer_for_another_account_takes_no_kept_file_away`; `files/tests`, `a_device_learns_with_one_question_what_it_has_to_forget` |
| **An error that said too much.** `Link` answered differently if a file that you can't read was linked to the Drive file that you name. You need both IDs for that | A member without rights | Both answers are the same. `picked`, `only_whoever_picked_a_file_hears_of_it_and_for_a_day` |

Three more faults were no attack, and are fixed too: a decision between two versions counted for one that nobody had seen, a
send that failed was recorded as answered, and text that nobody had saved was erased without a word if the server said that
the file was gone before the device had read that text back (`what_nobody_has_saved_is_offered_before_a_file_is_forgotten`).

## Open

| What | Who could use it | What to do |
| --- | --- | --- |
| **A send that the server's end cut off at its last bytes**, with the server off for more than ten minutes after that, can still wait for somebody to look at it | Nobody. It needs an accident | [The gate](drive-sync-gate.md) wants it so (R6): nobody can prove any more what arrived |
| **New readers in Drive itself aren't noticed.** Who moves a file between folders of My Drive, or shares it there, can give it to others, and Aulora goes on sending to it | Whoever may share the file in Drive | Nothing: they can pass it on in any case, and it is their right in Drive. [The terms](../../rust/files/sync/src/disclosure.rs) say so before somebody links a file |
| **No limit to the links of one person.** Only 30 requests a minute are allowed. That costs storage and requests to Google, and nobody else's time any more | A member | A number for each person. Not needed for a small workspace |

## Links and files of others

| Tried | Result | Shown by |
| --- | --- | --- |
| Look at a link by its ID, without reading the file | Holds: the same answer as for a link that doesn't exist | `access`, `an_outsider_learns_nothing_of_a_link` |
| Try again, go on, review, give up a version or hand one in, as a reader | Holds: only editors | `cases_review`, `a_viewer_reviews_nothing`, and `access`, `a_reader_sets_no_link_going`. All of them ask `editable` |
| Agree to new readers without being the holder of the Google account | Holds. In a channel it also takes who manages the workspace | `files/tests/drive`, `new_people_in_a_channel_wait_for_whose_account_it_is` |
| Agree to a list of readers that has changed since | Holds: it compares the list under a lock | `access`, `a_changed_audience_waits_for_review` |
| End the link of somebody else | Holds: only who linked the file, whose Google account it uses, or who manages the file, and only if they can read it | `cases_end`, `only_some_may_end_it`, and `files/tests/drive`, `a_link_ends_for_good_after_a_look_at_what_is_open` |
| End a link while something is on its way, so that somebody's change is lost | Holds: each side keeps what it has. Who ends it is shown what is open, and the server refuses if more has come since | `cases_end`, `what_came_meanwhile_is_shown_before_it_ends`, `a_conflict_ends_with_both_versions_in_aulora` |
| Have Aulora go on using the account for a link that has ended | Holds: Google is asked nothing more for it, also not for an upload in the air | `cases_end`, `nothing_goes_between_them_after_the_end`, `an_upload_in_the_air_is_named_and_not_asked_after` |
| Bring back a link that has ended | Holds: no button does, nor picking the file again, and the database refuses | `cases_end`, `nothing_brings_an_ended_link_back` |
| Link into a channel without managing the workspace | Holds | `files/tests/drive`, in `linked` |
| Take the ID of somebody else's file for a new link | Holds: refused like any other | `files/tests/picked`, `a_link_never_takes_the_place_of_somebody_else_s_file` |
| Link again what is linked, to get another pair of rights | Holds: it takes reading the file here and the Drive file there, and changes neither the writer nor the rights | `link`, `two_grants_of_one_pair_share_one_authority` |
| Hand in other bytes for a lost version | Holds: size and checksum have to fit. Two files with one MD5 can be made, and an editor could hand in one of them. They could save it as a new version just as well | `cases_review`, `supplied_bytes_go_where_the_capture_would_have` |
| Lose access while a pull or a push is on its way | Holds: it is asked again under the lock, before anything is stored or sent | `cases_control`, `a6_a_new_reader_stops_an_import_in_hand`, and `access` |
| Hear by a notice of a file that one can't read | Holds, when it is written, sent and read | `cases_notices`, `g_an_author_without_access_is_told_nothing` |
| Open, view or copy a Google document in somebody else's list, or refresh a copy of it | Holds: every question names the caller as its owner | `files/tests/native`, `a_list_of_google_documents_is_its_owner_s_alone` and `a_copy_is_a_file_that_google_can_write_again` |
| Learn whose Google document a copy was made of | Holds: other readers get only the times | `files/tests/native`, `a_copy_is_a_file_that_google_can_write_again` |

## Connections, tokens and picks

| Tried | Result | Shown by |
| --- | --- | --- |
| Use somebody else's connection | Holds | `connections/tests`, `the_files_package_knows_whose_connection_to_drive_it_is`, and `link`, `another_members_grant_cannot_be_borrowed` |
| Send somebody the address of one's own visit to Google, so that their account lands in one's own | Holds: the answer needs the same browser, and then the same session | `connections/grants`, `the_way_back_works_once_and_only_in_the_same_browser` |
| Come back with another Google account | Holds, and what it brought is given back | `connections/grants`, `another_account_can_not_take_over_a_connection` |
| Write IDs of files into the address by oneself | Holds as far as Google does: the app may only open what this person has picked. **To be seen with real accounts**, step 2 of [the list](google-account-checks.md) | `visit`, `only_drive_brings_files_and_only_real_ids_count` |
| Leave the path of a request with an odd ID, such as `../x?y` | Holds: each ID is one part of the path | `http`, `an_id_stays_one_segment` |
| Use a pick after a day, after a disconnect, or that of somebody else | Holds | `picked`, `only_whoever_picked_a_file_hears_of_it_and_for_a_day` |
| Find a token, an address of an upload or a name in a log, an error or the trace | Holds | `google/tests/api`, `nothing_secret_is_ever_written_down` |
| Go on with a file after a disconnect without picking it | Holds | `cases_connect`, `consent_alone_brings_back_no_file` |

## Answers of Google that lie

| Tried | Result | Shown by |
| --- | --- | --- |
| Send the token or a file's bytes to another address, by a redirect or by the address of an upload | Holds: no redirect is followed, and an upload goes only to Google's own origin | `google/tests/api`, `a_token_goes_to_no_other_origin` |
| Say a small size and send more | Holds: it stops at the size that was said, which can't be above the limit of 100 MiB. Other answers end at 16 MiB | `google/tests/api`, `an_answer_of_any_length_is_not_read_to_its_end` |
| Bytes that don't fit the checksum, or a file that keeps changing | Holds: nothing is stored | `link`, `a_torn_download_is_never_imported`, `a_head_that_never_holds_still_pauses_the_pull` |
| Leave a field out, or answer with half a body | Holds: such an answer counts as unreadable, and nothing is guessed | `wire`, `google/tests/api`, `a_completion_that_lacks_a_field_names_nothing` |
| Answer never, or slowly | Holds: each request has a deadline that closes the connection | `google/tests/api`, `a_deadline_closes_the_connection` |
| Ask for an endless pause | Holds: at most 16 seconds and a bit. A request that would have to wait past its own deadline isn't sent | `quota`, `a_limit_pauses_that_user_alone` |
| Leave out somebody who can see the original, or name them oddly | Holds: what can't be read shares the copy with nobody, and two people without an address are two people | `wire`, `a_permission_that_cannot_be_read_hides_nobody`, and `cases_sharing`, `a_reader_without_an_address_withholds_the_copy`, and `cases_sharing`, `an_original_that_cannot_be_read_restricts_the_copy` |
| Lists of changes and of permissions without an end | Holds: both end with the ten minutes of their job | `cases_changes`, `a_list_of_changes_without_an_end_ends_with_its_job`, and `cases_sharing`, `a_list_of_people_without_an_end_shows_the_copy_to_nobody` |

## Huge, empty and wrong files

| Tried | Result | Shown by |
| --- | --- | --- |
| More than 100 MiB in Drive | Holds: refused by the size that Drive says, before a byte is fetched | `link`, `what_is_too_large_is_refused_before_its_bytes_come` |
| Fill the server's storage by saving in Drive again and again | Holds: a full server takes no more, and the link waits | `files/tests/drive`, `a_full_server_waits_with_what_comes_from_drive` |
| Many large files at once | Holds: only so many are in memory for each person, and in all | `files/tests/picked`, `a_link_waits_for_room_before_it_fetches_the_file`, and `files/tests`, `one_person_has_only_some_of_the_places` |
| An empty file, or one that isn't what its name says | Holds: the log looks at the bytes of each version, and the link stops and says why. It goes on once the file is right again | `link`, `what_is_no_document_stays_in_drive_until_it_is_put_right` |
| Use up the 200 places for old versions in Drive, by saving there again and again | Aulora takes up to 120 for that, keeps 60 for versions that its own saves replace, and stops at 180. It says so. Whoever can write to the file can still use them up in Drive | `cases_pins`, `the_last_places_are_for_what_aulora_displaces` |

## What times can tell

A request for a link that doesn't exist takes one question to the database, and one for a link of somebody else takes some
more. So a member who measures could learn that an ID exists. **There is nothing to try out, though:** a link's ID has 128
random bits, one that the server makes for a file has 80, and nobody is given the ID of a file that they can't read.
