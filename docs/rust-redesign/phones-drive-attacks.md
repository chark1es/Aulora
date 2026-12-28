# Drive on the phones: read as an attacker

Preparation for the security review of 2.0, on 28 December 2026. One person read what the iPhone and the Android app do with
files of a workspace: [the screens](../../rust/crates/screens/src/drive/mod.rs), [the copies on the
disk](../../rust/crates/screens/src/copies.rs), and the parts of both apps that draw, save and hand out files. What the
server does with Google Drive has [a document of its own](drive-attacks.md).

**Nothing was tried on a phone.** "Holds" means: the code says so. "By reading" means that no test shows it. ◦ marks a test
that is written and hasn't run yet. Numbers for memory are estimates from the sizes of the types, not measured.

## Who attacks

- **A stranger's file.** Anyone who may put a file where somebody else opens it.
- **Whoever has the phone later**, after somebody signed out or lost access.
- **Another app** on the same phone.

An iPhone opens the page that was open last. **So a file that ended the app did so again at every start.** That is closed
now, see below, but it is why the first part matters more here than on a computer.

## Found and fixed

| What | Who could use it | Now |
| --- | --- | --- |
| **Every line of a text became a row at once**, though 400 are shown. A text of 10 MB with nothing but short lines needed at least half a gigabyte | A stranger's file, also without meaning to: a long log | Only what is shown is made, and one more. `reading`, `a_file_with_many_lines_makes_no_more_pieces_than_are_shown` ◦ |
| **A long file was read again from the start with each of its up to 64 parts**, on the main thread | The same | It is read when twice as much is there, and at the end: 7 times and not 64. `a_long_file_is_read_a_few_times_and_not_with_every_part` ◦ |
| **A paragraph of a Word file, a slide or a cell had no limit.** One of many megabytes went into one label | The same | Paragraphs are split and keep their looks. A cell by itself shows 10,000 characters and says that there is more. `a_long_paragraph_keeps_its_looks_in_every_part`, `a_cell_without_an_end_is_cut_also_by_itself` ◦ |
| **All styles of a Word file were copied again for each of its tables** | A file with thousands of both | Once for the document. By reading |
| **Markdown of any length went through the reader for notes** | A stranger's file | Longer than a note may be, it is shown as it is written. By reading |
| **Android had no limit for the pixels of a picture.** The iPhone had one | A small file that says it is huge. Pictures in messages too | More than 256 million aren't drawn. The largest cameras of phones have 200 million. By reading |
| **A small table could need much memory.** Each row was filled up to its last cell, so 20,000 cells far to the right needed more than 400 MB for each sheet | A stranger's file. The desktop too | Only cells that are filled are kept, and a phone looks for rows only among those. It offers the first 200 columns, and says so. `look`, `only_rows_that_show_something_are_filled`, and `reading`, `a_sheet_with_one_cell_far_away_is_one_row_and_few_columns` ◦ |
| **A file that was kept for reading offline stayed for a while after access had ended.** Such files were checked one after another, at most every ten minutes | Whoever had access before, with a connection for a moment | At each new connection, one question names all of them, and those that the server leaves out go. If nobody answers, the next connection asks again. By reading, `Keeps::online`. **A phone without any connection goes on reading.** Nobody can take that back |
| **Somebody who was removed or banned while the phone was offline kept files, notes and boards on it**, sealed and out of reach, but there. Only the messages went: the rest waited for the end of a stream that nobody followed any more | Whoever has the phone later, with its keys | The first answer that says so clears everything of the workspace. A private channel that somebody lost goes with the first list, with its messages and files. `tests/chat/drive`, `whoever_was_removed_while_offline_keeps_nothing` and `a_private_channel_that_was_lost_while_offline_goes_with_all_that_was_in_it` ◦ |
| **A photo of Drive told another app where it was taken, and nobody had said so.** Drive keeps files as they are, and asked only before others in Aulora could read them | Whoever gets the photo from the other app | The phone looks at a loaded picture before it saves it or opens the sheet. If it has a place, somebody chooses: without the place, as it is, or not at all. The file in Drive stays as it is. `chores`, `a_picture_leaves_with_its_place_only_after_someone_said_so` ◦. Pictures inside of documents aren't looked at |
| **A file that ended the app did it at every start.** An iPhone opens the page that was open last, so whoever got such a file was locked out. Any page could do that, not only a file | Anyone in a shared channel | A note lies on the disk while the last page is opened again. If the next start finds it, the lists are opened, with a line that says why. Android always begins with the lists. `a_page_that_ended_the_app_is_not_opened_again` ◦, and `testServerGivesUp` on a simulator ◦ |
| **A picked file could stay on the phone after signing out**, if it was still being copied then. It went at the next start | Whoever has the phone later. Files for messages too | The copy goes as soon as it is done. `chores`, `a_copy_that_is_done_after_signing_out_goes_too` ◦ |

