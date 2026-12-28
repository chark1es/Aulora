# To try with real Google accounts

Everything so far ran against stand-ins written from Google's documentation. This is the order to try it in. If a
step fails, stop at that group: what follows builds on it. Note what you see, never a token or an address with one.

**You need** two test accounts without private files (A connects Aulora, B is "somebody else"), a shared drive that both
can use, and a Google Cloud project of its own with the Drive, Docs, Sheets and Slides APIs and only `drive.file`. Set
`GOOGLE_DRIVE_CLIENT_ID` and `GOOGLE_DRIVE_CLIENT_SECRET` on a test server.

| # | Try | Expect | If not |
| --- | --- | --- | --- |
| **1** | **Connecting (15 min).** A connects and picks one Doc, Sheet and Slides file, one Word file and one PDF | Google's picker opens. Only the picked files appear, and nothing is linked without the terms | Everything below waits |
| 2 | A opens the three Google files in Aulora | Text, cells and slides as in Google | `drive.file` doesn't allow the editors' APIs for picked files. We need another plan |
| **3** | **Docs (15 min).** A types, makes a list and a table row in Aulora | It is in Google within seconds. Nothing odd is to be seen there, and undo works | Tell us the step |
| 4 | A and B change different paragraphs, then the same words, at the same time | Both are in. For the same words Aulora shows the paragraph to look at | How Google merges is a guess of ours |
| **5** | **Sheets (15 min).** A writes `=1+1` as text, a formula, a date, a colour, and adds a row | As typed: the text stays text | Tell us the cell |
| 6 | B changes a cell that A has open, then A changes it | Aulora writes nothing and says that it changed | Serious: stop using Sheets |
| 7 | We send an edit with a number that is there already (a script, 2 min) | Google refuses all of it | Nothing breaks. We wait for two minutes in any case |
| 8 | B edits, and we look at the file's time in Drive | It moves within seconds | Changes by others are noticed late |
| **9** | **Slides (10 min).** A types, moves and turns a shape, adds and moves a slide | As in Aulora, to about a tenth of a point. Animations and design stay | Tell us the shape |
| 10 | B types in the same presentation all the time while A saves | A's edit gets in, or Aulora says that others are writing. Nothing of B's is lost | Serious: stop using Slides |
| **11** | **A lost answer (10 min, with us).** We cut the connection during an edit of each kind and send it again | Each edit is there once. Or Aulora says that it can't tell, and sends nothing | Serious: tell us at once |
| **12** | **Copies (5 min).** A makes a Word copy of the Doc, changes the Doc, and fetches it again | A new version. Above 10 MB Google refuses, and Aulora says so | |
| **13** | **Linked files (30 min).** A links the Word file and the PDF, in My Drive and on the shared drive. Both sides save in turn, then at once | Each version arrives once. Two at once wait as a conflict | Serious: stop linking |
| 14 | A disconnects, connects again and picks again | Everything stops at once. Nothing goes on before it is picked again | Serious |

**Afterwards, with scripts and some days of waiting:** the [measurements for linked files](../../rust/files/sync/google/README.md#owed-live),
such as limits, delays and uploads that break off, and the picker's 40 cases on eight kinds of devices.
