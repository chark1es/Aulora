# Files on this computer

`aulora-local-files` is what the sections of the desktop app share for files on disk. It blocks, so run it on the
background executor. The phones have their own way, with copies.

**Owner:** the desktop worker.

| Call | What it does |
| --- | --- |
| `disk::pick(path)` | Looks at a file that someone wants to send, or says in words why it can't be sent. Takes out where it was recorded |
| `disk::read(source, variant, range)` | Any part of it, or of its small picture. Nothing once it is another file |
| `disk::Save::begin(target)` | Saves to a place that someone chose in a dialog, which has asked about a file that is there |
| `disk::Save::beside(folder, name)` | Saves into a folder under a name that is still free. The name can come from anyone |
| `disk::told(picked)` | What a file from `look` says about where it was taken, and the same file without that |
| `disk::look(path)`, `folder::walk(path)` | One file or a whole folder as it is, for a place where people keep their own |
| `download::{reserve, write, written, forget}` | A download part by part, which goes on after a restart. Each has an unfinished file of its own |
| `picture::small`, `drawn`, `turned`, `is_picture` | A small picture to send along, and what a window draws |

A file is never copied to send it. `Picked::source` names it with its size and the time of its last change, and finds
it again after a restart. A file that has changed is another file, so its parts never end up in one upload.

**Photos, films and voices** go to others without the place and the camera, as
[`aulora-client-clean`](../client-clean/README.md) plans it. The file on the disk stays as it is, and `read` leaves the
rest out while it reads. Each plan is checked once more before anything leaves. If a file can't be cleaned, `pick` says
so with `asks`. Then ask with `WARNING`, `SEND` and `REMOVE` before any of it leaves.

**A saved file says that it came from somebody else,** so Windows and macOS ask before they start it.

A saved file gets its name only once all of it is there. If the `Save` is dropped before, nothing is left over. Use
`download` instead for what has to go on later: write down the place that `reserve` gives before the first part, and the sum
that each `write` gives. The unfinished file stays beside the target, as `<name>.<32 random digits>.aulora-part`, and nothing
that is there is ever replaced.

**An unfinished file is only touched if it is surely this download's.** The place says which file was made there, by its
number on the disk and its time. The time alone says nothing: Windows gives a file the one of the file whose place it has just
taken. Some sticks number their files anew, or not at all, and then the bytes have to be those of the sum. A
file with a second name isn't written into either, because that can be the finished one. Whatever isn't sure stays where it
is, also when the download is given up. After a restart the bytes are read once more: if the computer lost its power, the disk
can have others in their place, and then the download begins again.

A finished download never takes the place of anything, also not of an empty file or of another download that is done at the
same moment. The system gives it its name in one step that fails if the name is taken, and then it gets the next number.
Where a disk can't do that, it gets a second name first. If it can't do that either, the file keeps its unfinished name with
all that is in it, and `download::told` says so, and how to rename it. So don't `forget` it then, before the person takes the
download away. Neither a part of a file nor an empty one ever has the final name.
