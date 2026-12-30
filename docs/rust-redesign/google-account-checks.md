# To try with real Google accounts

Everything so far ran against stand-ins written from Google's documentation. This is **the one list** for the desktop app,
the browser and phones, so that nobody has to sit down twice. It also has what the plan asks for at
[checkpoint C](architecture.md#m0-work-packages).

**It takes about three and a half hours with two people**, or two halves: parts 1 to 3, then 4 to 6. If a step fails,
finish its part and stop there, unless it says "serious". Note the step and the words on the screen, and never a token or
an address with one in it.

## Before you begin

| | |
| --- | --- |
| **Two test accounts** without private files | A connects Aulora. B is "somebody else" |
| **A shared drive** that both can use | Needs a Google Workspace |
| **A Google Cloud project of its own** | With the Drive, Docs, Sheets and Slides APIs, and only the scope `drive.file` |
| **A test server** | With `GOOGLE_DRIVE_CLIENT_ID` and `GOOGLE_DRIVE_CLIENT_SECRET`, and Calendar connected for A |
| **Devices** | The desktop app on the systems that you have, Chrome, Firefox and Safari, an iPhone and an Android phone. The browser on a phone counts as a device of its own |
| **In A's Drive** | A Word file, a PDF, a Google Doc, a Sheet and a presentation. The Word file and the PDF once more on the shared drive |

## 1. Connecting and picking · 45 min

| # | Where | Try | Expect | If not |
| --- | --- | --- | --- | --- |
| 1 | Browser | Open "Files" before anything is connected | No "Google Drive" in the lists | |
| **2** | Desktop | A connects Google Drive and picks **one** file | Google asks for the files that you pick, and for no others. Only that one is there afterwards, and nothing is linked. In the browser, "Google Drive" is among the lists under "Files" at once, without a reload | Everything below waits |
| 3 | Desktop | Pick more: the Doc, the Sheet, the presentation and the PDF at once | Exactly these, once each | |
| 4 | Desktop | Begin again, and cancel on Google's page | It says so, and nothing has changed | |
| 5 | Desktop | Connect again and choose **B's** account on Google's page | Aulora refuses it, and A's connection goes on | Serious |
| 6 | Desktop | Open the address of Google's answer a second time, from the browser's history | It says that this has ended. Nothing is connected or picked by it | Serious |
| **7** | **Every other device and browser** | Steps 2 to 6. After Google's page, go back to the app by hand on a phone | The same. That makes the plan's 40 cases on eight kinds of devices | Tell us which device |

## 2. Google's own documents · 60 min

| # | Where | Try | Expect | If not |
| --- | --- | --- | --- | --- |
| **8** | Desktop | A opens the Doc, the Sheet and the presentation | Text, cells and slides as in Google | `drive.file` doesn't allow the editors' APIs for picked files. We need another plan |
| 9 | Browser, phone | The same, to read. Then B changes the Doc while it is open there | Colors and fonts can differ, and it says so. The new text comes by itself | |
| **10** | Desktop | **Docs.** A types, makes a list and a table row, and types on without a pause | In Google within seconds, and undo works there. Nobody else is there, so nothing asks A to look again | Tell us the step. If it asks after every save, Google names a revision otherwise than it says |
| 11 | Desktop | A and B change different paragraphs, then the same words, at the same time. Then A types over a sentence while B adds a word inside it | Both are in. For the same words Aulora shows the paragraph to look at. B's word isn't gone without a trace | How Google merges is a guess of ours. If B's word is lost, typing over words has to ask for the exact revision too |
| **12** | Desktop | **Sheets.** `=1+1` as text, a formula, a date, a color, a new row | As typed: the text stays text | Tell us the cell |
| 13 | Desktop | B changes a cell that A has open, then A changes it | Aulora writes nothing and says that it changed | Serious: stop using Sheets |
| 14 | Script, 2 min | We send an edit with a number that is there already | Google refuses all of it | Nothing breaks. We wait for two minutes in any case |
| **15** | Desktop | **Slides.** A types, moves and turns a shape, adds and moves a slide, without a pause | As in Aulora, to about a tenth of a point. Animations and design stay. Nothing asks A to look again | Tell us the shape |
| 16 | Desktop | B types in the same presentation all the time while A saves | A's edit gets in, or Aulora says that others are writing. Nothing of B's is lost | Serious: stop using Slides |
| 17 | Drive | B edits, and we look at the file's time in Drive | It moves within seconds | Changes by others are noticed late |
| 18 | Desktop | A makes a Word copy of the Doc, changes the Doc, and fetches it again | A new version. Above 10 MB Google refuses, and Aulora says so | |

## 3. A lost answer · 10 min, with us

| # | Where | Try | Expect | If not |
| --- | --- | --- | --- | --- |
| **19** | Desktop | We cut the connection during an edit of each kind, and connect again | Each edit is there once. Or Aulora says that it can't tell, and sends nothing | Serious: tell us at once |

## 4. Linked files · 45 min

First in My Drive, then once more on the shared drive.

| # | Where | Try | Expect | If not |
| --- | --- | --- | --- | --- |
| **20** | Desktop | Link the Word file | The terms, and how many versions Google has, stand there before the button works. The file opens and says that it is linked | |
| 21 | Browser | Link the PDF | The same | |
| **22** | Drive, desktop | Both sides save in turn, three times each | Each version arrives once, within minutes and without a reload. "Versions" has all of them | Serious: stop linking |
| **23** | Drive, desktop | Both sides save within a few seconds | A decision is needed. Google has a second file, "… (Aulora conflict)". Both can be saved to disk | Serious: stop linking |
| 24 | Desktop | Decide | Both sides are the same again, and the browser says so too | |
| 25 | Drive | Look at who can see the second file | Exactly those who see the first one. Share the first one with somebody, and take that away again: the second one follows within 90 minutes | Serious |
| 26 | Desktop | Somebody new comes into the private channel of a linked file | Nothing goes to Google before A agrees | Serious |
| **31** | Desktop, Drive | Last of all, end the link of the PDF. Then save it on both sides | Before that you read what it does. Afterwards each side keeps its own, and nothing arrives on the other one | Serious |

## 5. Disconnecting · 15 min

| # | Where | Try | Expect | If not |
| --- | --- | --- | --- | --- |
| **27** | Desktop, browser | Save a linked file, and disconnect at once | It names every linked file first. Then everything stops. In Google nothing is gone, and the file is still here with its versions. In a browser that is open meanwhile, "Google Drive" goes away from the lists without a reload, and the file says that its link has ended | Serious |
| 28 | Both | Look at Calendar, and sign in with Google again | Both still work | Revoking ends too much |
| **29** | Browser | Connect the same account again | Nothing goes on before it is picked again | Serious |
| 30 | Desktop | Pick **another** file, and then the right one | Only the right one goes on, and both sides are compared first | |

## 6. What you leave with us · 10 min

Leave both accounts connected on the test server. **You don't have to be there for the rest,** which runs by scripts and
over some days:

| What | Demanded by |
| --- | --- |
| Ten saves by B during ten uploads by A, on each kind of drive. Aulora has to find and keep all ten by itself. This, the next two and the 1,000 files are [one command](../../rust/files/sync/google/README.md#with-real-accounts) | Checkpoint C, 10 of 10 |
| The file in Drive stays as it is until the last part of an upload, and how long the last check and the upload lie apart, by size | D16 |
| The eight kinds of failures, one at a time | Checkpoint C, 8 of 8 |
| No new pins from reading alone. At 200 pins, what Google answers | D17 |
| Calls for old versions on a shared drive, and whether Changes shows picked and app-made files | [A10 and the other open points](../../rust/files/sync/google/README.md#owed-live) |
| 1,000 linked files, limits, and how late changes arrive | M0f |

## Google's places for old versions

A file that is saved often on both sides uses them up. Aulora takes up to 120 of the 200 for every version that it can
still get, and [60 more](../../rust/files/sync/README.md#what-a-busy-file-costs-in-pins) only for those that its own saves
may have replaced. The person whose Google account it is reads that once, when it begins. Nothing is ever deleted from
Google's history, and nobody has to decide anything.
