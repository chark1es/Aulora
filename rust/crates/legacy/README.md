# Legacy adapter

Tells 1.x clients to update for the whole of 2.x. It follows the
[legacy notice](../../../docs/rust-redesign/architecture.md#discovery-and-version-gate)
and can't reach workspace data: `router` takes a `ConfigSource`, subscribes once and keeps
only the public values. CI also fails if this crate gains a server or database dependency.

```rust
let (public, config) = tokio::sync::watch::channel(Arc::new(PublicConfig::new(settings)?));
let app = app.merge(aulora_legacy::router(&config, door, aulora_legacy::Limits::default()));
// After an administrator changes a public setting:
public.send_replace(Arc::new(PublicConfig::new(settings)?));
```

`door` decides who may open a sync socket, because nobody signs in here. The server gives places
by network, in [`backend/src/legacy.rs`](../../backend/src/legacy.rs), and lets people wait for one. Each socket ends after
five minutes, so nobody keeps a place for good. 1.x then connects again by itself.

| Route | Answer |
| --- | --- |
| `GET /.well-known/aulora.json` | The strict 1.x discovery document |
| `/api/<version>/sync` | Convex sync socket: `server:publicConfig` only |
| `POST /api/query` | `server:publicConfig` only |
| `POST /api/mutation`, `/api/action`, `/api/function` | Refused, always |
| `/api/auth/get-session`, `/api/auth/convex/token` | HTTP 401 |

Route every site, Convex and auth origin that 1.x ever advertised here, with WebSocket
upgrades. Set `legacy_origin` to the old Convex origin, or leave it out on a new install.
The minimum client version is fixed at 2.0.0. Call relays are never published, because 1.x
put their credentials in this document.

## Pinned clients

`fixtures/manifest.json` pins two releases. They cover every `convex` version that 1.x shipped.

| Aulora | `convex` | Used by |
| --- | --- | --- |
| 1.0.0 | 1.46.0 | 1.0.0 to 1.2.1. The oldest supported client, since no release has raised the minimum |
| 1.9.1 | 1.48.0 | 1.3.0 to 1.9.1. The current release |

The **Rust legacy adapter** workflow installs both releases from their own lockfiles and runs
their real clients against this router. It also drives the built 1.9.1 web app in Chrome,
from Connect and from a saved workspace, up to its **Update required** screen. The traffic
must match `fixtures/<version>.json`, which `tests/replay.rs` replays without Node. All of
it is synthetic. The two recordings are identical because both `convex` versions have the
same sync and HTTP client. Each run checks which version it has installed.

To refresh, for example for the final 1.x bridge in M10, change the manifest, push, then
review and commit the workflow's `legacy-recordings` artifact.

Releases before 1.4.0 have no update screen. They get the same configuration and refusals,
but can only show that they can't sign in or reach the workspace.
