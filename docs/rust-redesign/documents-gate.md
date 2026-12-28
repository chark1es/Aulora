# M4: what the documents have to prove

Written 28 December 2026 from [the architecture](architecture.md#documents-inside-aulora): D4, D12 and D15 to D17, the
table of formats, the [fidelity workstream](architecture.md#office-and-pdf-fidelity-workstream) and the evidence that
[M0d, M0f and M0g](architecture.md#reproducible-evidence) ask for. M4 stops "on missing D4 edits, failed fidelity, unsafe
conflicts or grant leakage".

**How to read it.** "Proved" names the test that fails without it. "By code" means that somebody read it and no test
would notice a mistake. "Nothing" means that. "Missing" means that the plan asks for it and nobody can do it yet.
Everything with Google runs against a stand-in that this project wrote: **no test has ever spoken to Google.**

Where the tests are:

| Short name | Place |
| --- | --- |
| `engines` | `rust/files/documents`, `rust/files/pdf`, `rust/files/plain`: the Rust that reads and changes files |
| `oracle` | The scripts beside them. They share no code with the engines, and use LibreOffice, PDFium and qpdf |
| `server` | `rust/backend/src/files` and `rust/backend/tests/files_editors`, with Postgres |
| `rules` | `rust/crates/client-edit`, `client-files` and `drive`: what the apps decide without a window |
| `window` | `rust/apps/desktop/src/drive_tests.rs`: the desktop app in a whole window, where the test plays the server |

**State.** Tests marked ◦ aren't on `main` yet and haven't passed anywhere so far.

## What every document has

| What | State |
| --- | --- |
| A tab says whether the file can be changed, and why not | Proved: `server`, `each_kind_of_file_is_what_it_says` |
| A save makes a new version, and the one before stays readable | Proved for Word, Excel, PowerPoint, PDF, Markdown and CSV: `server`, `every_kind_of_file_is_made_shown_and_changed` |
| A save whose answer was lost counts once | Proved: the same, and `a_save_counts_once_however_often_it_comes` |
| Two people at once lose nothing: what can be joined is joined | Proved: `server`, `two_people_at_once_keep_what_both_typed`; `engines` of the server, `an_old_edit_follows_its_paragraph_or_is_moved`, `an_old_edit_of_a_cell_stays_out_of_a_sheet_that_shifted`, `an_old_edit_follows_its_slide`, `text_and_tables_keep_what_others_wrote` |
| A stale save that can't be joined becomes a version beside the other, and waits for a decision | Proved: `server`, `a_stale_save_waits_beside_the_file_for_a_decision`, `a_save_during_an_edit_leaves_both`; `rules`, `a_conflict_is_decided_for_what_was_seen` |
| Nothing is removed that the person hasn't seen | Proved: `server`, `an_old_edit_removes_nothing_that_was_changed_since` ◦ |
| What is typed survives the end of the app and a full disk, and leaves once | Proved: `rules`, `what_is_typed_is_saved_after_a_pause_and_once_only`, `nothing_leaves_before_the_device_has_it` ◦, `a_disk_that_is_full_is_seen_and_nothing_is_lost` ◦ |
| Lost access ends the view, the edit and every address | Proved: `server`, `access_lost_in_the_middle_ends_the_edit_and_the_view`, `lost_access_ends_the_stream_the_address_and_the_save` |
| A word that an input method composes isn't taken before it is finished | By code: a line takes Enter only if nothing is being composed. The field itself is proved in `ui-gpui` |
| Never an outside editor, a viewer link of Drive or a silent conversion | By code: nothing in Drive's screens opens an address outside. A copy in another format is always a button that says so |
| Everything can be done with the keyboard alone | Proved for a line, a cell, a slide, a shape, a picture and a mark in a PDF: `window`. Not for deciding between two versions |
| Screen readers with documents | **Nothing.** Owner evidence |

## Google Docs, Sheets and Slides

| What the plan asks | State |
| --- | --- |
| **Docs:** paragraphs, headings, lists, tables and styles, in the right tab | Proved: `server`, `a_google_doc_reads_like_a_word_file`, `every_step_lands_where_it_was_meant`; `rules`, `an_edit_goes_into_the_tab_that_somebody_had_on_screen` ◦ |
| Places counted as Google counts them (UTF-16), over emojis and tables | Proved by hundreds of random steps on a document that is kept in another way: `every_step_lands_where_it_was_meant`, `every_step_on_a_slide_lands_where_it_was_meant` |
| Tabs are added, renamed and removed | Proved on the server: `tabs_are_added_renamed_and_removed`. **Missing in the app** ([backlog](../../rust/BACKLOG.md#files-section-of-the-native-apps)) |
| Others who write at the same time lose nothing, and an old base is read again | Proved: `others_who_write_at_the_same_time_lose_nothing` |
| What somebody has just written isn't removed unseen | Proved: `nothing_that_somebody_has_just_written_is_removed_unseen` ◦ |
| **Sheets:** values, formulas, formats, rows, columns and sheets, in one step | Proved: `cells_formats_and_sheets_are_changed_in_one_step`, `every_step_names_places_as_the_one_before_left_them` |
| What looks like a formula or a date and is text stays text | Proved: the same test writes `=1+1` as a text |
| Only the cells in view are read and drawn, to the real end in both directions | Proved: `window`, `a_large_sheet_is_changed_at_its_far_end` ◦, `cells_of_a_google_sheet_come_once_somebody_is_there` ◦ |
| A cell that others changed isn't overwritten unseen | Proved: `what_others_wrote_in_a_sheet_is_never_overwritten_unseen`. Within the same second one of two is lost, and the screen says so |
| Nothing is written over by itself after a time without a connection | Proved: `rules`, `what_google_never_answered_and_what_others_wrote_waits_over_a_restart` ◦ |
| **Slides:** add, order, text, move, resize and style by the shape's own name | Proved on the server: `slides_are_added_copied_moved_and_removed`, `every_step_on_a_slide_lands_where_it_was_meant`. In the app: `window`, `a_shape_is_moved_resized_and_painted_with_the_keyboard_alone` ◦, `a_shape_is_pulled_with_the_pointer` ◦, with a PowerPoint file. For a Google one by code, since both use the same screen |
| Masters and animations stay as they were | By code: no request names them |
| A lost answer never writes twice | Proved for all three: `an_edit_is_made_once_also_when_google_s_answer_is_lost`, `rows_are_added_once_…`, `a_slide_is_edited_once_…` |
| A copy as an Office file or a PDF, and why there is none above 10 MB | The copy is proved: `a_copy_is_a_file_that_google_can_write_again`. The words for 10 MB by code |
| Ten competing edits for each kind, with real Google | **Nothing.** Owner evidence (M0f) |

## Office files

| What the plan asks | State |
| --- | --- |
| **Word:** paragraphs, styles and tables | Proved: `engines`, `tests/word.rs` and `tests/structure.rs`; in the app `window`, `slides_and_paragraphs_are_added_with_the_keyboard_alone` for slides, and `rules`, `a_paragraph_knows_the_row_and_the_column_that_it_stands_in` for Word |
| **Excel:** sheets, cells, formulas and formats | Proved: `engines`, `tests/cells.rs`, `tests/form.rs` and `tests/formulas.rs`; `window`, `a_large_sheet_is_changed_at_its_far_end` ◦ |
| **PowerPoint:** order, text and geometry | Proved: `engines`, `tests/deck.rs`; `window` as for Slides |
| Everything that isn't touched stays byte for byte, and only the parts change that have to | Proved: `engines`, `untouched_entries_keep_every_byte_and_attribute`; `oracle`, `compare.py` on every edit |
| A result that no longer holds is dropped, and none is kept that is stale | Proved: `random_cell_edits_drop_exactly_the_dependents_and_reverse`; `oracle`, LibreOffice works every edit out again |
| Lists on other sheets, small charts and newer rules follow a renamed or shifted sheet | Proved: `what_stands_beside_the_cells_of_another_sheet_goes_along` ◦ |
| An unsafe edit is refused with a reason | Proved: signed, protected, tracked, locked, merged, and markup that reads two ways |
| What the app offers less than the engine can | **Missing in the app:** bold and the like for a part of a line, sizes, colours, fonts and number formats, widths and heights, and merging cells |
| Undo | **Missing** for Word, Excel, PowerPoint and CSV. The engine can take steps back, but the app has no button. A version before can be made current again |
| **Opened in Word, Excel and PowerPoint without a repair** | **Nothing.** Owner evidence. LibreOffice is the only program that has opened an edited file |

## The fidelity corpus

| What the plan asks | State |
| --- | --- |
| Whole files with headers, nested tables, comments, pictures; several sheets, names, charts, merged cells; masters, notes, media and transitions | Proved: `engines`, `tests/acceptance.rs`, and `oracle`, `pages.sh`: LibreOffice prints each before and after, and every page that the edit wasn't about is the same to the pixel |
| No edit returns the same bytes | Proved: `an_edit_that_changes_nothing_returns_the_original_bytes` |
| Ten saves of `Ridgeline-Budget.xlsx`, one head each and no version beside it | Proved: `ten_saves_of_the_budget_each_make_one_new_head`, and `oracle` reads 60 in all ten in LibreOffice. In Excel: **nothing** |
| One paragraph changes only `document.xml`, one title only `slide1.xml` | Proved: `one_paragraph_changes_only_the_document_part`, `one_title_changes_only_the_first_slide` |
| A highlight in a PDF, with page boxes, text, page count and the untouched source | Proved: `one_highlight_makes_one_new_head_and_leaves_the_source`; `oracle`, PDFium and qpdf |
| Turned, scanned and mixed-size PDFs | Proved: `rotated_scanned_and_mixed_pages`, `annotations_in_each_place` |
| Real files of strangers | By hand, once: [501 of 596 public Office files](../../rust/files/README.md#editing-a-corpus) took an edit, 55 had nothing to edit and 40 were refused, each with a reason. **No run repeats it** |

## PDF

| What the plan asks | State |
| --- | --- |
| Pages in tiles, with PDFium of a pinned version | Proved: `rust/pdf-pages`, `a_page_and_its_tiles_show_the_same`. It uses a small binding of its own [instead of `pdfium-render`](../../rust/pdf-pages/README.md) |
| Selecting and finding text | Proved: `rust/crates/pdf-view`, `a_selection_goes_over_pages_in_both_directions`, `words_are_found_over_lines_and_in_any_case` |
| Highlight, drawing and comment, with the keyboard | Proved: `window`, `a_pdf_is_marked_with_the_keyboard_alone`. Drawing needs a pointer |
| A saved mark is taken off again | Proved: `engines`, `a_mark_in_the_file_is_taken_off_and_the_rest_stays` ◦ |
| Export with the marks | Saving the file keeps them as real annotations, which PDFium and qpdf read. A copy with the marks **drawn into the page is missing in the app**; the engine can make one (`flattening_draws_what_shows_and_leaves_the_rest`) |
| No change of a signed file | Proved: `a_signature_is_found_wherever_it_stands`, `a_permissions_entry_is_a_signature` |
| **Printing**, and the marks in Acrobat, Preview and browsers | **Nothing.** Owner evidence |
| Damaged files end at most the process that reads them | Proved: `whatever_a_file_does_the_app_goes_on`; 300 seconds of damaged files passed on 28 December, and [two hours](../../rust/pdf-pages/README.md#in-depth-once-a-week) are under way |

## Pictures

| What the plan asks | State |
| --- | --- |
| PNG, JPEG and WebP at a bounded size | Proved: `a_picture_too_large_is_refused_before_it_is_decoded`, `damaged_pictures_do_not_panic` |
| Turn, cut, and save as a version | Proved: `a_turned_and_cropped_picture_is_saved_in_its_own_format`; `window`, `a_picture_is_turned_and_nothing_is_lost_if_somebody_was_faster` |
| **Zoom** | **Missing.** A picture is fitted into its tab |

## Text, Markdown, CSV and code

| What the plan asks | State |
| --- | --- |
| UTF-8 with its line ends | Proved: `engines`, `an_opened_file_is_saved_as_it_was`, `a_new_line_takes_the_form_of_those_around_it`. In the app: `a_text_from_windows_is_typed_into_and_keeps_its_line_ends` ◦. Until 28 December letters behind a new line got into the wrong place there |
| Undo | By code for text: the field has it. Missing for the cells of a CSV file |
| Search | Proved: `window`, `words_are_found_in_a_text_and_can_be_typed_over` ◦, `words_are_found_in_the_cells_of_a_table` ◦ |
| A grid for CSV | Proved: `engines`, `tests/csv.rs`; `rules`, `a_table_of_text_stays_text` |
| Nothing in a file is ever run | By code: no engine has anything that could |

## The grid and the canvas (M0g)

| What the plan asks | State |
| --- | --- |
| 10,000 × 100 cells with frozen headers, scrolled in both directions | Drawn: `window`, `a_sheet_looks_as_its_file_says` ◦. A **workbook** that is full to the last cell comes to 78 MiB and [is refused above 64](../../rust/BACKLOG.md#files-section-of-the-native-apps). A CSV file and a Google Sheet of that size open |
| 100 of 100 formulas as the provider says | Google's results are shown as Google gives them. For Excel `oracle` compares ours with LibreOffice's |
| 100 of 100 shapes within 2 pixels at 100% | Proved: `rust/crates/drive-gpui`, `a_hundred_shapes_are_where_the_file_says` ◦ |
| A frame within 16.7 ms in the 95th percentile, for five minutes | **Nothing yet.** `rust-frames.yml` ◦ measures 600 frames without the graphics card. The five minutes on a real computer are owner evidence |

## File safety

| What the plan asks | State |
| --- | --- |
| Every parser stops at a size that it says itself | Proved: `a_bomb_is_stopped_by_what_it_inflates_to`, `each_limit_bounds_what_is_read`, `a_decompression_bomb_is_stopped`, `each_limit_on_reading_applies` |
| Parsers run where they reach nothing | Proved: `server`, `a_forbidden_call_ends_the_process`, `a_worker_that_hangs_dies_or_floods_is_ended`; `rust/pdf-pages`, `the_process_reaches_nothing_outside` |
| On a system that can't hold them, somebody is told | Proved: `the_doctor_learns_what_keeps_the_worker_in`. The office engines go on with a warning, PDF pages aren't drawn |
| No scripts, macros or outside resources | Proved for PDFs that try (`whatever_a_file_does_the_app_goes_on`): the build has no JavaScript. Office files with macros aren't taken (`rust/files`, type check). By code: no engine opens an address |
| Fuzzing with made-up files | Twice a week, an hour for each target: `rust-files-fuzz.yml`. **None has run on `main` by the clock yet**, only with pull requests, a minute for each |

## Files, grants and Drive

*The part of the Drive worker: the log and its races, the Picker and its grants, and two-way sync with D15 to D17.*

## Still open

| What | Who |
| --- | --- |
| Zoom for pictures | Files workers, small |
| Undo in Office files and tables | A decision first: the engine has it for a session, and the server's worker keeps none. A button that brings back the version before would be the small way |
| Formats for a part of a line, number formats, colours and sizes | Files workers, or after 2.0 |
| A PDF with its marks drawn into the pages | Files workers, small: the engine has it |
| The large set of public files, as a run by hand | Documents worker |
| Word, Excel and PowerPoint, Acrobat and Preview, printing | Owner, with a Windows computer and a Mac |
| Everything against real Google | Owner, with a test project and two accounts |
| Screen readers with a table, a slide and a PDF | Owner |
