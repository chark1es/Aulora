# Files on this computer

`aulora-local-files` is what the sections of the desktop app share for files on disk. It blocks, so run it on the
background executor. The phones have their own way, with copies.

**Owner:** the desktop worker.

| Call | What it does |
| --- | --- |
| `disk::pick(path)` | Looks at a file that someone chose, dropped or pasted, or says in words why it can't be sent |
| `disk::read(source, variant, range)` | Any part of it, or of its small picture. Nothing once it is another file |
| `disk::Save::begin(target)` | Saves to a place that someone chose in a dialog, which has asked about a file that is there |
| `disk::Save::beside(folder, name)` | Saves into a folder under a name that is still free. The name can come from anyone |
| `picture::small`, `drawn`, `is_picture` | A small picture to send along, and what a window draws |

A file is never copied to send it. `Picked::source` names it with the time of its last change, and finds it again after
a restart. A file that has changed is another file, so its parts never end up in one upload.

A saved file gets its name only once all of it is there. If the `Save` is dropped before, nothing is left over.
