# The document engines in the server

[`documents`](../../../../files/documents/README.md), [`pdf`](../../../../files/pdf/README.md) and
[`plain`](../../../../files/plain/README.md), connected to the server's [`Editor`](../edit.rs).

| File | What is in it |
| --- | --- |
| [`process.rs`](process.rs) | Starts a worker, gives it the files and ends it, whatever happens |
| [`places.rs`](places.rs) | How much memory the workers get, and who waits |
| [`worker.rs`](worker.rs) | The worker's side, and its limits |
| [`view.rs`](view.rs) | What a file holds, in the wire's words and in parts |
| [`change.rs`](change.rs) | Edits, one step after another |
| [`fit.rs`](fit.rs) | Where a place of one version is in a later one |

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

**It isn't a sandbox.** The worker runs as the same user and could open connections and read files. That
needs a hole in safe Rust or in one of its libraries first. Whoever wants more can point
`DOCUMENT_WORKER` to a program that sets up a sandbox and then starts `aulora document-worker` with the
arguments it got.

## Memory

All workers together get **half of the machine's memory**, or of what the container may use, and never
more than 2 GiB. One worker gets at most 1 GiB. So with 4 GB two run at once, whatever they read.

A smaller server divides the half: with 2 GB, two small files are read at once with about 500 MiB each. A
file that is large gets all of it and runs alone, and so does one that broke with its share, in a second
try. It waits until the others are done, and nobody who came later goes first. Who has waited for a
minute is told that the server is busy, and can ask again.

| Setting | Meaning | Default |
| --- | --- | --- |
| `DOCUMENT_MEMORY_MB` | Memory of all workers together, from 128 to 2048 | Half of the machine's |
| `DOCUMENT_SECONDS` | Time for one request, at least 1 | 30 |
| `DOCUMENT_WORKER` | The program to start | This one |

macOS and Windows have no limit for the memory, only the time and the engines' own limits.

## Steps

An engine takes changes that all count places in the same version, and a change of the structure only by
itself. A client's edits each count from what the one before left. So they are made in steps: typing in
different paragraphs or cells is one, and everything else a step of its own. An edit has at most 100 of
them, because each writes the file anew and checks it.

## What a later version does to a place

| What | Is found again if |
| --- | --- |
| A paragraph | its text is the same, and so is its order among those that stayed |
| A table | it holds the same |
| A slide | it is the same, or it was changed between two that are the same. To remove one, nothing in it may have changed |
| A cell, row or column | no row or column of its sheet has shifted, as far as what they hold can tell |
| A new sheet or a moved one | nobody added, moved, renamed or removed one |
| Text | nobody changed those characters. Lines are compared, so a change elsewhere in the same line counts |
| A mark in a PDF | the pages are the same |
| A picture | never |

The engine then compares what the edit says it saw, as for every other edit.
