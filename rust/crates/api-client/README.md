# What every client does with a server

`aulora-api-client` holds the rules that are the same in the browser, on the desktop and on a
phone. It has no network code, no views and no storage, and it never reads a clock.

| Part | What it decides |
| --- | --- |
| [`check`](src/gate.rs) | Whether this client can use this server. Nothing else runs before it says `Gate::Open` |
| [`Connection`](src/connection.rs) | What to say on the socket: when to connect again, when a quiet connection counts as lost, which streams to ask for again, and sending an operation again under the same ID |
| [`Again`](src/again.rs) | When to ask again for a stream that the server has ended, because access can come back |
| [`Origin`](src/origin.rs) | Which server someone means by the address that they typed. HTTPS, except on this device |
| [`address`](src/address.rs) | What a client opens outside of itself. **Every address from a server or a person passes `may_lead`, `is_link`, `is_page` or `is_authenticator` first,** because the opener of a system also starts files, programs and other apps. The browser client has its own `page_of`: `is_written_as_page`, and then the browser reads the address |
| [`SignIn`](src/sign_in.rs) | Each step of signing in, registering and visiting a provider |
| [`Route`](src/route.rs) | Where every channel, card, note and page is, so that a link means the same in every client |

The browser client drives it in [`web.rs`](../../web/crates/client/src/web.rs).

## Driving a connection

Tell the `Connection` what happened and what time it is, in milliseconds from any fixed start.
Use a clock that goes on while the device sleeps and never goes back, such as Android's
`elapsedRealtime`. The time of day isn't one. Each call returns a list of `Effect`s. Carry
them out in order.

This client runs in a page. One that sends its token with the socket's request uses
`Connection::native` instead. It begins with `signed_in`, is never asked to `Probe`, and calls
`refused` when the server answers the request with 401.

```rust
use aulora_api::{Client, Id, Server};
use aulora_api_client::{Connection, Effect, News};

/// A real client has a socket, an HTTP client and a timer here.
#[derive(Default)]
struct App {
    sent: Vec<Client>,
    news: Vec<News>,
}

impl App {
    fn run(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                // Open a socket to `aulora_api::SYNC`. Pass its frames to `received`,
                // and call `closed` when it ends or never opens.
                Effect::Open => {}
                // Drop the socket. Don't call `closed` for it.
                Effect::Close => {}
                Effect::Send(frame) => self.sent.push(frame),
                // Ask over HTTP who is signed in, then call `probed` with the number.
                Effect::Probe(_number) => {}
                // Set the one timer, which calls `tick`.
                Effect::Wake(_after) => {}
                // For the views and the storage.
                Effect::Tell(news) => self.news.push(news),
            }
        }
    }
}

let id = |text: &str| Id::new(text).unwrap();
let mut app = App::default();
// Use a real random number from 0 to 1, so that clients don't all return together.
let mut connection = Connection::new(|| 0.5);

app.run(connection.start());
app.run(connection.probed(1, Some(true), 0));
// Nothing is stored yet, so begin with a snapshot. The reader goes back to
// `unsubscribe` when the view closes.
let (_reader, effects) = connection.subscribe("channel:general", None);
app.run(effects);
app.run(connection.received(
    Server::Welcome { epoch: 1_800_000_000_000, user: id("mira"), session: id("laptop") },
    40,
));

// Whatever was asked for before the connection was up goes out now.
assert_eq!(app.sent, [Client::Subscribe { stream: "channel:general".into(), cursor: None }]);
assert!(matches!(app.news.last(), Some(News::Welcome { .. })));
```

Each `Connection` stands alone and belongs to one account on one server. A client with several keeps
one for each. Nothing of one account is ever sent as another: if the server greets someone else, such
as after a sign-in in another tab, the link is `Suspended`, `News::OtherAccount` says who it is, and
the work waits for its own account. Call `signed_in` to go on with whoever has the session. If you
know the account before connecting, say so with `belongs_to`.

| When | Call |
| --- | --- |
| Someone signed in | `signed_in` |
| Someone signs out | `sign_out`, first of all: before the stored data goes and before the server is asked |
| Another request finds that the session is over | `expired`, with the `session()` that the request was sent with |
| The network went away | `offline` |
| The network came back, or the device woke up | `nudge` |
| Someone touched the device, or nobody has for five minutes | `activity` |
| The last window was hidden | `background`, with the streams that go on, such as `user:<id>` |
| A window is shown again | `foreground` |

**Several windows** share the connection. Give every `News` to each of them. Each view has a
`Reader` of its own, and a stream closes 20 seconds after its last reader has gone, or at once with `end`.

**With a store**, pass its cursor to `subscribe`. Send what is in its outbox with `transmit` and
`check`: they send an operation once and just as it is, and the store decides about another try.
`command` is for everything that needn't survive a restart, and tries again by itself.

**Limits** keep a long time offline from ending in a flood:

| Limit | Why |
| --- | --- |
| 8 operations without an answer at once, `command` and `transmit` together | The server works on them one after the other. The outbox can hold any number, because it is on disk, but it sends no faster than this: `transmit` returns no effect while there is no room |
| 100 waiting in `command`, and 1 MiB | They are only in memory. 1 MiB is four of the largest frames that the server takes, which is also the largest operation in the outbox (256 KiB), or sixty messages of the longest kind (4,000 characters). Whatever is over the limit fails at once |
| 256 KiB for one operation | The server closes the connection on a larger frame |
| 30 seconds for the answer to one operation | Then it is sent again under the same ID, five times at most. The outbox has its own, shorter pauses |

**`News::Closed`** means that access is gone for certain, so purge what was held for that stream.
**`News::Delayed`** is every other reason. Keep everything: the connection asks again by itself, and
`Ready` says when the stream is caught up.

## Signing in

`sign_in::SignIn` works in the same way. Each thing that a person does gives at most one
`Effect`: a request to send, a page to open or the finished session. Draw its `step()`, its
`problem()` and whether it `is_busy()`.

A native client gets a token and keeps it in the system's secure storage. The web client begins
with `Return::Web` and gets none, because its session is in a cookie. A visit to a provider can
outlive the app or page: save its `PendingVisit`, and go on with `SignIn::resume` and `returned`.

Someone who is signed in connects another provider with `PendingVisit::to_connect` and `connect`.

An account at another service, such as GitHub, is connected with `to_service` and `collect`, and a
GitHub App for the server is registered with `to_github_app` and `registered`. A person sees whose
account it is before anything uses it.

## Checks

`cargo test -p aulora-api-client` runs the tests and the example above. CI does so in the
`Rust web client` workflow.
