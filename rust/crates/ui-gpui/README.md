# aulora-ui-gpui

The desktop shell: windows, panes, tabs, the rail, Jump, menus and the sample
screens. The binary in [`apps/desktop`](../../apps/desktop/src/main.rs) adds what belongs to
the operating system, such as the tray and links.

## Adding a feature

Meetings, Board, Notes, GitHub, Calendar, Drive, settings and administration are
each one module. A feature registers itself once and gets tabs, splits, detached
windows, links, Jump, reopening closed tabs and restart from the shell. No shared
`match` needs a new arm.

```rust
use aulora_ui_gpui::features::{Feature, Host, Manifest, Screen, register};
use aulora_workspace::{Restore, Route};

pub struct Board { /* a client or a model shared by all of its tabs */ }

impl Feature for Board {
    fn manifest(&self) -> Manifest {
        Manifest { id: "board", name: "Board", glyph: "board" }
    }
    // Refuse kinds of object this feature doesn't have.
    fn title(&self, route: &Route) -> Option<SharedString> {
        match route.kind() {
            None => Some("Board".into()),
            Some("card") => Some("Loading…".into()),
            Some(_) => None,
        }
    }
    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> { /* … */ }
}

// After `aulora_ui_gpui::init`, before the first window opens.
register(Board { /* … */ });
```

- **Routes.** Every durable object has one [`Route`](../workspace/src/route.rs):
  `feature` for the home, or `feature/kind/id`, as in `board/card/7`. The same
  route is the tab's identity, its entry in the saved layout and its link,
  `aulora://open/<server>/board/card/7?at=<place>`. IDs use letters, digits and
  `-._~`.
- **Replacing a sample.** A feature with the ID `chat`, `meetings`, `board`,
  `notes`, `github`, `calendar` or `drive` takes over that rail tile. The sample
  and its records then disappear from Jump and search, and the feature's
  destinations take their place. Any other ID appears in Jump only.
- **Jump and search.** `Feature::destinations` adds the objects of one server to Jump and
  to the search field in the title bar. With `Feature::results` and `Feature::search` that
  field also hands its phrase to the feature, on a real server, and then opens the page with
  the results. `Host::open_at` opens an object at a place, such as a result.
- **Calls.** The app that runs a call says so with `Shell::show_call`, every second and in any window: all of
  them show it, and the tray and the menus follow. Mute, Deafen and Leave come back as a `CallRequest` event
  of the shell where they were chosen, also from the tray without a window. The shell changes nothing by itself.
- **Something urgent,** such as someone who calls, goes into the view that the app gave each window with
  `Shell::set_float`. It lies over the corner, also while a window is covered, and takes no focus.
- **Space** belongs to push-to-talk while a `Call` says so, in the whole window and before any screen sees it. It stays
  a space in every field, because those have the key context `Typing`: give it to a field of your own too.
- **While the shell calls you,** it is being changed: in `Feature::open` and `Feature::search`, and in
  `Screen::show`, `find` and `restore_draft`. `Host::server`, `colors` and `link` work there, and so does the
  account of `aulora-feature`. Titles, requests and announcements follow right after. Only `Host::is_shown` can't be
  answered: a debug build panics and names the feature, and a release says false. Ask that while drawing.
- **Restart.** `Feature::restore` says whether a tab reopens on the same object,
  on the feature's home (the default), or not at all. The file with the open tabs
  isn't sealed, so `Restore::Reopen` is only for routes whose ID tells nothing by
  itself, such as one that the server made. The name of a repository does, and so
  would an address or a date of birth. Signing out and losing the workspace take a
  server's tabs out of that file. A tab that moves to
  another window keeps its object either way. Rights can change while
  the app is closed, so the server must be asked again before a screen shows
  anything. If the reader may not see an object, show the same screen as for one
  that doesn't exist.
- **Places.** `Screen::anchor` returns the ID of a place to come back to, such as
  the top row. It is written to disk, so return an ID and never content.
- **What is in front.** `Shell::in_front` says what someone sees in a window, so that no notice comes for it. If a
  screen shows a part of its object, such as a thread, `Screen::within` names it, or says that something covers it all.
- **Unsaved work.** Every feature that takes input follows this contract:
  1. `Screen::unsaved` says whether the screen holds work that is nowhere else.
     The shell then asks before the screen is closed or replaced, and the app
     before it ends. If the feature keeps its drafts elsewhere, return `false`.
  2. `Screen::revision` changes with every change to that work. An answer to
     "Discard?" counts only for the work that the question was about. Return 0 if
     `draft` has everything, or if there is never any work.
  3. `Screen::draft` returns all of that work in one string, in any format. When
     the tab moves to another window, or its window comes back from the tray, the
     new screen gets it through `Screen::restore_draft`. It never goes to disk.
  4. The new screen confirms: right after `restore_draft`, its own `draft` must
     return the same string. Only then does the old screen go. If it doesn't, a
     tab that was moving stays where it was. A window from the tray has no old one
     to go back to. So it shows `Screen::draft_in_words` until someone has copied
     or discarded that, and the app doesn't quit before.
  5. A screen that says `unsaved` without a `draft` can't move. The shell refuses,
     and closing its window asks, even if the app goes on in the tray. After
     "Discard" the work is gone, and nobody asks again.
