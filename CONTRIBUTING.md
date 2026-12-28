# Contributing to Aulora

Read the [development guide](docs/development.md) for a working local frontend and backend. Use GitHub Issues to discuss substantial changes before implementing them. Small fixes and documentation corrections can go directly into a pull request.

## Contributor agreement

Read [CLA.md](CLA.md), then follow the CLA bot's comment on your pull request. It checks the author and commit co-authors, records acceptance, and publishes the `CLA` status. Previous acceptance is reused while the agreement text is unchanged. The [bot guide](docs/cla-bot.md) covers missing identities and rechecks.

Contributions prepared with coding assistants or agents are welcome under the same agreement. The person directing the work must review the result, have permission to submit it, and accept the CLA. Tools cannot accept for you, and using one alone does not require author or co-author attribution. Optional tool co-author trailers follow the [recognized attribution conventions](docs/cla-bot.md#agent-co-author-attribution); human co-authors still accept separately. Preserve third-party licenses and notices as described in the CLA.

## Setup and checks

Use Bun 1.4.4, Node.js 22.23.4, and Git. Docker is needed for a live local backend. Native clients also need platform SDKs.

```sh
bun install --frozen-lockfile
bun run check
```

The aggregate check includes lint, types, workspace tests, web/docs builds, infrastructure tests, release-script tests, and public documentation checks. It does not compile native clients. CI separately compiles desktop, Android, and iOS; see [GitHub Actions](docs/github-actions.md).

## Pull requests

- Branch from `main` and keep each pull request focused on one change.
- Use Conventional Commits, such as `fix(auth): preserve sessions` or `docs: explain setup`.
- Explain the problem, resulting behavior, and how you verified it. Include screenshots for UI changes and migration steps for schema or deployment changes.
- Update user-facing docs when behavior changes. Release notes live in GitHub Releases.
- Add tests for meaningful behavior changes. Keep permissions and validation on the server even when the UI also checks them.
- Run the relevant checks and resolve failures before requesting review.
- Commit dependency changes with `bun.lock`. Do not introduce another workspace lockfile.
- Never commit real `.env` files, credentials, user data, or private messages. Native debug keystores are public testing material and must never sign releases.
- Do not force-push shared branches.

On the 1.x stack, keep shared client logic in `packages/core`, backend behavior in `packages/convex`, and reusable UI in `packages/ui-web` or `packages/ui-native`. The [repository map](README.md#repository-map) explains the rest.

For the 1.x stack, follow [Convex performance and upgrades](docs/convex/README.md) when changing `packages/convex`, Convex client subscriptions in `apps/*` or `packages/core`, Convex dependencies or engine images, or Convex deployment and update scripts. Include the applicable load, compatibility, upgrade and recovery evidence in the PR.

## Rust rebuild

The single-lockfile rule applies to the JavaScript workspace and its `bun.lock`. The existing Cargo lockfiles in `apps/desktop/src-tauri` and `apps/web/scripts/deepfilter-wasm` stay independent. The [Rust rebuild](docs/rust-redesign/architecture.md#cargo-workspace) has its own `rust/Cargo.toml` and checked-in `rust/Cargo.lock`.

Use Rust **1.100.0** with rustfmt and Clippy as pinned in [rust/rust-toolchain.toml](rust/rust-toolchain.toml). Run the Rust checks from the workspace directory so rustup selects that toolchain.

```sh
cd rust
cargo fmt --all -- --check
cargo build --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check licenses
cargo xtask license-drift
cargo xtask test-only
```

`test-only` finds functions of GPUI that exist only in tests. The checks above build everything with its tests, so without it nobody sees that the finished app doesn't compile.

Install cargo-deny for the license check. M0a requires [the D11 inventory](docs/rust-redesign/architecture.md#d11-license-inventory) in `rust/licenses/inventory.toml` and policy in `rust/deny.toml`. Locally and in Rust CI, use `cargo xtask license-drift` to compare all third-party package names, versions and sources in `rust/Cargo.lock` against the inventory. Fail on drift or unreviewed entries. Review non-crate components by hand and include the reports in the PR.

### Which Rust tests run when

| When | What |
| --- | --- |
| Each push to a pull request and to `main` | `CI`, and **"Rust quick"**: lint, licences and the tests that need no browser, no phone and no installed server, for each workspace that changed. A new push ends the older run |
| A label on a pull request | The long tests below, once. A push doesn't start them again: take the label off and set it anew |
| Each night | All of them on `main`, if it has changed |
| By hand | `gh workflow run rust-tests.yml --ref <branch> -f tests="web deploy"`. Before a release, [each workflow by its own name](docs/rust-redesign/releasing-2.md) |

| Label | Tests |
| --- | --- |
| `test:web` | The web client in three browsers, with the real server, and its storage |
| `test:desktop` | The desktop app on Linux, Windows and macOS, with calls, benchmarks, the import compared with 1.x, frame times |
| `test:android`, `test:ios` | The app in an emulator or simulator, with a server and with calls |
| `test:calls` | The call engines of all apps and of the web client |
| `test:files` | The editors, the sync with Drive and its simulations, damaged files, PDF pages |
| `test:deploy` | The installer, updates, backups and Coolify's file, with the real images |
| `test:import` | Large imports, and what apps of 1.x hear |
| `test:crypto` | Encryption against values of 1.x |
| `test:release` | The packages of a release |
| `test:all` | Everything |

**Set the labels of what you changed before a merge.** "Rust quick" compiles neither the phones' apps nor the desktop app on Windows and macOS.

For backend changes under `rust/server`, include the applicable [M2 and M5 benchmark evidence](docs/rust-redesign/architecture.md#backend-benchmark) in the PR.

## Documentation

Public pages live in `apps/docs/content`. Register new pages in `apps/docs/scripts/build.mjs`. Run `bun run docs:dev` and read the generated page; the renderer supports a defined Markdown subset rather than arbitrary HTML. `bun run docs:check` checks local links in the public guides and generated site.

Historical phase reports in `docs/` record past findings. Current setup and release instructions take precedence over them.

## Security and conduct

Report vulnerabilities privately using [SECURITY.md](SECURITY.md). Discuss ideas respectfully, give specific feedback, and avoid harassment or sharing another person's private information. Report conduct concerns to [cnguyen@spwnd.dev](mailto:cnguyen@spwnd.dev); maintainers may remove content or restrict participation.
