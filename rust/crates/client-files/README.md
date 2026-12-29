# File rules for clients

What every client has to decide in the same way about files: the desktop, the web, iOS and Android. Functions and
small state over the wire types of [`aulora-api`](../api/src/files.rs): no network, no storage, no views and no clock.
The caller passes in the time and new IDs, sends the requests, and gives back every answer, also a missing one.

| Module | What it decides |
| --- | --- |
| [`shelf`](src/shelf.rs) | Which lists there are, what is in one, and what an event changes in it |
| [`rights`](src/rights.rs) | What the menu of a file offers, and why not. The server checks again |
| [`viewer`](src/viewer.rs) | With what a file is shown, whether it can be changed there, and what to say if not |
| [`view`](src/view.rs) | Fetching what a file or a Google document holds, part after part |
| [`pages`](src/pages.rs) | The pages of a PDF that the server draws: which are in view, and which pictures to load |
| [`upload`](src/upload.rs) | An upload in parts, with its pauses. Also for messages, cards and profiles |
| [`making`](src/making.rs) | Which format a chosen file has, whether it can replace another, what "New" offers, and names for the files of a whole folder |
| [`words`](src/words.rs) | The name, the size and the shape of a file, as they are shown. None of them is believed |
| [`sharing`](src/sharing.rs) | Whether somebody new could read a picture, a film or the like after a change, and what to ask before that |
| [`history`](src/history.rs) | Versions, and what can be done with each |
| [`steps`](src/steps.rs) | Going back and forth through one's own changes, without taking away anybody else's |
| [`conflict`](src/conflict.rs) | Two versions that wait for a decision |
| [`link`](src/link.rs) | How a link to Google Drive stands, and what somebody can do about it |
| [`save`](src/save.rs) | One change of content that has to arrive once |
| [`session`](src/session.rs) | An open editor: what isn't saved, and what to do when others were faster |
| [`trouble`](src/trouble.rs) | What a failure means for something that has to get there in the end |

No module uses `save` or `session`, so a client that only reads doesn't carry them.

## A list

1. Make a `Files` from the first page, and follow the stream that `stream` names. `Recent` has none: tell it about the
   events of all the others.
2. Give each event `file` to `changed`. Then ask what `ask` says until it is `None`. Give the answer to `seen`, or
   to `replace` for a whole list. A file that isn't found is `seen(id, None)`. Any other failure goes to `failed`.
3. `more` asks for the next page, and `join` takes it.

## An upload

1. Send `Start` yourself, and make a `Record` from its answer. Keep the record, and write it down again after each part.
2. Send what `next` says until it is `None`. It names bytes by where they are, and never holds any. Give each answer to
   `arrived`, `progress`, `finished` or `failed`.
3. After a restart, `Record::matches` says whether a file that is picked again is the same one. Then `resume` asks the
   server first what it has.

## An editor

1. Make a `Session` for the version that is shown, and `push` every step. Each counts places as the one before it left
   them.
2. Write down `draft` whenever something changed, and before a request leaves. It holds what was typed: it belongs into
   the sealed store, and goes with the account and with access.
3. `next` gives one request at a time. What is typed meanwhile waits.
4. After an answer, `stop` says whether the client or the person has something to do. Until `resume` nothing leaves, and
   `unsaved` has everything that was typed.

**When others' changes are in the document**, the places of the waiting steps are no longer right. Nobody but the editor
knows where they are now. If it can't tell for a step, it shows the step to the person. It never guesses.

## Before others can read a picture or a film

A picture, a film and a sound can say where they were taken. So can a file that nothing here shows, such as a HEIC. For
one that is here already, the server looks at it:

1. If `sharing::is_looked_at` and `sharing::opens` say so for the change, send `GetTells` first, and change nothing yet.
2. Give the answer to `sharing::ask`. `None` means that the change can go. Else ask the person.
3. Send `Told::versions` with the change. The server lets nobody new read a version that nobody has looked at, so if
   somebody has saved another one meanwhile, also one beside the current one, it refuses and you begin again.
4. `Take::AsItIs` is the change itself. `Take::Clean` is `CopyClean` instead of it: a second file, and the first one stays
   where it is. Say so. If the file has a newer version than `Told::revision` by then, begin again.
5. If nobody could look, change nothing and say why.

`Share`, `CopyClean` and "keep both" name all people at once. They also carry `seen`: who had the file by name in the list
that the person changed. If that is another list by now, the server refuses it, because the new one would give access back
to whoever has just lost it.

## Rules that are written twice

These repeat something of the server's. If it changes there, change it here:

- `viewer::kind` is `aulora_plain::Kind::of`.
- `pages::WIDTHS` are those of the server's `files/pages.rs`. Another width works too, and is drawn a little larger.
- `link` knows two reasons by their words, from `files/sync/src/engine/access.rs`. If they change, the right button is
  no longer the first one, and `Resume` and `Retry` are still there.
- An editor for a spreadsheet of Google has to say in its help what [`EditGoogle`](../api/src/files.rs) asks for.
