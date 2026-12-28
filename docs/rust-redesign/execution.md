# Execution plan: M1 to M10

**Owner decision, 28 December 2026.** Finish every milestone through M10, in parallel
where possible, with every feature implemented. Build and test only in GitHub CI on pull
requests, never on the development machine. After each complete milestone, Claude Opus 5.6
and GPT 6.3 Astra review it. This resumes the Drive and Microsoft work paused on 24 December.

The [architecture](architecture.md) says what to build and the
[feature audit](feature-audit.md) lists every feature. This page says who owns which
files and how parallel work lands. When it disagrees with those two on behavior, they win.

## Rules for every package

1. **No local builds or tests.** Don't run `cargo build`, `check`, `clippy`, `test` or
   `run`, Bun checks, emulators or simulators here. Allowed: `cargo fmt`, resolving the
   lockfile (`cargo metadata`, `cargo update --workspace`), reading and Git. CI is the
   compiler, so read the APIs you call before you call them.
2. **Stay in your files.** Each package lists the paths it owns. A change elsewhere must be
   the smallest that works, and the pull request names it.
3. **Merge commits only.** Never squash or rebase pushed commits. Merge `main` in to update.
   Commit as the repository's existing author, per command, without changing Git config:
   `git -c user.name=chark1es -c user.email=24929257+chark1es@users.noreply.github.com commit`.
4. **Tests ship with the code.** Each rule has a test that fails without it. Test denial,
   retry, two concurrent workers and restart where they apply. Never weaken, skip or delete
   a check to get green. Fix the cause of any bug you meet, in your files or by reporting it.
5. **Authorize every operation on the server,** including downloads, replay and jobs. Never
   log secrets, tokens or message text. Fixtures are synthetic.
6. **Dependencies.** Record each new crate in `rust/licenses/inventory.toml`. `quick` checks
   the inventory and the licence policy. When `Cargo.lock` or the inventory conflicts, take
   `main`'s version and apply your additions again. Leave `rust/evidence/m0a/licenses.txt`
   alone: the recording workflow writes it.
7. **Don't claim what wasn't observed.** Physical devices, screen readers, live Google,
   GitHub, Apple and Microsoft accounts and reference-hardware timing need the owner. Build
   the code and its automated tests, then list the check under
   [owner evidence](#owner-evidence).

## Server layout

The 2.0 server is `rust/backend`, and `rust/crates/api` holds the wire types that it shares
with every client. `rust/server` and `rust/crates/protocol` stay as the M0b benchmark slice.
Each feature owns `rust/backend/src/<feature>/`, `rust/backend/tests/<feature>*.rs`,
`rust/crates/api/src/<feature>.rs` and a range of migration versions, and adds one line to
`modules()`. [The backend guide](../../rust/backend/README.md) shows how.

| Domain | Migrations | Domain | Migrations |
| --- | --- | --- | --- |
| reserved | 1–99 | meetings, transcripts | 800–899 |
| identity | 100–199 | board | 900–999 |
| access: roles, members, invites, bans | 200–299 | notes | 1000–1099 |
| streams, commands, jobs | 300–399 | connections, github, calendar | 1100–1299 |
| chat | 400–499 | files, drive | 1300–1499 |
| files and attachments | 500–599 | admin, licensing, backups | 1500–1699 |
| people, presence, notifications | 600–699 | bots, webhooks | 1700–1799 |
| calls | 700–799 | import | 1800–1899 |

## Packages

**Wave 1** needs nothing from the new server base and starts at once.

| Package | Owns | Delivers |
| --- | --- | --- |
| Foundation | `rust/backend` (state, commands, streams, jobs), `rust/crates/api` | The base that the M2–M5 server domains use |
| Desktop shell | `rust/crates/{ui-gpui,workspace,tokens,preferences,text-layout}`, `rust/apps/desktop` | The rest of M1 |
| Client storage | `rust/crates/storage` | Encrypted SQLite store per account: projections, cursors, outbox, drafts, search |
| Encryption | `rust/crates/crypto` | 1.x envelopes, key derivation, external key providers, version registry |
| Legacy adapter | `rust/crates/legacy` | Read-only 1.x sync and HTTP adapter for the update notice |
| 1.x bridge | `apps/*`, `packages/*` | Profile handoff, recovery export, final export (D8, D13) |
| Drive sync | `rust/files/sync` | Slices 3b and 4, then the Google adapter |
| Media | `rust/crates/media` | LiveKit call engine for desktop |
| Android | `rust/apps/mobile-android`, `rust/crates/bridge-generator` | The M7 spike, run on CI emulators |

**Later waves** start when what they need has merged.

| Wave | Packages |
| --- | --- |
| 2, after the foundation | identity; access; import; installer and Compose; Office, PDF and file editors; web renderer trial |
| 3, after identity and access | chat; attachments; people and notifications; calls; meetings; board; notes; GitHub; Calendar; administration; bots and webhooks |
| 4, after each server domain | its desktop screens, then iOS, Android and web |
| 5 | Rehearsals, release packaging, bridge final, release candidate |

## Merging and review

- A package opens a pull request early and reports it. The lead watches CI and merges.
- `benchmark` (M0b) and `identity-archive` (M0c) compare recordings with the current code.
  They go stale with any app, crate, server or lockfile change, so they are red between
  recordings and every report says so. **They are recorded once when a group of milestones
  has settled:** its packages and the fixes from its reviews have merged. The lead starts
  the `Rust recordings` workflow by hand on that commit of `main`, and **nothing merges**
  until the pull request with the recordings has.
  [The M0b README](../../rust/m0b/README.md#recording-when-a-group-of-milestones-has-settled)
  has the steps. A series without a clean pair is registered as what it is. Every other Rust
  check that ran must pass before a merge.
- A branch must contain the latest `main`. If every check passed and the only later change is
  a clean merge of `main`, then "Rust quick" and the required checks are enough on the new
  head.
- **Tests run less often.** [CONTRIBUTING.md](../../CONTRIBUTING.md#which-rust-tests-run-when)
  says which start by themselves. Bundle finished branches, set the labels of what the bundle
  touches **once, when it is ready to merge**, and wait for those. A change of the import also needs
  `test:desktop`, because `identity` compares it with 1.x. The rest of `main` is tested each
  night, so look at "Rust tests" in the morning.
- Large files go under `~/.cache/aulora-scratch/`, never in `/tmp`, which is held in RAM on
  the development machine. Remove them afterwards.
- When a milestone is complete, the two reviewers read its whole diff independently. Their
  findings are fixed and checked again before the milestone is marked complete.

## Owner evidence

These can't be produced in CI. The code for them is built anyway, and M10 can't be published
until they pass, because D9 requires it.

- Checkpoint B and frame timing on the reference desktops.
- VoiceOver, NVDA, Orca, TalkBack and input methods on real devices.
- Calls between two real devices, Bluetooth and forced TURN on a real network.
- Live Google, GitHub, Calendar and Microsoft Office checks, which need test accounts.
- Signing identities, store listings and a working SMTP relay.
