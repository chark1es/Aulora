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
to open a file and a connection, so the answer isn't what was set up but what works. `aulora doctor` shows
it too once the installer (#198) is merged: `operations::examine` has to call it. The three settings below
then also go into the operator's list, `SETTINGS.md` and both Compose files.

With Landlock alone, an attempt to open something fails and the worker goes on. The engines have no code
that opens anything, and the tests with the filter would end if a library of theirs tried.

If a worker is ended for a forbidden call, the server's log says so. After an update of a library or of the
C library that can mean that the list in [`guard.rs`](guard.rs) needs one more.

What is left is the processor and the memory it was given, and the answer: a file that took over an engine
could still give a wrong view of itself. macOS and Windows have none of this.

## Memory

All workers together get **half of the machine's memory**, or of what the container may use, and never
more than 2 GiB. One worker gets at most 1 GiB. So with 4 GB two run at once, whatever they read.

A smaller server divides the half: with 2 GB, two small files are read at once with about 500 MiB each. A
file that is large gets all of it and runs alone, and so does one that broke with its share, in a second
try. A picture always does. It waits until the others are done, and nobody who came later goes first. Who has waited for a
minute is told that the server is busy, and can ask again.

| Setting | Meaning | Default |
| --- | --- | --- |
| `DOCUMENT_MEMORY_MB` | Memory of all workers together, from 128 to 2048 | Half of the machine's |
| `DOCUMENT_SECONDS` | Time for one request, at least 1 | 30 |
| `DOCUMENT_WORKER` | The program to start, with the arguments that `aulora` would get | This one |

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
