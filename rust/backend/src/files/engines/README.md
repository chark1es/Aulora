# The document engines in the server

[`documents`](../../../../files/documents/README.md), [`pdf`](../../../../files/pdf/README.md) and
[`plain`](../../../../files/plain/README.md), connected to the server's [`Editor`](../edit.rs).

| File | What is in it |
| --- | --- |
| [`process.rs`](process.rs) | Starts a worker, gives it the files and ends it, whatever happens |
| [`places.rs`](places.rs) | How much memory the workers get, and who waits |
| [`worker.rs`](worker.rs) | The worker's side |
| [`guard.rs`](guard.rs) | What a worker gives up first, and how an operator learns of it |
| [`view.rs`](view.rs) | What a file holds, in the wire's words and in parts |
| [`change.rs`](change.rs) | Edits, one step after another |
| [`fit`](fit/mod.rs) | Whether an edit means the same in a later version, and where |

## A process of its own for every request

Files come from people, and some will break an engine. The engines are safe Rust with limits of their
own, but two things can't be caught inside a server: a stack overflow or an allocation that fails ends
the whole process, and a loop that never ends can't be stopped from outside its thread. So the server
starts its own program again, with the argument `document-worker`, for each view and each edit:

- It gets **no settings**: no keys, no address of the database, no credentials of the storage. The files
  come in over a pipe and the answer goes out over another.
- It may use a limited amount of memory and 30 seconds. On Linux the system enforces the memory and the
  computing time, and that it writes no file and leaves no core dump. Everywhere the server ends it when
  its time is up.
- Whatever happens to it, the request gets a refusal in words and the server goes on.
- What it prints about a failure is thrown away, since it could quote the file.

Starting a process costs time for each request, which nobody has measured yet. A pool of workers would
save it, and let one person's file live on next to another's.

## What a worker gives up

Before it reads the first byte, a worker on Linux closes itself for good:

- **No new privileges**, so no program could give it any.
- **Landlock** takes away every file, and connections and signals as far as the kernel knows them.
- **A seccomp filter** has a short list of system calls: reading and writing what is open, memory, time
  and the end. Any other, such as opening a file, connecting, starting a program or reaching another
  process, **ends the worker**, and the request fails. An error instead could be overlooked, and a
  document could come back with something missing. It is there on x86-64 and ARM64.

A kernel that lacks one of them doesn't stop the worker. It goes on with the rest, and the server says so
once when it starts. `examine_workers` starts a worker for that and says what holds. Each worker has tried
to open a file and a connection, so the answer isn't what was set up but what works. `aulora doctor`
and the owners' overview show it too.

With Landlock alone, an attempt to open something fails and the worker goes on. The engines have no code
that opens anything, and the tests with the filter would end if a library of theirs tried.

If a worker is ended for a forbidden call, the server's log says so. After an update of a library or of the
C library that can mean that the list in [`guard.rs`](guard.rs) needs one more.

What is left is the processor and the memory it was given, and the answer: a file that took over an engine
could still give a wrong view of itself. macOS and Windows have none of this.

## Memory

All workers together get **half of the machine's memory**, or of what the container may use, and never
more than 2 GiB. The processes that [draw pages of a PDF](../README.md#pages-of-a-pdf) take theirs from the same.
One worker gets at most 1 GiB. So with 4 GB two run at once, whatever they read.

A smaller server divides the half: with 2 GB, two small files are read at once with about 500 MiB each. A
file that is large gets all of it and runs alone, and so does one that broke with its share, in a second
try. A picture always does. It waits until the others are done, and nobody who came later goes first. Who has waited for a
minute is told that the server is busy, and can ask again. A process that draws pages keeps its memory while
its file is open, up to a minute after the last page. If anybody waits, it ends as soon as it isn't drawing.

| Setting | Meaning | Default |
| --- | --- | --- |
| `DOCUMENT_MEMORY_MB` | Memory of all workers and of the processes that draw pages, together, from 128 to 2048 | Half of the machine's |
| `DOCUMENT_SECONDS` | Time for one request, at least 1 | 30 |
| `DOCUMENT_WORKER` | The program to start, with the arguments that `aulora` would get | This one |

macOS and Windows have no limit for the memory, only the time and the engines' own limits.

## Steps

An engine takes changes that all count places in the same version, and a change of the structure only by
itself. A client's edits each count from what the one before left. So they are made in steps: typing in
different paragraphs or cells is one, and everything else a step of its own. An edit has at most 100 of
them, because each writes the file anew and checks it.

## What a later version does to a place

If somebody else has saved since, an edit is only made to their version if it certainly means the same place and the
same thing there. Otherwise the answer is `Moved`, with the reason, and the app keeps what was typed. Three questions:

1. **Where is it now?** Something that others look like is never guessed at.
2. **What would be overwritten or removed?** That has to be as the person saw it.
3. **What does it name elsewhere?** Nothing that a formula can read may have changed at all, and nothing
   else that changes its result, such as a hidden row: see `unchanged` in [`fit/book.rs`](fit/book.rs). Whether a place still holds the same row is a guess there, and a wrong one gives a wrong
   number.

| What | Is found again if |
| --- | --- |
| A paragraph | its text is there once, or as many paragraphs as before are between two whose texts are |
| A cell of a table in Word | the table has as many rows and columns, and none of them moved; or its text is there once |
| A table | it holds the same |
| A slide | the presentation has the same number for it, and PowerPoint's own mark if there is one, and any of its words are still there. A new slide here gets a number by chance, so none comes back |
| A shape | its number, its kind and its name are the same, and no other has that number |
| A cell, row or column | all rows and columns of the sheet are where they were. One that was changed doesn't look like another before or after. Nothing that stood once in its column or row stands in another one now. If other rows hold something than before, no two may be alike, and the last one is the very same and holds something besides formulas. A formula counts as it is written. The sheet has the same name and number, and anything of it is still there |
| A new sheet or a moved one, and a moved slide | nobody added, moved, renamed or removed one |
| Text and rows of a CSV file | its lines are the same. Lines are compared, so a change elsewhere in the same line counts. What is put in needs an unchanged line that it belongs to, and nothing is put behind a last line without a break that somebody else has added |
| A column of a CSV file | nobody changed anything at all, since it goes through every row |
| A mark in a PDF | the page shows the same but for its marks. What is filled in its fields counts |
| A picture | never |

If there was something and none of it is left, nothing is found. [The gate document](../../../../../docs/rust-redesign/documents-gate.md#two-at-once-what-is-compared)
lists every kind of change with what is compared and its test.

The engine then compares what the edit says it saw, as for every other edit.

**One version made of two** goes through the same questions. The edits are made for one side of a conflict and take over
what the other side has, so the worker gets both. In a workbook everything that a formula
reads that comes along has to be in the new version as it was in its own. One that stays and reads a changed sheet, also
through other formulas, has to read the same places by the same names in both.