## Open

| What | Who could use it | What to do |
| --- | --- | --- |
| **The picture in the app switcher** shows what was open, also after access has ended meanwhile, until the app is opened again. That is so for messages too | Whoever holds the phone unlocked | Decided on 28 December 2026: a setting of the phone, "Hide Aulora in the app switcher" under "Account", which is off at first. Whoever turns it on shows nothing there |
| **Another app sees the name of the account's folder** in the path of a file that somebody shares on an iPhone. It is the same each time, and has no address or name in it | An app that gets two files can tell that they are from one account. If it already knows a server's address and somebody's ID there, it can confirm that this is their phone. It can't find out either of them | Use a folder with a name by chance. Small |

## A file from a stranger is shown

| Tried | Result | Shown by |
| --- | --- | --- |
| A name with a path, control characters, or letters that turn the direction, so that another ending is seen | Holds: every name goes through `clean`, on the screen and when it is saved | `client-files`, tests of `words`. That each place uses it: by reading |
| A link in a Markdown file | Holds: a tap on it does nothing, and only `http` and `https` count as links at all, also for a screen reader | By reading |
| Something that runs, such as a macro or a script | Holds: a phone draws words, cells and pictures. There is no web view | By reading |
| A page of a PDF | Holds: the server draws it, and the phone gets a picture of at most 16 MiB | By reading |
| A picture that is larger than it says | Holds: both systems read the size first, and draw it no larger than 4096 on the iPhone and 2048 on Android | By reading |
| Something that the server says for another version or another part | Holds: refused as odd | `client-files`, tests of `view` |

## After signing out, or when access has ended

| Tried | Result | Shown by |
| --- | --- | --- |
| Find a list, a text or a name of a file after signing out | Holds for whoever signs out on the phone. After a sign-out from elsewhere the sealed store stays, see `ios-client.md`: the sealed store goes as a whole, and so do the copies, what was loaded, and the pictures in memory | `chores` and `copies`, tests with `Clear`. Pictures: `nothing_stays_of_an_account_that_is_gone` |
| End the app while somebody signs out | Holds: the next start deletes everything of accounts without a store | `copies`, in the tests of `keep_owners` |
| Go on looking at a file whose access has ended | Holds: its screens close or say so, and its content goes from the store and from memory | `drive`, and `tests/chat/drive` |
| The same after leaving the workspace | Holds: lists, files, kept ones and what was on its way all go | By reading, `all_gone` in `drive.rs` |
| Read the names of channels and people on the disk | Holds: a phone keeps them since 28 December 2026, so that its messages and files can be reached without a connection. They are sealed in the account's store, and go when somebody signs out or the server says that they left | `tests/chat/lists`, `a_start_without_a_connection_shows_what_the_phone_knows` ◦ |
| Read names of files in what the app writes unsealed | Holds: the saved place has only IDs, and what somebody types is sealed | By reading, `Pane::lasts` |
| Find names or content in a log | Holds: these parts write none | By reading |
| Learn from a photo where it was taken, because the phone reads it slowly or not to its end | Holds: until all of it is there and was looked at, nothing leaves. If nobody can say what is in it, somebody is asked | `chores`, `a_photo_that_comes_slowly_never_goes_with_its_place_unasked` ◦, `tests/chat/drive` ◦ and `tests/chat/files` ◦ |
| The same from a photo in one's own files of Drive | It is kept there as it is. Nobody is asked before somebody else may read it: by moving, sharing or saving it | `tests/chat/drive` |
| A copy that somebody saved | Stays. It is theirs, in Downloads, Photos or another app | |

## What other apps get

| Tried | Result | Shown by |
| --- | --- | --- |
| Get more than the one file that somebody shares on an iPhone | Holds: iOS opens only that file for the other app. It goes when the sheet is done, or at the next start | By reading |
| Read a file while Android saves it | Holds: it is pending until it is whole, and half a file is deleted | By reading |
| Read what was saved on Android | A picture in Downloads can be seen by apps that may see photos. That is how Android does it | |
| Hand Aulora an address of its own files, so that it sends them away | Holds: only addresses of other apps are read | By reading, `is_foreign` |
| Do the same through the clipboard, a keyboard or a drop | Holds: these files go the same way, and only after somebody pastes, taps or drops | By reading, `pasted` |
| Open the app's `FileProvider` | Holds: it isn't exported, and knows only the folder for photos that are being taken | By reading, the manifest |
| Get files through a backup | Holds: Android makes none of this app, and on the iPhone the folders are left out | By reading |
