# What a feature gets from an account

`aulora-feature` is the contract between the desktop app and its features: boards, notes, files, settings and
everything else that shows what a server has. A feature is a crate on top of this one and of
[`aulora-ui-gpui`](../ui-gpui/README.md#adding-a-feature). It never sees a token, a socket or a thread.

**Owner:** the desktop worker. The app itself stands behind it, with
[`Backend`](src/lib.rs) in `apps/desktop/src/people/features.rs`.

```rust,ignore
use aulora_feature::{Access, HostAccount as _};

let Some(access) = host.account(cx) else { /* nobody is signed in there any more */ };
```

| Call | What it does |
| --- | --- |
| `host.account(cx)`, `account(server, cx)` | The account of a tab, or of a server's ID in the shell |
| `access.workspace(cx)` | Channels, roles, names and rights, as in `aulora-account`. `None` once the account is gone |
| `is_online`, `me`, `now`, `server_time`, `new_id` | The connection, the person, the clocks, and an ID for something new |
| `watch(cx, f)` | Calls `f` whenever any of these or `posted` may be different |
| `meet(people, cx)` | Finds out names. Then `workspace(cx)?.lists.called(person)` knows |
| `follow(stream, from, cx, f)` | Everything about one stream, in order. Dropping the subscription ends it |
| `ask(&query, cx)` | One question, as a task with the typed answer or the `Failure` |
| `change(&command, cx)` | One change, as a task. Waits for a connection, and is sent again until there is an answer. Lost if the app ends |
| `call(request, cx)` | A request that is neither, such as one with a password. Never sent twice |
| `post(stream, &command, draft, cx)` | A change that survives a crash. The task ends once this device has it |
| `order(posting, cx)` | The same for a `Posting` that a shared crate has put together |
| `posted(cx)`, `try_again`, `give_up` | What of that the server doesn't have yet, or has refused, with the reason |
| `store(work, cx)` | Runs `work` on the account's store, in the store's thread |
| `upload(start, read, cx)` | Sends a file. Observe the `Sending` for its progress, and drop it to stop |
| `put`, `fetch` | A single part of a file, in either direction |
| `notify(title, words, route, cx)` | A notice of the system, if the app shows one now. Only for what the server doesn't tell of by itself. The next start removes it: whoever still means it then sends it again |
| `take_back(route, cx)` | Takes that notice away again, for example when access to its place has ended |
| `share(object, cx, make)` | One model for all tabs and windows that show the same object |
| `hear_all`, `decide`, `accounts(cx)`, `now(cx)`, `numbered(number, cx)`, `access.server(cx)` | For what belongs to the app and not to one account, such as notices |
| `on_rest(cx, f)` | The app is about to end. Hand the store at once what still waits for a pause in the typing. The app waits for that, and for nothing later. A feature that writes drafts also has a place in the [table of the desktop](../../apps/desktop/src/unsaved.rs), which says what only the memory has after that, also when a session ends |
| `rescue(number, words, cx)` | Words of this account have no place any more, such as because access has ended. The app offers them for copying, and to nobody else |
| `run(cx, decide)`, `hear(cx, f)` | `Accounts` itself, for a crate that the phones use too |

## A model of its own

For a feature that only the desktop has, or that is small:

```rust,ignore
struct Card { text: SharedString, gone: bool, _follows: Option<Subscription> }

impl Card {
    /// All tabs on one card share it.
    fn open(access: &Access, id: &str, cx: &mut App) -> Entity<Self> {
        let (own, stream) = (access.clone(), format!("card:{id}"));
        access.share(id, cx, move |cx| Self {
            text: "".into(),
            gone: false,
            _follows: own.follow(&stream, None, cx, Self::hear),
        })
    }

    fn hear(&mut self, news: &News, cx: &mut Context<Self>) {
        match news {
            News::Snapshot { data, .. } => { /* everything that was there goes */ }
            News::Event { seq, data, .. } => { /* skip one that you have */ }
            // Only this means that access has ended. Nothing may stay on screen.
            News::Closed { .. } => (self.text, self.gone) = ("".into(), true),
            _ => {}
        }
        cx.notify();
    }
}
```

## A crate that all native apps share

Such a crate is like [`aulora-conversation`](../conversation/README.md): it gets `&mut Accounts` and what they
told, and returns a step with `dos`, work for the store, something to say, and when to wake it. This runs it:

```rust,ignore
struct Model { access: Access, boards: Boards, wake: Option<Task<()>>, _hears: Subscription }

impl Model {
    fn new(access: Access, cx: &mut Context<Self>) -> Self {
        let hears = access.hear(cx, |this, told, cx| {
            this.drive(cx, |boards, accounts, now| boards.told(accounts, told, now));
        });
        Self { access, boards: Boards::default(), wake: None, _hears: hears }
    }

    fn drive(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut Boards, &mut Accounts, Now) -> Step,
    ) {
        let boards = &mut self.boards;
        let step = self.access.run(cx, |accounts, now| {
            let mut step = call(boards, accounts, now);
            let dos = std::mem::take(&mut step.dos);
            (step, dos)
        });
        // Nobody is signed in there any more.
        let Some(step) = step else { return };
        for job in step.jobs {
            // Its shelf lives in an `Arc<Mutex<_>>` if the work needs more than the store.
            let done = self.access.store(move |store| job.run(store), cx);
            cx.spawn(async move |this, cx| {
                if let Some(back) = done.await {
                    let _ = this.update(cx, |this, cx| {
                        this.drive(cx, |boards, accounts, now| boards.back(accounts, back, now));
                    });
                }
            })
            .detach();
        }
        self.wake = step.wake.map(|after| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(after)).await;
                let _ = this.update(cx, |this, cx| this.drive(cx, Boards::tick));
            })
        });
        cx.notify();
    }
}
```

**A model begins late.** It is made when someone opens the first view, and by then the connection has long been there.
So it never hears that `News::Welcome`, nor what the account's lists were told. Look at the account once when you make
it: `access.workspace(cx)?.epoch()` has the epoch while there is a connection, and `is_online()` is enough without one.
After that, `hear` tells every change.

What `run` causes is told after the current update and never inside it, so `drive` isn't called while it runs.

**`host.account(cx)` also works in `Feature::open`,** where the shell can't be read: it lends what is needed. A tab can
still be there before its account is, such as after a restart. So look again when the page is drawn.

**A tab outlives a session.** After its person has signed in again, the same tab has another account number, and a model
from `share` belongs to the one before. A view that keeps its model compares `Access::number` when it is drawn, or hears
of it with `hear_sign_ins(cx, f)`.

## What to hold to

1. **Share the model.** Selection, scroll position and carets belong to the view.
2. **Forget at once.** On `News::Closed`, and when `workspace(cx)` is `None`, close the content in the same
   update, and offer what the person wrote for copying. `News::Delayed` never means that.
3. **Say what isn't saved,** with `Screen::unsaved` and `Screen::draft`. What is in `posted` is safe, and the
   app asks about it by itself before someone signs out.
4. **Compare `Told::Returned`** with the visit that you wait for. Any program can open such an address.

A command in the outbox can have 256 KiB, and the outbox of an account holds 32 at a time, messages included.
Upload something larger first, and name the upload in the command.

## Tests

With the feature `fixtures`, `fixtures::Played` is an account whose server is the test: no network, no disk and
no window. [This crate's own tests](src/tests.rs) show all of it: answers, refusals, a lost connection, lost
access, signing out and files. A test of whole screens belongs into `apps/desktop`, next to
[those of the chat](../../apps/desktop/src/chat/tests.rs).
