# The desktop's settings

`aulora-settings-desktop` draws two features of the desktop app: `account`, which is one's own profile, security and
devices, and `administration`, which is the workspace and, for owners, the server.
[`aulora-settings`](../settings/README.md) decides everything, and this crate has no rule of its own.

**Owner:** the settings worker. The app calls `register` once.

| Part | What it does |
| --- | --- |
| [`lib.rs`](src/lib.rs) | The features, and the address of each page, such as `administration/role/7` |
| [`model.rs`](src/model.rs) | The settings of one account, shared by all tabs and windows |
| [`view.rs`](src/view.rs) | A tab: the list of pages, one page, its fields, the keyboard and the question for a password |
| [`form.rs`](src/form.rs) | What a page is made of. Every control gets its ID, role and name here |
| [`pages.rs`](src/pages.rs), `pages/` | What is on each page |

- **A tab goes from page to page.** Its place is the page, so it is there again after a restart.
- **Something that isn't possible is still there,** with the reason below it.
- **Unsaved texts belong to the model.** Closing a tab loses them only if it is the last one with settings of that
  account, and only then the shell asks.
- **A tab outlives a session.** Once its person has signed in again, the same page goes on with the model of the new
  account. What wasn't saved is offered for copying, and isn't in the fields any more.
- **Whoever deploys a bot reads first what is different.** An AI client can write a revision and never deploy it.
  Such a page compares it with the one that runs, and shows long code in parts.
- **Pictures of people and the logo** come from [`aulora-desktop-people`](../desktop-people/README.md), which loads and
  draws them safely. A page only says whom it shows, with `Form::face`. A name or other words stand beside each picture,
  because screen readers pass over it.
- **A field for a password or a token** is emptied as soon as it was used.

Whole screens are tested in [the app](../../apps/desktop/src/settings_tests.rs), and everything below them in
`aulora-settings`.

## Not in here yet

- GitHub, Google Calendar and Google Drive are connected in a package of their own.
