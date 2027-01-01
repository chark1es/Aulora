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

**State.** The tests named here passed on 28 December 2026 at `a9d7eaae2` (#377): those of `rust/files` in the run
[52350940560](https://github.com/chark1es/Aulora/actions/runs/52350940560), and those of the server, the shared crates and
the desktop app in `quick` of [52350940477](https://github.com/chark1es/Aulora/actions/runs/52350940477). Those of
`rust/pdf-pages` have a workflow of their own. Tests marked ◦ aren't in #377 and haven't passed anywhere so far.

## What every document has

| What | State |
| --- | --- |
| A tab says whether the file can be changed, and why not | Proved: `server`, `each_kind_of_file_is_what_it_says` |
| A save makes a new version, and the one before stays readable | Proved for Word, Excel, PowerPoint, PDF, Markdown and CSV: `server`, `every_kind_of_file_is_made_shown_and_changed` |
| A save whose answer was lost counts once | Proved: the same, and `a_save_counts_once_however_often_it_comes` |
| Two people at once lose nothing: what can be joined is joined | Proved: `server`, `two_people_at_once_keep_what_both_typed`; `engines` of the server, `an_old_edit_follows_its_paragraph_or_is_moved`, `an_old_edit_of_a_cell_stays_out_of_a_sheet_that_shifted`, `an_old_edit_follows_its_slide`, `text_and_tables_keep_what_others_wrote` |
| A stale save that can't be joined becomes a version beside the other, and waits for a decision | Proved: `server`, `a_stale_save_waits_beside_the_file_for_a_decision`, `a_save_during_an_edit_leaves_both`; `rules`, `a_conflict_is_decided_for_what_was_seen` |
| Nothing is removed that the person hasn't seen | Proved: `server`, `an_old_edit_removes_nothing_that_was_changed_since` |
| What is typed survives the end of the app and a full disk, and leaves once | Proved: `rules`, `what_is_typed_is_saved_after_a_pause_and_once_only`, `nothing_leaves_before_the_device_has_it`, `a_disk_that_is_full_is_seen_and_nothing_is_lost` |
| Lost access ends the view, the edit and every address | Proved: `server`, `access_lost_in_the_middle_ends_the_edit_and_the_view`, `lost_access_ends_the_stream_the_address_and_the_save` |
| A word that an input method composes isn't taken before it is finished | By code: a line takes Enter only if nothing is being composed. The field itself is proved in `ui-gpui` |
| Never an outside editor, a viewer link of Drive or a silent conversion | By code: nothing in Drive's screens opens an address outside. A copy in another format is always a button that says so |
| Everything can be done with the keyboard alone | Proved for a line, a cell, a slide, a shape, a picture, a mark in a PDF and a decision between two versions: `window`. The slides, the shapes, a shape's two lines of buttons and the names of a workbook's sheets are one stop for Tab each, with the arrow keys, Home and End inside: `window`, `slides_shapes_and_buttons_are_one_stop_each` ◦ |
| Screen readers with documents | **Nothing.** Owner evidence |

### Two at once: what is compared

Somebody saves an edit that they began on an older version. It is made to the newest one only if that shows that it still
means the same place and the same thing. Otherwise the server answers `Moved` and saves nothing, and the app says why,
shows what was typed and offers to save it beside the other version. How a place is found is in
[the engines' README](../../rust/backend/src/files/engines/README.md#what-a-later-version-does-to-a-place). The tests are
in `server`, unless it says `engines`. `a_change_that_would_mean_something_else_now_is_not_saved` ◦ goes from the request to
the history, for a formula, a cell in Word, a link, a column, a mark and a slide.

**The rule:** everything that an edit reads, replaces or takes away is compared. For what isn't, the edit is only made to
the very version that the person saw. Three tests try that with changes at random and names for rows, columns and paragraphs
that no file has: `whatever_happens_to_a_sheet_an_old_edit_gets_into_its_own_cell_or_nowhere` ◦,
`whatever_happens_to_a_table_an_old_edit_gets_into_its_own_row_or_nowhere` ◦ and
`whatever_somebody_does_no_paragraph_is_taken_for_another` ◦. `AULORA_ORACLE_ROUNDS` lets the first two run longer, by hand.

| Kind of change | What is compared, next to the place | Test |
| --- | --- | --- |
| Word: typing, splitting | The paragraph's text. Of letters that are typed over, also the look and the links: `letters_that_somebody_linked_are_not_typed_over` ◦ | `an_old_edit_follows_its_paragraph_or_is_moved`, `an_old_edit_stays_out_of_a_paragraph_that_only_looks_the_same` ◦ |
| Word: a new table | The text of the paragraph before it | The same |
| Word: the look of a text | The text, and those things about its look that the edit sets | `an_old_edit_overwrites_no_link_and_no_look_of_somebody_else` ◦ |
| Word: a link | The links that it touches, with their ends and addresses, and the colour and the line that it changes | The same |
| Word: style, side and list | Those of the three that the edit sets | The same |
| Word: joining two paragraphs | Both texts, and the style, side and list of the second, which go | The same |
| Word: removing a paragraph, a row, a column | All that goes, down to the pictures | `an_old_edit_removes_nothing_that_was_changed_since` |
| Word: a new row or column | The texts of the whole table | The same |
| Slides: typing, splitting | The paragraph's text, and the look of letters that are typed over | `an_old_edit_follows_its_slide`, `an_old_edit_knows_two_slides_that_look_the_same_apart` ◦, `an_old_edit_knows_a_slide_that_was_removed_from_the_next_one` ◦ |
| Slides: the look of a text or a paragraph, joining | As in Word | `an_old_look_of_a_text_on_a_slide_overwrites_none_of_somebody_else` ◦ |
| Slides: a new one, a copy | The slide that it goes in front of, or that is copied; for a new one all layouts | `an_old_edit_knows_two_slides_that_look_the_same_apart` ◦ |
| Slides: moving one | The order of all slides | The same |
| Slides: removing one | All of it, with its notes and pictures | `an_old_edit_removes_nothing_that_was_changed_since` for the comparison, `a_slide_goes_with_what_its_speaker_reads` in `engines` |
| Slides: placing a shape | Where it was | `an_old_edit_overwrites_no_shape_of_somebody_else` ◦ |
| Slides: filling and lining a shape | Its fill, and the colour and width of its line, as far as the edit sets them | The same |
| Excel: a cell | What it held, the looks that parts of its text have, and for a number how the cell shows numbers and from which year the file counts its days. A cell that isn't there shows them as its row or its column says | `a_number_in_a_cell_that_is_new_is_read_by_the_format_of_its_column` ◦, `an_old_text_does_not_take_the_look_of_a_word_away` ◦, `an_old_number_stays_out_of_a_file_that_counts_its_days_from_another_year` ◦, `an_old_edit_of_a_cell_stays_out_of_a_sheet_that_shifted`, `rows_stand_only_if_nothing_else_could_have_happened` ◦, `a_line_stands_only_if_it_could_not_have_moved` ◦, `a_typed_number_goes_only_into_a_cell_that_shows_it_as_it_was_read` ◦ |
| Excel: a formula | All that it can read: every cell of the sheets that it names, every name and table if it uses one, and the same for each formula on those sheets. Also what no cell holds: rows that are hidden, filters, formulas that fill an area, and how the file calculates. **Any difference there refuses it,** also another amount in a cell that it doesn't name. So does what can't be told, such as `INDIRECT`, `OFFSET`, a formula that Aulora can't read, or a file that calculates with numbers as they are shown | `an_old_formula_is_only_written_if_it_reads_the_same_cells` ◦, `a_formula_also_depends_on_what_no_cell_holds` ◦, `a_formula_depends_on_the_rows_that_a_table_counts` ◦, `nothing_old_goes_into_rows_that_moved_while_as_many_are_left` ◦, `a_name_that_stands_for_something_else_is_no_name_for_the_same` ◦, `an_old_formula_stays_out_of_rows_that_look_alike` ◦, `an_old_formula_does_not_take_the_formula_in_front_for_its_own` ◦ |
| Excel: the look of cells | Those things about their look that the edit sets | `an_old_edit_overwrites_no_look_of_somebody_else_in_a_sheet` ◦ |
| Excel: widths and heights | The widths or heights that it sets | The same |
| Excel: showing cells as one, or apart again | The cells there that are shown as one | The same |
| Excel: new rows and columns | Nothing: none is replaced | `an_old_change_of_sheets_or_rows_needs_them_where_they_were` ◦ |
| Excel: removing rows, columns, a sheet | All that goes | `an_old_edit_removes_nothing_that_was_changed_since` |
| Excel: a new sheet, moving one | The names, numbers and order of all sheets | `an_old_change_of_sheets_or_rows_needs_them_where_they_were` ◦, `a_sheet_that_an_old_edit_adds_is_known_to_its_next_steps` ◦ |
| Excel: another name for a sheet | Its name, its number, and that anything of it is still there | `an_old_change_of_sheets_or_rows_needs_them_where_they_were` ◦ |
| PDF: a highlight, a drawing, a comment | What the page shows but for its marks (including filled-in form fields) | `an_old_mark_goes_only_onto_the_page_that_it_was_made_for` ◦, `a_page_shows_the_same_until_something_but_a_mark_changes_it` ◦, `an_old_mark_stays_off_a_field_that_was_filled_in_anew` ◦ |
| PDF: taking a mark off | Its name and its text | `a_mark_is_taken_off_again_unless_somebody_was_faster` |
| A picture: turning, cutting | Nothing: with another version there it is always `Moved` | `an_old_change_of_a_picture_is_never_made_to_another` ◦ |
| Text | The lines that it touches, and one beside whatever is put in. At the end also whether what others added there ends with a break | `what_is_put_at_an_edge_needs_a_line_that_stayed` ◦, `a_row_at_the_end_is_never_joined_to_another` ◦, `text_and_tables_keep_what_others_wrote`, `an_old_change_of_columns_fits_only_the_same_rows` ◦ |
| CSV: a field, removing a row | The whole row, also one on several lines | `text_and_tables_keep_what_others_wrote`, `two_who_fill_the_same_empty_field_do_not_write_it_together` ◦ |
| CSV: a new row | The first row, how many columns there are, and the row that it goes in front of or, at the end, behind. There also whether what others added ends with a break | `an_old_change_of_columns_fits_only_the_same_rows` ◦, `a_row_at_the_end_is_never_joined_to_another` ◦ |
| CSV: a new column, removing one | The whole file | The same |
| Google Docs: typing, new paragraphs, tables, rows and columns | Nothing: Google puts them together with what others write, as long as it still knows the revision. After that as in Word. What waits behind such a save stops | `what_waits_behind_a_save_that_nobody_could_compare_goes_nowhere` ◦, `others_who_write_at_the_same_time_lose_nothing` |
| Google Docs: typing over, a look, a link, joining | All that Google says of the paragraph, and only for the very revision | `a_stale_edit_of_a_google_doc_needs_the_same_place_and_the_same_look` ◦, `letters_that_are_typed_over_go_and_new_ones_take_nothing` ◦; what waits behind a save: `a_link_that_leads_elsewhere_is_another_document` ◦, `what_waits_in_a_document_asks_if_a_link_leads_elsewhere` ◦ |
| Google Docs: removing a paragraph, a row, a column | The same, with the colours, borders and sizes of cells | `nothing_that_somebody_has_just_written_is_removed_unseen`, `a_row_goes_with_the_look_of_its_cells` ◦ |
| Google Sheets: a cell | What it held, its row, the first cell of its column if that is in the first ten rows, how many rows and columns the sheet has, for a number how the cell shows numbers, and the looks of parts of its text | `a_number_far_down_belongs_to_what_its_column_is_called` ◦, `a_new_value_takes_no_look_away_that_nobody_has_seen` ◦, `what_others_wrote_in_a_sheet_is_never_overwritten_unseen`, `a_row_that_comes_at_the_edge_of_what_somebody_sees_gets_nothing_of_theirs` ◦, `a_window_far_down_comes_with_what_its_columns_are_called` ◦ |
| Google Sheets: the look of cells, widths and heights | Those things that the edit sets, and the rows or columns | `whatever_an_edit_of_a_sheet_reads_or_replaces_is_as_the_person_saw_it` ◦, `a_formula_takes_no_height_of_a_row_along_that_nobody_has_seen` ◦ |
| Google Sheets: a formula, and everything else | Nothing, so nobody may have changed the spreadsheet since. Nothing proves that right after another save, so it waits for a new look. The app takes that look by itself, and compares every part that the person has seen and that counts for the formula: what the cells hold and show, hidden rows, and what the columns are called | `nothing_goes_on_from_what_came_right_after_a_save` ◦, `what_waits_behind_a_save_does_not_take_over_what_nobody_has_seen` ◦, `nothing_that_somebody_has_just_written_is_deleted_unseen`; `a_sheet_that_somebody_has_looked_at_is_never_left_out` ◦, `a_sheet_that_was_seen_in_an_older_version_is_looked_at_again` ◦, `somebody_is_asked_if_not_all_that_counts_can_be_compared` ◦, `a_formula_waits_if_what_is_in_sight_or_what_it_shows_is_another` ◦, `a_formula_far_down_waits_if_its_column_is_called_something_else` ◦ |
| Google Slides | As in PowerPoint. A slide, a shape and a layout have names there that stay | `a_slide_goes_only_if_all_of_it_is_what_the_person_saw`, `a_look_that_somebody_has_just_given_is_not_typed_over` ◦, `a_look_that_is_not_shown_here_is_compared_all_the_same` ◦, `what_waits_in_a_presentation_never_goes_to_another_slide_that_looks_the_same` ◦ |
| One version made of two, in Excel | A formula that comes along finds everything as it was in its own version, as for an old formula. One that stays and reads a sheet that is changed, itself or through other formulas, reads the same places by the same names in both, whether its words are the same or not. The same rows are hidden there. If one of them can't be told, it is refused. The sheets that are changed have the same rows and columns, and both files count their days from the same year. The app compares each number together with what it is of, such as its money, and asks if one changed the number and the other that | `a_name_is_followed_through_the_cells_that_it_stands_for` ◦, `a_formula_also_depends_on_what_no_cell_holds` ◦, `a_number_that_comes_into_a_formatted_column_keeps_its_own_format` ◦, `a_name_that_stands_for_something_else_is_no_name_for_the_same` ◦, `another_money_is_never_undone_by_itself` ◦, `a_percentage_and_a_number_with_its_sign_are_not_the_same` ◦, `a_word_that_got_a_look_is_not_dropped_by_itself` ◦, `another_money_alone_is_a_change_too` ◦, `an_old_formula_does_not_take_the_formula_in_front_for_its_own` ◦, `a_solution_of_both_versions_takes_no_formula_that_reads_other_cells` ◦, `a_decision_between_two_versions_brings_no_formula_that_reads_other_cells` ◦ |

**What is refused in Excel although it could be right:** an old formula as soon as anybody changed any cell of a sheet that
it reads, or hid or filtered rows there, and an old value in a sheet where a content that stood once in its column stands in another row now. That is also
so if formulas there only changed because rows came or went on another sheet. The person sees the newest version and writes
it again.

What nothing can tell: a row of a workbook that was taken out while another one was put in between the same two rows, and
rows behind the last one that holds something. A file has no name for a row. A review in Google Sheets says what both sides
hold, and not only their words: `a_review_of_a_cell_says_what_both_sides_hold` ◦.

## Google Docs, Sheets and Slides

| What the plan asks | State |
| --- | --- |
| **Docs:** paragraphs, headings, lists, tables and styles, in the right tab | Proved: `server`, `a_google_doc_reads_like_a_word_file`, `every_step_lands_where_it_was_meant`; `rules`, `an_edit_goes_into_the_tab_that_somebody_had_on_screen` |
| Places counted as Google counts them (UTF-16), over emojis and tables | Proved by hundreds of random steps on a document that is kept in another way: `every_step_lands_where_it_was_meant`, `every_step_on_a_slide_lands_where_it_was_meant` |
| Tabs are added, renamed and removed | Proved on the server: `tabs_are_added_renamed_and_removed`. **Missing in the app** ([backlog](../../rust/BACKLOG.md#files-section-of-the-native-apps)) |
| Others who write at the same time lose nothing, and an old base is read again | Proved: `others_who_write_at_the_same_time_lose_nothing` |
| What somebody has just written isn't removed unseen | Proved: `nothing_that_somebody_has_just_written_is_removed_unseen` |
| **Sheets:** values, formulas, formats, rows, columns and sheets, in one step | Proved: `cells_formats_and_sheets_are_changed_in_one_step`, `every_step_names_places_as_the_one_before_left_them` |
| What looks like a formula or a date and is text stays text | Proved: the same test writes `=1+1` as a text |
| Only the cells in view are read and drawn, to the real end in both directions | Proved: `window`, `a_large_sheet_is_changed_at_its_far_end`, `cells_of_a_google_sheet_come_once_somebody_is_there` |
| A cell that others changed isn't overwritten unseen | Proved: `what_others_wrote_in_a_sheet_is_never_overwritten_unseen`. Within the same second one of two is lost, and the screen says so |
| Nothing is written over by itself after a time without a connection | Proved: `rules`, `what_google_never_answered_and_what_others_wrote_waits_over_a_restart` |
| **Slides:** add, order, text, move, resize and style by the shape's own name | Proved on the server: `slides_are_added_copied_moved_and_removed`, `every_step_on_a_slide_lands_where_it_was_meant`. In the app: `window`, `a_shape_is_moved_resized_and_painted_with_the_keyboard_alone`, `a_shape_is_pulled_with_the_pointer`, with a PowerPoint file. For a Google one by code, since both use the same screen |
| Masters and animations stay as they were | By code: no request names them |
| A lost answer never writes twice | Proved for all three: `an_edit_is_made_once_also_when_google_s_answer_is_lost`, `rows_are_added_once_…`, `a_slide_is_edited_once_…` |
| A copy as an Office file or a PDF, and why there is none above 10 MB | The copy is proved: `a_copy_is_a_file_that_google_can_write_again`. The words for 10 MB by code |
| Ten competing edits for each kind, with real Google | **Nothing.** Owner evidence (M0f) |

## Office files

| What the plan asks | State |
| --- | --- |
| **Word:** paragraphs, styles and tables | Proved: `engines`, `tests/word.rs` and `tests/structure.rs`; in the app `window`, `slides_and_paragraphs_are_added_with_the_keyboard_alone` for slides, and `rules`, `a_paragraph_knows_the_row_and_the_column_that_it_stands_in` for Word |
| **Excel:** sheets, cells, formulas and formats | Proved: `engines`, `tests/cells.rs`, `tests/form.rs` and `tests/formulas.rs`; `window`, `a_large_sheet_is_changed_at_its_far_end` |
| **PowerPoint:** order, text and geometry | Proved: `engines`, `tests/deck.rs`; `window` as for Slides |
| Everything that isn't touched stays byte for byte, and only the parts change that have to | Proved: `engines`, `untouched_entries_keep_every_byte_and_attribute`; `oracle`, `compare.py` on every edit |
| A result that no longer holds is dropped, and none is kept that is stale | Proved: `random_cell_edits_drop_exactly_the_dependents_and_reverse`; `oracle`, LibreOffice works every edit out again |
| Lists on other sheets, small charts and newer rules follow a renamed or shifted sheet | Proved: `what_stands_beside_the_cells_of_another_sheet_goes_along` |
| An unsafe edit is refused with a reason | Proved: signed, protected, tracked, locked, merged, and markup that reads two ways |
| Number formats, colours, sizes, widths, heights and showing cells as one, in Excel and Google Sheets | Proved: `rules`, `formats_are_for_all_that_is_chosen_and_said_of_the_first` ◦, `lines_grow_from_what_is_on_screen` ◦, `nothing_goes_unasked_when_cells_become_one` ◦; `window`, `cells_get_a_format_and_become_one_with_the_keyboard_alone` ◦, `cells_are_chosen_with_the_pointer` ◦; for Google `cells_are_emptied_and_shown_as_one_in_one_step` ◦ |
| What is typed into a cell is a number, a percentage, money, a day or a time only if that is unmistakable | Proved: `rules`, `a_number_is_read_as_people_write_it_there` ◦, `what_could_be_something_else_stays_text` ◦, `a_day_and_a_time_are_read_as_people_write_them_there` ◦, `what_the_field_shows_is_read_as_the_same_again` ◦; `window`, `a_percentage_that_is_typed_is_a_number_unless_somebody_wants_a_text` ◦ |
| Bold and the like, colours, sizes and links for a part of a line, in Word files and Google Docs | Proved: `engines`, `a_link_is_made_changed_and_taken_away` ◦, `a_link_leads_only_to_a_page_or_a_person` ◦; `server`, `a_link_in_a_google_doc_is_made_changed_and_taken_away` ◦; `rules`, `a_part_of_a_line_gets_its_own_look` ◦, `letters_lead_to_a_page_or_to_a_person` ◦; `window`, `a_part_of_a_line_is_changed_with_the_keyboard_alone` ◦ |
| Bold, italic and sizes in Arabic and Hebrew, which Word keeps apart | Proved: `engines`, `text_from_right_to_left_becomes_bold_too` ◦ |
| Whoever changes a cell whose text is bold in only a part of it is told before that all of it gets one look | Proved: `engines`, `a_text_with_two_looks_is_known_and_one_with_one_isnt` ◦; `server`, `a_view_of_a_workbook_says_which_texts_have_two_looks` ◦ and, for Google Sheets, `a_text_with_two_looks_is_known` ◦; `rules`, in `a_large_sheet_is_here_to_its_last_cell`, and `window`, in `a_sheet_looks_as_its_file_says`, whose parts about it haven't run yet |
| What the app offers less than the engine can | Fonts can't be chosen in 2.0 |
| Undo, and making it again | Proved for Word, Excel, PowerPoint and CSV files: `rules`, `several_steps_go_back_and_forth_again` ◦, `nothing_of_somebody_else_is_taken_away` ◦; `window`, `a_change_is_taken_back_and_nothing_of_others_with_it` ◦. A step is what was saved at once. Not for Google documents, which have their own history |
| **Opened in Word, Excel and PowerPoint without a repair** | **Nothing.** Owner evidence. [`tests/owner.rs`](../../rust/files/documents/tests/owner.rs) ◦ makes a folder of files for it, with a page that says what to see in each. Every run of “Rust files” keeps it for 30 days as `files-for-word-excel-powerpoint`. LibreOffice reads each of them first |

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
| A saved mark is taken off again | Proved: `engines`, `a_mark_in_the_file_is_taken_off_and_the_rest_stays` |
| Export with the marks | Saving the file keeps them as real annotations, which PDFium and qpdf read. A copy can have the highlights and drawings drawn into its pages: `engines`, `flattening_draws_what_shows_and_leaves_the_rest`. Whatever has a note or an answer stays a mark: `a_mark_with_words_or_an_answer_is_not_drawn_away` ◦; `server`, `marks_are_drawn_into_the_pages_of_a_copy_and_comments_stay` ◦; `window`, `a_copy_of_a_pdf_has_its_marks_drawn_in` ◦ |
| No change of a signed file | Proved: `a_signature_is_found_wherever_it_stands`, `a_permissions_entry_is_a_signature` |
| **Printing**, and the marks in Acrobat, Preview and browsers | **Nothing.** Owner evidence |
| Damaged files end at most the process that reads them | Proved: `whatever_a_file_does_the_app_goes_on`; 300 seconds of damaged files passed on 28 December, and [two hours](../../rust/pdf-pages/README.md#in-depth-once-a-week) are under way |

## Pictures

| What the plan asks | State |
| --- | --- |
| PNG, JPEG and WebP at a bounded size | Proved: `a_picture_too_large_is_refused_before_it_is_decoded`, `damaged_pictures_do_not_panic` |
| Turn, cut, and save as a version | Proved: `a_turned_and_cropped_picture_is_saved_in_its_own_format`; `window`, `a_picture_is_turned_and_nothing_is_lost_if_somebody_was_faster` |
| A turned or cut picture keeps its colours and its size on paper | Proved: `colours_and_the_size_on_paper_survive` ◦, `the_size_on_paper_follows_the_way_the_camera_was_held` ◦, `sixteen_bits_and_a_colour_profile_survive`. A size that only a camera's note says goes with the note. The brighter light that some phones add to a JPEG is lost |
| **Zoom** | Proved: `window`, `a_picture_is_made_larger_and_scrolled_with_the_keyboard_alone` |

## Text, Markdown, CSV and code

| What the plan asks | State |
| --- | --- |
| UTF-8 with its line ends | Proved: `engines`, `an_opened_file_is_saved_as_it_was`, `a_new_line_takes_the_form_of_those_around_it`. In the app: `a_text_from_windows_is_typed_into_and_keeps_its_line_ends`. Until 28 December letters behind a new line got into the wrong place there |
| Undo | By code for text: the field has it. For the cells of a CSV file as for Office files |
| Search | Proved: `window`, `words_are_found_in_a_text_and_can_be_typed_over`, `words_are_found_in_the_cells_of_a_table`. Curly quotes, a joined ﬁ and hyphens at the end of a line are found as somebody types them, in PDFs too: `rules`, `what_a_program_writes_is_found_as_somebody_types_it` ◦ |
| A grid for CSV | Proved: `engines`, `tests/csv.rs`; `rules`, `a_table_of_text_stays_text`. A first line such as `sep=;`, which Excel reads, is no row: `the_line_that_names_the_delimiter_is_no_row` ◦. After an edit every program still finds the same columns: `an_edit_leaves_it_clear_which_character_parts_the_columns` ◦, `a_last_row_that_becomes_empty_stays` ◦ |
| Nothing in a file is ever run | By code: no engine has anything that could |

## The grid and the canvas (M0g)

| What the plan asks | State |
| --- | --- |
| 10,000 × 100 cells with frozen headers, scrolled in both directions | Drawn: `window`, `a_sheet_looks_as_its_file_says`. A **workbook** that is full to the last cell comes to 78 MiB and [is refused above 64](../../rust/BACKLOG.md#files-section-of-the-native-apps). A CSV file and a Google Sheet of that size open |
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

## The log and two-way Drive sync (D12, D15 to D17, M0d)

**How to read the sync tests.** Each case runs twice, as `<name>::my_drive` and `<name>::shared_drive`, against
[a deterministic fake](../../rust/files/sync/tests/common/fake/mod.rs) of Drive. The adapter's own tests use a fake of
the HTTP API. **Nothing here has ever talked to Google.** What only Google can show is under "Owner".

### Saving, and two at once

| What | State |
| --- | --- |
| Ten forced races, A first five times and B first five times: one new head, one sibling off the common base, both contents intact, resolved with both parents | Proved: `races`, `ten_forced_races_keep_both_versions` |
| The same through the server. Whoever has the file open hears of the new head and the conflict | Proved: `files/tests.rs`, `a_stale_save_waits_beside_the_file_for_a_decision` |
| A decision counts only for the versions that were compared | Proved: `races`, `resolution_is_guarded_by_both_tips`, and `a_conflict_is_decided_for_what_was_seen` in `crates/drive` |
| Keeping both makes a new file with its own readers and without a link | Proved: `races`, `keep_both_forks_the_other_version`, and `cases_diverged`, `keeping_both_forks_a_file_with_no_link` |
| Making one version of both | On the desktop, for texts, tables, Word, Excel and PowerPoint: `window`, `one_version_is_made_of_two_with_the_keyboard_alone` ◦. The browser and the phones keep one, or both as two files: [the backlog](../../rust/BACKLOG.md#files-section-of-the-native-apps). The server: `a_version_made_of_both_ends_the_conflict` |
| Looking at the other version and deciding on the desktop | Proved: `window`, `two_versions_are_decided_between_with_the_keyboard_alone` ◦, `nobody_decides_over_a_version_that_they_have_not_seen`, `both_versions_are_kept_as_two_files` |
| A lost answer, or an end before or after the commit, saves once | Proved: `crash`, `death_before_commit` and `death_after_commit_replays_the_receipt`; `receipts` |
| Another content under a save ID that was used | Proved: `receipts`, `a_reused_save_id_with_another_payload_is_rejected` |
| Rights are asked again at the commit | Proved: `authorization`, `access_revoked_between_staging_and_publishing_stops_the_save` and `a_revocation_during_a_commit_waits_or_wins` |
| Two readers see each change once, and somebody without access none | Proved: `streams`, `each_reader_sees_every_change_once` |

### Storage, retention and restoring

| What | State |
| --- | --- |
| A live commit beats collection, and collection beats an expired stage | Proved: `storage`, `a_locked_live_commit_beats_collection` and `collection_beats_an_expired_stage` |
| An end before or after the upload, after the claim and during deletion | Proved: `crash`, the four `death_…` tests of that name |
| A delete that fails, and an upload that comes late | Proved: `storage`, `a_failed_delete_is_retried_from_the_claim` and `a_late_upload_is_swept` |
| Retention below 30 days is refused, and an open conflict keeps what it needs | Proved: `retention`, `short_retention_is_refused` and `an_unresolved_branch_keeps_all_it_needs` |
| Nothing is deleted during a backup | Proved: `retention`, `nothing_is_deleted_during_a_backup` |
| Every key and digest is there after a restore. A missing or changed one is refused | Proved: `restore`, `every_referenced_key_and_digest_restores` and `a_missing_key_or_altered_object_is_refused` |

### Receipts and streams

| What | State |
| --- | --- |
| A save and a decision about one file go one after the other | Proved: `races`, `a_save_and_a_resolution_serialize_per_file` |
| Two workers on one link send a push once | Proved: `crash` (sync), `two_workers_send_one_push`; `interleaved`, with seeded histories |
| An end at every step of a push or a pull leaves exactly one import, receipt and pair | Proved: `crash` (sync), `death_at_every_point_of_a_push` and `…_of_a_pull` |
| **Pulls on two links to one Aulora file at once**, together with a save, a receipt and a decision | Proved: `both_links_of_a_file_take_in_an_edit_at_once` |
| The order of the locks, traced | By code: `files/README.md`, "Lock order" |

### Sync fixture 1: ordinary sync

| What | State |
| --- | --- |
| Saves go to the same file in Drive and edits come back, once each | Proved: `sync`, both tests; through the server and Google's API in `files/tests/drive.rs`, `a_linked_file_is_the_same_here_and_in_drive`, and `google`, `a_day_of_sync_…` |
| A head that moves during the download is read again, and torn bytes are never imported | Proved: `link`, `a_head_that_moves_during_download_is_read_again` and `a_torn_download_is_never_imported` |
| An import never goes back to Drive | Proved: `link`, `an_import_never_goes_back_to_drive` |
| Two people who pick the same file share one link and one writer | Proved: `link`, `two_grants_of_one_pair_share_one_authority` |
| No pins from pulling | Proved for one case: `cases_capture`, `a_head_that_is_slow_to_show_is_pulled_and_not_pinned` |

### Sync fixture 2: races with a push

| What | State |
| --- | --- |
| **(a)** Ten races, ten exact versions recovered by Aulora alone, on both kinds of drive | Proved: `cases_head`, `a_ten_races_recover_ten_exact_revisions`, with uploads in several chunks, and `a_ten_races_with_a_single_chunk` |
| **(b)** F1 to F8 end in the right gap, and sync goes on | Proved: `cases_capture` (F1, F2, F4, F6, F7), `cases_pins` (F3, F5), and the G8 cases in `cases_commit`; through the server `a_person_decides_about_what_is_missing_or_in_doubt` |
| **(d)** A later head is imported off U | Proved: `cases_head`, `ex3_d_a_later_head_is_imported_off_u` |
| **(e)** Consecutive pushes have a branch each | Proved: `cases_head`, `e_consecutive_pushes_have_a_branch_each` |
| **(f)** 179, 180 and 200 pins, foreign pins, lost answers. Nothing is unpinned or deleted | Proved: `cases_pins`, `rt1_…` to `rt7_…` |
| **(f)** The warning at 100 unpinned versions | Proved in the engine: `cases_pins`, `f_the_hundredth_unpinned_revision_warns_of_a_purge`. The desktop shows it by code |
| **(f)** History depth, unpinned versions, pins and what is left, before linking and during sync | Proved: `window`, `a_file_of_google_drive_is_linked_with_the_keyboard_alone`, and `picked`, `only_whoever_picked_a_file_hears_of_it_and_for_a_day`. Nobody can link before they are there |
| **(g)** Editor and author are told once, or somebody else in their place, also after a restart | Proved: `cases_notices`, the six `g_…` tests |
| The time between the last check and the end of the upload, by size | [`upload-windows.sql`](../../rust/files/sync/upload-windows.sql) reports them, with a test: `cases_commit`, `the_report_of_windows_tells_a_lost_answer_from_a_time`. **Real numbers need Google** |
| Uncertain uploads are never sent again by themselves | Proved: `cases_commit`, `k0_…` to `k14_…`. `simulation` finds the planted mistake (`catches_resending_after_a_lost_reply`) |

### Sync fixtures 3 to 5

| What | State |
| --- | --- |
| **3.** Changes on both sides: the original stays as it is, one copy, both branches go on, reminders | Proved: `cases_diverged`, the first two tests and `reminders_come_until_somebody_resolves_it` |
| **3.** The copy is edited before or during its upload | Proved: `cases_diverged`, `an_edit_of_the_copy_stops_it_for_review` and `an_edit_of_the_copy_during_its_upload_is_captured` |
| **3.** A decision is delivered once, also after an end at any step, and a newer edit needs a new one | Proved: `crash` (sync), `death_at_every_point_of_a_delivery`; `cases_diverged`, `a_newer_edit_before_the_delivery_needs_a_new_review` |
| **4.** Direct, inherited and group readers, expiry, taking access away, refused repairs | Proved: `cases_sharing` and `cases_window` |
| **4.** Deleted, in the trash, unshared, moved | Proved: `link`, `a_removed_file_stops_the_link_and_keeps_history`; `cases_sharing`, `a_trashed_file…`, `an_unshared_original…` and `a_moved_file…` |
| **5.** Other formats are only copied and never written back | Proved: `files/tests/picked.rs`, `a_copy_is_made_once_and_has_nothing_to_do_with_drive`, for CSV. That only Office files and PDFs can be linked: `only_office_files_and_pdfs_can_be_linked`. By code for editing each of the others after such a copy |

### Who agrees, and what people can decide

| What | State |
| --- | --- |
| Linking a file in a channel needs somebody who manages the workspace, and the terms have to be agreed to | Proved: `files/tests/drive.rs`, in the setup of every test there (`linked`) |
| New readers stop the link until the holder of the Google account agrees. In an open channel only the channel counts | Proved: `files/tests/drive.rs`, `new_people_in_a_channel_wait_for_whose_account_it_is` |
| Looking at a doubtful upload, supplying lost bytes, accepting a loss | Proved in the engine: `cases_review`, and through the server: `files/tests/drive.rs`, `a_person_decides_about_what_is_missing_or_in_doubt` |
| A copy of the server that was restored leaves Drive alone | Proved: `files/tests/drive.rs`, `a_restored_copy_leaves_drive_to_the_real_server` |

## Picker, grants and disconnecting (M0f)

The five cases of the Picker, with a made-up Google and in one browser. **The other surfaces are owner evidence.**

| Case | State |
| --- | --- |
| Single, multiple | In parts: that picked IDs are read and stored, `backend/tests/connections/grants.rs`, `each_service_and_each_right_is_asked_for_alone`, with two files; that each is linked once, `files/tests/picked.rs` |
| Cancel | Proved: `cancelling_or_waiting_too_long_connects_nothing` |
| Replay | Proved: `the_way_back_works_once_and_only_in_the_same_browser`, with GitHub. The code is the same for every service |
| Wrong account | Proved: `another_account_can_not_take_over_a_connection`, with GitHub; `cases_connect`, `only_the_same_account_may_come_back` |

| What | State |
| --- | --- |
| Tokens are sealed and never sent to a client | Proved: `grants.rs`, `someone_connects_and_the_grant_never_shows` |
| No token or mail address in an error or a trace, and none to another address | Proved: `google`, `nothing_secret_is_ever_written_down` and `a_token_goes_to_no_other_origin` |
| Only `drive.file`, no list of drives, `supportsAllDrives` on each call that has it | Proved against the fake, which refuses anything else: `google/tests/google/routes.rs` |
| Disconnecting names every file first, and is refused if that list has changed | Proved: `cases_connect`, `the_warning_names_every_file_and_what_it_still_owes`; through the server, `a_connection_ends_after_a_look_and_comes_back_file_by_file` |
| Consent alone brings back no file, and only a picked one goes on | Proved: `cases_connect`, `consent_alone_brings_back_no_file` and `a_picked_file_goes_on_and_the_others_stay_stopped` |
| Drive, Calendar and sign-in are connected separately | Proved: `each_service_and_each_right_is_asked_for_alone`. That revoking one spares the others at Google is owner evidence |
| Whoever moves a file to or from a shared drive: only the holder of the Google account lets the link follow | Proved: `cases_sharing`, `a_moved_file_is_followed_only_when_asked`; `window`, `an_editor_sees_whom_a_moved_file_waits_for` |
| At most five tries, with growing pauses | Proved: `link`, `a_pull_draws_five_retries`; `rules/budget.rs` |
| Changes that are interrupted, repeated, merged, or whose token has expired | Proved: `cases_changes`, the `k_…` tests |
| 1,000 linked files, and 20 quota errors | Proved with 50 on each kind of drive: `many`, `many_links_end_as_a_list_of_their_own_says`. **1,000 haven't run yet:** that is for the `histories` job, which somebody starts by hand |
| One person's files don't hold up those of others | Proved: `cases_workers`, `whoever_has_one_save_goes_between_those_of_another`, with 200 against one |
| A save that waited long, such as while the server was off, still goes, after everything was asked again | Proved: `link`, `a_push_that_waited_for_its_turn_says_so_and_is_sent`, `what_changed_during_the_wait_stops_the_push`, `an_edit_in_drive_during_the_wait_is_a_conflict` and `of_saves_that_waited_only_the_newest_is_sent` |

## Owner

Nobody else can close these. The questions for Google are in [the adapter's README](../../rust/files/sync/google/README.md#owed-live),
and the steps in [the checks with real accounts](google-account-checks.md).

| What | Demanded by |
| --- | --- |
| Edited files opened in Word, Excel and PowerPoint without a repair, and 60 read in Excel in ten of ten saves | M0d, the fidelity corpus |
| Marks in Acrobat, Preview and browsers, and a printed page | The row for PDF |
| Ten competing edits in a real Google Doc, Sheet and presentation, 30 of 30 | M0f |
| The Picker on eight surfaces, 40 of 40, without a token on any of them | M0f, checkpoint C |
| That a file in Drive stays as it is until the last chunk, and how long the last check and the upload lie apart | D16, checkpoint C |
| Ten races of ten with a real second account, on both kinds of drive, and F1 to F8 | M0f, checkpoint C |
| That revision calls work on a shared drive without `supportsAllDrives` (A10), and that Changes shows picked and app-made files under `drive.file` | M0f |
| Revoking, connecting again and picking again with real consent, while Calendar and sign-in go on | M0f |
| Real access to a copy: groups, inheritance, expiry, and a Workspace that shares new files with its domain | Fixture 4 |
| **How many pins a busy file may cost.** At 6 on a busy day, 180 last for 16 to 30 such days | [The backlog](../../rust/BACKLOG.md#drive-sync-m0d-slices-3a-3b-and-4), decision |
| Frames within 16.7 ms over five minutes on a real computer | M0g |
| A letter in a long note within 16.7 ms on a real Android phone. The app, the layout and the recording take 6.4 ms of it in an emulator, which [can't say how long the drawing takes](../../rust/crates/notebook/README.md#how-long-a-letter-takes) | M4, notes |
| Screen readers with a table, a slide and a PDF | D4 with M1's rule for controls |

**Checkpoint C isn't passed.** It asks for the evidence of M0d and of M0f, and the half with real accounts hasn't begun.

## Still open, without the owner

| What | How much |
| --- | --- |
| **Missing in the app** | |
| **Without a test** | |
| The large set of public Office files and PDFs, as a run by hand | Small: the program is there, and the list of files isn't in the repository |
| 1,000 linked files with 20 quota errors: start the `histories` job once | A run by hand. The test is there |
