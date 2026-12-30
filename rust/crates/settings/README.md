# Settings

`aulora-settings` has everything behind three groups of pages: one's own account, the workspace, and the
server for its owners. It is the same for every native client, and has no thread, clock, network, file or view.

**Owner:** the settings worker. The rules for rights are those of
[`access`](../../backend/src/access/README.md) at the server, which checks every request again.

| Part | What it does |
| --- | --- |
| [`Settings`](src/settings.rs) | One for each account. All open pages, what they asked, and what is on its way |
| [`Page`, `Filter`](src/page.rs) | The pages: what each needs, which events make it old, and who may see it |
| [`Field`](src/form.rs), [`save.rs`](src/save.rs) | Texts that aren't saved, what the server has instead, and how each is saved |
| [`acts.rs`](src/acts.rs) | A change from the click to the answer, and the password or code that the server may want first |
| [`making.rs`](src/making.rs) | What takes several steps or makes a secret: second factor, providers, invites, tokens, pictures |
| [`picture.rs`](src/picture.rs) | A picture for a profile or the logo. It can only be made without the place and the camera, by `aulora-client-clean` |
| [`words`](src/words.rs) | Rights, states and limits in words, from [`aulora-client-settings`](../client-settings/README.md) as everything else that the web decides in the same way |

## Use it

An app has one `Settings` for each account, where its `Accounts` is. Each call that changes something returns a
`Step`. Do all of it before the next call:

1. `dos` go where those of `Accounts` go.
2. `says` is for the views, in order.
3. `wake` says when to call `Settings::tick`. It replaces the last one, also with none.

After every use of `Accounts`, pass all of `Accounts::told` on to `Settings::told`. Draw the open pages again after
each step.

**A page.** Call `Settings::open` when a view shows it, and `Settings::close` when that view is gone. Two views of
one page share everything. While it is open, everything that it needs is asked for, followed and asked again.
`Settings::sees` takes the `Account` from `Accounts` and says whether this person may see it, and if not, why. Before that is certain it says `Why::Unknown`.

**Reading.** `Settings::answer` takes the same question that the server got, such as `GetSettings {}`, and
`Settings::list` one with pages, such as `Filter::directory()`. Both return a `Seen`:

- Without a `value`, show `problem`, or that it's on its way, or that there is no connection.
- If it is `old`, say from when it is, with `at`.
- If there is `more`, offer `Settings::more`.

Channels, categories, roles, names and the workspace itself are in the account's `Lists`.

**Texts.** `Settings::field` has the text of a `Field`, whether it is `changed`, and what somebody else made of it
`meanwhile`. Call `Settings::write` for each change and `Settings::save` for the button. If somebody else changed the
same field, nothing is saved before the person chooses: `Settings::undo` takes the other text and
`Settings::insist` keeps theirs. Rights are different. They are put together one by one, so two people can change
one role at the same time.

**Everything else** is `Settings::change` with a command, or a function of its own if it has a secret or several steps.
Ask `Rights` first, and show `Why::message` where the action would be. `Settings::is_busy` and `Settings::is_doing` say
what is on its way, and `Settings::problem` why the last change didn't work.

**Proofs.** After `Say::Prove`, `Settings::proof` has what the dialog needs. `Settings::confirm` takes the password or
code, and then what waited goes on by itself. `Settings::dismiss_proof` gives it up.

**Shown once.** After `Say::Reveal`, `Settings::revealed` has a link, a token or backup codes, and
`Settings::enrolling` the key for an authenticator app. They go when the page is closed.

**When the app ends.** Keep `Settings::keep` for each page with changes, and give it to `Settings::restore`,
also if it could be read only later: a text typed meanwhile then stands beside the older one. A phone also
keeps `Settings::visit` in its secure storage while the browser is in front.

## What it holds to

- A change is never sent later than the person expects. Without a connection it isn't sent at all, and says so.
  One that had left when the connection broke is repeated under its own ID.
- If nobody answered, it says that the change may have worked, and asks how things are.
- A password, code, token or key is a `Secret` from the field to the request. None of them is a `Field`, so none can
  get into a draft.
- When a right is gone, its pages are empty at once, and `Say::Lost` hands over the words that weren't saved. Offer
  them for copying, once.
- An answer from before the last change says nothing about that change, and a late one brings nothing back.
- A longer list stays as long as it was when it is asked for again.

## Elsewhere

- GitHub, Google Calendar and Google Drive are connected in a package of their own. Here are only the providers
  that sign someone in.
- The server has no requests to join. Someone without an invite gets in through the list of addresses on
  `Page::Invites`.
- Phones leave out everything about the server, bots and webhooks, as
  [the release matrix](../../../docs/rust-redesign/feature-audit.md#platform-release-matrix) says. They don't open
  those pages.