- **Work on its way.** A change that waits for the server's answer belongs to the feature and not to a tab, so closing
  the tab loses nothing. `Feature::busy` says so in one sentence, and the app asks before it ends and before someone
  signs out.
- **Late answers.** A `Host` belongs to one screen. `set_title`, `open` and `close`
  do nothing once the tab shows another one, also on the same route.
- **Two tabs on one object** call `Feature::open` twice. Keep the object in one
  model that both views read, and selection, scroll and carets in the view.
- **Theme and text size.** Take colors from `Host::colors` and lengths from the
  crate's `s`, `fs` and `d`, or from GPUI's rem-based helpers such as `gap_2`.
  Plain `px` doesn't follow the reader's text size.
- **Accessibility.** Give every control a role, a name and an ID that stays the same
  between frames: `.stable(host.control_id("send"))`. The ID includes the tab,
  because one screen can be open twice side by side. The tests fail for a control
  without an ID and for an ID that is on screen twice.
  `apps/desktop/clickable.py` finds whatever can be pressed and has no role, no name or no way to it with the keyboard.
  If something is only for a mouse, say what the keyboard has instead in a comment that begins with "Mouse only:".

- **When something with the keyboard goes,** such as a button that was pressed, the shell gives the keyboard to the
  nearest thing around it that can have it, or else to the screen. So track `Screen::focus_handle` on what is always
  there, like the page.

- **Text fields.** Use [`Field`](src/fields.rs) for a line, for text over several
  lines, for a document and for a password. It brings the keys, the input
  method, the label and the accessibility. Keep it in the screen, and give it an ID from `Host::control_id`.

[The tests](src/features/tests.rs) contain a complete feature.

### Data of a server

This crate knows no network and no account. [`aulora-feature`](../feature/README.md) does, and gives a `Host`
its account:

```rust,ignore
use aulora_feature::HostAccount as _;

fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
    // Nothing on a server that nobody is signed in to any more.
    let model = host.account(cx).map(|access| {
        let own = access.clone();
        access.share("boards", cx, move |cx| Boards::new(own, cx))
    });
    // …
}
```

From there on a model follows streams, asks questions, changes things and uses the account's store. That
README has the whole contract, an example, and an account for tests.

## Sample and live data

Two boundaries separate the samples from a server, so features can go live one at
a time:

- **[`profile`](src/profile.rs)** holds what the frame shows: the account, its
  servers and their badges. A client calls `Shell::set_profile`, and every window
  follows. Servers can come, go and change places: everything is kept by ID, and
  what belongs to a server that goes is forgotten at once. Ask about
  `Shell::unsaved_on` before someone signs out. A server marked `live` never shows
  a sample screen. A feature that
  isn't registered says there that it isn't available yet. `Server::account` is who
  is signed in there.
- **Nobody is signed in** after `Shell::leave_sample`, until a profile has servers.
  A window has nothing to show then, so cover it: `Shell::set_cover` puts a view over
  everything, and nothing reaches what is behind it. [`kit`](src/kit.rs) and
  [`Field`](src/fields.rs) have the parts for such a page. The menus ask the app to add
  a server or to sign out with an `AccountRequest`.
- **A registered feature** brings its own data for its screens.

Sample servers keep their sample screens for as long as a feature isn't registered.

## Long lists

[`rows`](src/rows.rs) draws conversations. The work of a frame depends on the rows
in view and not on the length of the list, and the tests count rows to keep it so
at 100,000 messages. Give each row a `RowKey` with the message's ID, and call
`revise` when its content changes. Heights are remembered by ID, revision, width
and text size. Look for text in one with `lookup`'s `Scan`, off the main thread.

`aulora-desktop --trace --long-chat` times the frames of 100,000 messages of mixed
height while they scroll, the panes resize and Find looks for something else every
second. The registered `--trace` runs keep their 1,000 messages. Nobody has run the
long one on the reference computers yet.

## Commands

[`aulora-workspace`](../workspace/src/commands.rs) has the one table of shortcuts.
Dispatch, Jump, menus and settings read it. To add a command, add a row there and
an arm to `Shell::run`.

## Diagnostics

`diagnostics::record` adds to a log of 200 entries that stays in memory. Say what
failed in general terms. Never pass it message text, names or credentials.
Redaction is a second line of defence, not a reason to log more.
