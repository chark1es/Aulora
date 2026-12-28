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
| `disk::look(path)`, `folder::walk(path)` | The same as `pick` without a look inside, for one file or for a whole folder |
| `download::{place, write, written, forget}` | A download part by part, which goes on after a restart |
| `picture::small`, `drawn`, `is_picture` | A small picture to send along, and what a window draws |

A file is never copied to send it. `Picked::source` names it with its size and the time of its last change, and finds
it again after a restart. A file that has changed is another file, so its parts never end up in one upload.

A saved file gets its name only once all of it is there. If the `Save` is dropped before, nothing is left over. Use
`download` instead for what has to go on later: its unfinished part stays beside the target, as `<name>.aulora-part`,
and nothing that is there is ever replaced.
