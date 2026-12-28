# Aulora in Rust — architecture decision · revision 16

## Binding owner decisions · 16 December 2026

| Decision | Commitment |
| --- | --- |
| D1 · Design | Ember Loam. **Owner amendment · 16 December 2026.** Use an icon rail for features, a simplified title-bar server switcher and a separate Chat tab view. Hide the server list by default and offer “Show server list” in the account menu. The frozen reference is [01g Ember Loam](../../mockups/rust-app/01g-ember-loam.html). |
| D2 · Platforms | Build GPUI desktop on macOS, Windows and Linux first, then Rust-authored UIKit via objc2 on iOS. Commit to Android only if the generated JNI bridge passes its spike. Web follows later. |
| D3 · Backend | Build Rust axum and Postgres alongside desktop from milestone 0. Replace Convex in one coordinated breaking release. |
| D4 · Desktop documents | **Amended by D15 and D16.** Limit Drive access to selected or app-created files and push ordinary changes in place. The first Rust desktop release requires Google Picker, in-place Docs, Sheets and Slides editing, Aulora DOCX, XLSX and PPTX editing, PDF annotation and export, and two-way Drive sync for linked Office files and PDFs. |
| D5 · All Rust | All Aulora-authored code is Rust. Approved dependencies are PostgreSQL, OS frameworks (including UIKit, Android, AppKit and Win32), generated Java/JNI and Objective-C glue, PDFium, libwebrtc, the LiveKit server, sandboxed LibreOffice for Office fidelity, CSS and browser glue for the later web client, and every D11 dependency under the same tracked license inventory. Inference runtimes and bot interpreters remain open. |
| D6 · Calls | Route every call, including 1:1, through self-hosted LiveKit. Retire peer mesh. Disable calling without LiveKit. Gate release on an operator cost and bandwidth benchmark. |
| D7 · Launch auth | Require TOTP two-factor authentication with backup codes, self-service password reset by email and email verification at launch. Outgoing SMTP is a launch dependency. |
| D8 · Import | Operators upgrade to the final 1.x bridge release first. Only that latest 1.x release can feed the one-time import. |
| D9 · Release | Release 2.0 to self-hosters only when desktop, iOS, Android (or its approved fallback) and web all work. Support 1.x with security fixes only until then. D2 sets build order. All platforms switch together. |
| D10 · Scope | Keep full 2.0 scope, including all D4 editing and the D9 simultaneous release, despite the earlier 6–12 person-year estimate. Revisit scope at the M0 review using measured AI-agent implementation pace, with actual effort against estimate for each package. |
| D11 · Dependencies | D5 also permits coturn, MinIO / S3-compatible storage, nginx reverse proxy, Firebase Cloud Messaging (FCM), AndroidX/Jetpack including RecyclerView, SQLite for the local cache on every desktop OS, and vetted Rust crates bundling C or assembly such as ring or aws-lc-rs. Track every dependency and bundled component in the license inventory. |
| D12 · Save conflicts | **Amended by D15** because Drive history cannot guarantee recovery of every write. Keep sync recovery under D16 separate from saves. Use a server compare-and-swap against the opened head in one Postgres transaction. Append a stale save as a sibling, leave the head intact and show the editor a conflict to resolve. |
| D13 · Drop 1.x compatibility in 2.0 clients | 2.0 clients neither connect to 1.x servers nor offer legacy web access. Keep the profile for use after upgrade and show “This server runs Aulora 1.x. Ask its operator to upgrade to 2.0.” Keep the final 1.x bridge and D8 import, in-place app replacement and the update notice for old clients on upgraded servers. D9 is unchanged. Continue 1.x security fixes until 2.0 ships. |
| D14 · Convex guide scope | Apply the Convex guide to `packages/convex`, Convex client subscriptions in `apps/*` and `packages/core`, Convex dependencies and engine images, and Convex deployment and update scripts. Rust backend work under `rust/server` follows the M2/M5 benchmark and evidence requirements in the Rust architecture instead. |
| D15 · File ownership and sync | Aulora owns Word, Excel, PowerPoint and PDF bytes in S3/MinIO with Postgres metadata and an authoritative append-only log per file. Keep every version under operator retention at least as long as the conflict window. Link individual files for two-way Drive sync. Keep divergent Drive versions as Aulora siblings. **D16 governs pushes and conflicted copies.** Google Docs, Sheets and Slides stay in Drive without conversion. Use only Picker and `drive.file` for Drive access. Q5 is closed. |
| D16 · In-place Drive push | Push to the linked ID. Drain changes and verify head and checksum again before the final chunk. A competing Drive edit can still lose its place as head. Establish the upload, inspect its interval and commit the verified upload as the common pair. Continue sync with later changes. Start a new unresolved branch for each push’s captures off its pre-check base. Notify the editor and reachable Drive authors, with an audited fallback. Record missing or unverifiable history as a gap. Only pre-push divergence freezes the pair for delivery of one conflicted copy. |
| D17 · Drive revision deletion | Aulora may permanently delete an old Drive revision only if Aulora pinned it, the job record proves pin ownership, the verified bytes are stored in Aulora’s revision log and the conflict branch is resolved. **Owner amendment · 21 December 2026.** Live Drive grants cannot prove pin ownership, so this rule applies only to synthetic fixtures. On live grants Aulora never deletes or unpins a Drive revision. Never unpin any revision. Never delete anyone else's or any unattributed pin. Before linking, disclose that each capture permanently keeps one old Drive version pinned, using one of the file’s 200 pin slots and its Drive storage, and that Aulora keeps its own copy and never removes versions from Drive history. |

**Scope of revision 16.** This plan governs M0a–M0c (desktop shell, server round trip and import). Checkpoints A and B are independent of the [Drive sync entry gate](#drive-sync-entry-gate). After B, M0e may proceed independently. M0d and M0f each require B, except that the [owner decision of 23 December 2026](#m0d-early-start-23-december-2026) lets M0d’s server side start before it. The council accepted the gate on 21 December 2026. M0g follows Checkpoint C.

The release test is writing a reply during a call while scrolling a long document in another pane. Share commands, editor state, sync, tokens and behavior tests. Qualify rendering, focus, text input and accessibility on each platform as it enters the plan. Technical choices and estimates below are proposals unless covered by D1–D17.

**Owner decision · 17 December 2026.** The owner waived Checkpoint A
(“Skip that step”) and authorized M0b to start now. M0a reference-hardware
timing, screen-reader and IME evidence remains due at a later checkpoint.
Keep the qualification tooling and inputs available. GPUI performance on
reference hardware remains an open risk.

**Owner decision · 21 December 2026.** Live Drive grants cannot prove pin
ownership, so Aulora never deletes or unpins Drive revisions on live grants
(D17). Each capture permanently uses one pin slot and its Drive storage.
Request a new pin only while the pinned count from a bracketed revision
snapshot is below 180, which leaves 20 slots for Drive users. The count is a
lower bound because completeness cannot be proven. Reusing an already pinned
revision needs no slot. At 180 or more record G5 `pin-headroom`, notify the
editor and keep the gap. Drive's 200-limit refusal is the backstop: G5
`pin-limit`, or G3 if the reread also undercounts. Drive users may end up
with fewer than 20 free slots. Failing closed was rejected because captures
would never run. Shared-drive `changes.getStartPageToken` takes `driveId`
and `supportsAllDrives=true`. `changes.list` adds
`includeItemsFromAllDrives=true`. The [closure proposal](drive-sync-gate.md)
records the evidence. The council accepted the gate on 21 December 2026.

### M0d early start, 23 December 2026

**Owner decision · 23 December 2026.** The owner authorised starting M0d’s
server side before Checkpoint B. This is an exception to the order below.
Checkpoint B stays open, and nothing in M0d counts as passed. The first slice
is the [file revision log](../../rust/files/README.md), outside the root
workspace until integration. The next adds
[targeted Office edits](../../rust/files/README.md#targeted-office-edits) beside
it, then [PDF highlights](../../rust/files/README.md#pdf-highlights) and the
first part of [Drive sync](../../rust/files/sync/README.md), against a fake of
Drive. The owner also confirmed that Checkpoint B’s
“one rerun after repair” is per run.

### M0d PDF saves, 23 December 2026

**Reviewer decision · 23 December 2026.** PDFium stays the renderer for the
apps, but the server does not write PDFs with it. A save works on a file a
stranger uploaded, and PDFium is C++: running it in the server would put a
memory-unsafe parser there. The server appends an incremental update with safe
Rust of its own, and PDFium judges the result from a locked-down container, as
LibreOffice judges the Office edits.

**Reviewer decision · 28 December 2026.** The server may draw pages of a PDF with
PDFium, for the web, iOS and Android, which then need no renderer of their own.
The desktop keeps drawing by itself. These conditions hold:

1. PDFium never runs in the server's own process. Each open file has a process
   that gives up files, network, programs and unlisted system calls before it
   gets the file. Where the system can't hold it, nothing is drawn, and
   `aulora doctor` says which of the two it is and why.
2. `PDF_PREVIEWS=false` turns it off. The web then offers the history and saving
   to disk.
3. PDFium still writes no PDF in the server.
4. The version is pinned by checksum. Whoever publishes a release looks at
   PDFium's and Chrome's security notices first, and at any other time once they
   hear of a flaw that is being used. For such a flaw the project aims to ship a
   release of its own within three days; the owner hasn't confirmed that time yet.
   Until the release is out, the notice to operators says to turn pages off. Any other fix comes with the next release. CI warns
   once the pinned version is older than 60 days.
5. Pages are kept in memory only, and are gone as soon as anybody's access ends
   or a file is deleted.

Measured in CI in the server's base image with 2 processors and 4 GB: a page of a
report takes 36 ms and 18 MiB with a new process, a scan 75 ms and 40 MiB, one of
60 scans in 68 MB 157 ms and 104 MiB, and a map of 100,000 lines 566 ms and
47 MiB. Two processes at once draw 30, 13, 8 and 2 of them in a second, and more
processes draw no more. The image grows by about 4.3 MB compressed. See
[the trial](../../rust/pdf-pages/README.md#as-a-small-server).

### Drive and Microsoft pause, 24 December 2026

**Owner decision · 24 December 2026.** Drive and Microsoft integration is paused,
not cancelled. That covers the rest of M0d, M0f and M0g, the Drive, Google editor
and Office rows of M4, and connecting `rust/files` to the server. D4 and D12–D17
stand for when it resumes. Checkpoint B stays open.
[What’s left](whats-left.md) lists the paused and the remaining work.

**Owner decision · 28 December 2026.** The pause is lifted. Every milestone through M10
proceeds in parallel under the [execution plan](execution.md). Checkpoint B and the other
owner evidence stay open and still gate the 2.0 release.

### App work before Checkpoint B, 24 December 2026

**Owner decision · 24 December 2026.** M1, M2 and M3 may start before Checkpoint B
and before the M0 sign-off, in that order. This is an exception to the order below.
Checkpoint B stays open, and nothing in M0 counts as passed. GPUI speed on reference
hardware and message latency between real desktops remain open risks, so run
Checkpoint B as early as possible.

## What “all Rust” covers

Write Aulora views, callbacks, services, jobs, migrations and install/update logic in Rust. Keep platform declarations, SQL, signing metadata and assets separate. Generate reproducible bindings from Rust declarations with no product logic. Keep file editing and conflict resolution inside Aulora. Use the system browser for provider authorization and Google Picker.

D2, D3, D5 and D11 authorize the platform bridges, database and listed dependencies. Obtain an owner ruling only on inference runtimes and bot interpreters before integrating them. Until then use synthetic inference outputs and external bot clients for contract tests.

### D11 license inventory

From M0a, check in `rust/licenses/inventory.toml` and the license policy in `rust/deny.toml`. Record source, version or immutable digest, license, notices, redistribution obligations and review status for every crate, bundled component, service, SDK and distributed asset. Reconcile the crate entries by name, version and source against all third-party packages in `rust/Cargo.lock`, including transitive and target-specific dependencies. Fail on missing, stale, changed or unreviewed entries.

Maintain non-crate entries by hand, including fonts (DM Sans and Space Grotesk), PDFium and its third-party notices, LibreOffice, LiveKit, artwork and any native libraries bundled by crates. Mark planned components explicitly until pinned and reviewed, and block their inclusion until then. Compare the inventory to actual binaries, assets and images at each packaging step. Check in the sanitized report at M0a and repeat before release.

## Renderer decision and alternatives

Documentation reviewed on 16 December 2026. Device performance, input and accessibility still need testing. [AccessKit](https://github.com/AccessKit/accesskit) has desktop, Android and iOS adapters. A toolkit must also connect the adapter and supply roles, actions, focus and text ranges. “Custom” below means Aulora owns that work. A video widget or a texture upload alone does not implement WebRTC.

| Candidate, maintenance and license | Desktop, theme and workspace | Mobile, input and accessibility | Editing, timeline and video | Decision |
| --- | --- | --- | --- | --- |
| [GPUI 0.3.0](https://docs.rs/crate/gpui/0.3.0) · Apache-2.0 · Zed-backed, [pre-1.0](https://gpui.rs/docs/reference/versioning/) | Precise GPU drawing, native windows, actions and focus. Build the tab tree, splits and docking. | Desktop [AccessKit](https://gpui.rs/docs/app/accessibility/) and [marked text example](https://github.com/zed-industries/gpui/blob/main/crates/gpui/examples/input.rs). Experimental iOS, no documented Android target. | Custom block editor, [variable-height list](https://github.com/zed-industries/gpui/blob/main/crates/gpui/src/elements/list.rs), [BGRA images](https://github.com/zed-industries/gpui/blob/main/crates/gpui/src/assets.rs) for initial frame upload. | **Desktop.** Strongest evidence for a keyboard-driven production editor. Zed's editor and workspace are separate application code. |
| [Dioxus 0.7.10](https://docs.rs/crate/dioxus/0.7.10) · MIT/Apache-2.0 · active CLI and component ecosystem | Excellent CSS freedom and desktop webview windows. Custom docking. [Blitz](https://github.com/DioxusLabs/blitz) is a separate native HTML/CSS path. | [iOS and Android packaging](https://dioxuslabs.com/learn/0.7/guides/platforms/mobile/) with webview IME and browser accessibility. Experimental native renderer with AccessKit work, unproven mobile editing parity. | DOM text, windowed lists and browser video in webviews. Revalidate each on Blitz, including frame import. | Packaging works. The proven path retains webview behavior and the native path adds renderer risk. |
| [Slint 1.19](https://slint.dev/faqs) · commercial team · GPLv3, royalty-free terms or paid license | Polished custom controls and multiple windows. Author tab docking and splits in Slint's UI language. | [1.15](https://www.slint.dev/blog/slint-1.15-released) added safe and keyboard areas on both phones. [1.19](https://slint.dev/blog/slint-1.19-released) improved inertia scrolling on both and Android selection and hardware keyboards. Test IME and semantics. | [Visible rows](https://docs.slint.dev/latest/docs/slint/reference/std-widgets/views/listview/), custom rich editor and pixel buffer handoff. | Strong shared-renderer option. Separate UI language and custom phone editing conflict with the chosen boundary. Review license conditions before reuse. |
| [iced 0.14.0](https://docs.rs/crate/iced/0.14.0) · MIT · active, experimental | High theme freedom, multiple windows and [pane grids](https://docs.rs/iced/latest/iced/widget/fn.pane_grid.html). Add tabs and docking policy. | IME work in 0.14. [Accessibility work](https://github.com/iced-rs/iced/milestone/26) still tracked separately. Neither phone target demonstrated to our bar. | Multiline editor, rich display, custom dynamic list and shader/image frames. | Good split primitives. More work to qualify accessible text and chat than GPUI. |
| [egui/eframe 0.38.1](https://docs.rs/crate/eframe/0.38.1) · MIT/Apache-2.0 · mature tools ecosystem | Flexible immediate mode, native viewports and [egui_dock](https://docs.rs/crate/egui_dock/latest) tabs and splits. | [iOS builds](https://github.com/emilk/egui/blob/main/.github/workflows/rust.yml) with default features off have no AccessKit adapter enabled. [egui-winit](https://docs.rs/crate/egui-winit/0.38.1) now depends optionally on [accesskit_winit with iOS support](https://docs.rs/crate/accesskit_winit/0.34.2). Verify VoiceOver end to end. | Texture updates are straightforward. [ScrollArea](https://docs.rs/egui/latest/egui/containers/scroll_area/struct.ScrollArea.html) handles variable content. Only `show_rows` assumes uniform heights. Build mixed-height virtualization. | Excellent for tools. Too much bespoke text, focus and interaction work for this client. |
| [Makepad widgets 1.0.0](https://docs.rs/crate/makepad-widgets/1.0.0) · MIT · active, specialized toolchain with [Robrix](https://github.com/project-robius/robrix) chat precedent | Highly custom GPU UI, script DSL, windows, dock, tabs and splitters. | Real Android and iOS targets. Require proof of composition, selection and a complete accessible widget tree. No dependable AccessKit path identified in reviewed material. | [PortalList and widget set](https://docs.rs/makepad-widgets/latest/makepad_widgets/portal_list/struct.PortalList.html), text controls and video. Block editing and incoming RTC frames still custom. | Closest single-renderer chat contender. Accessibility uncertainty and scripted UI outweigh sharing. |
| [Xilem/Masonry 0.5.0](https://docs.rs/crate/xilem/0.5.0) · Apache-2.0 · active Linebender research | Strong custom drawing. [Evolving multi-window support](https://github.com/linebender/xilem/releases), custom docking and tabs. | AccessKit by design, text and IME primitives, Android examples. Insufficient evidence for production iOS and Android input. | Build block editing, variable-height scrolling and video texture integration. | Too much foundational work while APIs evolve. |
| [Freya 0.5.4](https://docs.rs/crate/freya/0.5.4) · MIT · stable 0.5.x, [independent of Dioxus since 0.4](https://github.com/freya-rs/freya#history-with-dioxus) | [Skia theming, multiple windows, docking, tabs and panels](https://freyaui.dev/). | AccessKit and Android listed. Verify IME on hardware. No iOS target. | Advertises rich editing, virtual lists, camera and video. Test mixed heights and live frame upload. | If GPUI fails, bring Freya back to the owner for review. Compelling components, less production evidence for this editor workload. |
| [Tauri 2.13.1](https://docs.rs/crate/tauri/2.13.1) + [Leptos 0.8.23](https://docs.rs/crate/leptos/0.8.23) or Dioxus-web 0.7.10 · MIT/Apache-2.0 for Tauri, MIT for Leptos · established packaging | Native desktop windows, fully themed DOM, custom tab and split logic. | [System webviews](https://tauri.app/reference/webview-versions/) on both phones. Browser IME and accessibility instead of AccessKit. | Rich DOM rendering, virtual lists, WebRTC video. Native media crossing the webview boundary is costly. | Lowest shell migration cost. Retains engine-specific focus, capture and multi-window constraints already visible in [desktop PiP](../../apps/desktop/README.md). |
| Web later · [GPUI web 0.3.0](https://gpui.rs/docs/platforms/web/) vs [Leptos 0.8.23](https://docs.rs/crate/leptos/0.8.23) | GPUI reuses desktop views with WebGPU or WebGL2. Leptos needs semantic DOM views. | Test screen readers, keyboard focus, CJK IME composition and selection. | Run identical chat and document traces in Chrome, Firefox and Safari, including mobile browsers. | Choose GPUI only if accessibility, IME and browser support all pass. Otherwise qualify Leptos against the same tests. |

### Platform contracts

- **Desktop** pins compatible `gpui` and `gpui_platform` releases together. Implement custom chrome around OS resize, maximize and window actions. Preserve menus, tray, badges, deep links, signed updates and an independent always-on-top call window. Assign stable AccessKit IDs to rows and controls, including selection, caret and available actions. Retain the focused row during recycling.
- **iOS** uses [objc2 UIKit bindings](https://docs.rs/objc2-ui-kit/latest/objc2_ui_kit/) with Rust delegates, collection views, text views, navigation controllers and sheets. Keep marked text and selection handles in the active native editor. Respect Dynamic Type, safe areas, interactive back and VoiceOver.
- **Android spike only** uses [Rust JNI](https://docs.rs/crate/jni/latest) to construct Views, [RecyclerView](https://developer.android.com/reference/androidx/recyclerview/widget/RecyclerView) and EditText. Generate JVM entry points for Activity, adapter subclasses, services and listeners at build time. Forward lifecycle and callbacks into Rust. JNI alone cannot subclass an adapter. Test [release shrinking rules](https://developer.android.com/topic/performance/app-optimization/jni-keep-rules), process recreation, predictive back, keyboard insets and TalkBack.
- Use platform semantics directly in UIKit and the Android prototype. Keep UI handles on the main thread. Send immutable row changes and batched commands across the boundary. Cancel work on view destruction and discard stale callbacks by generation. If the spike fails, pause Android and seek owner approval for a Dioxus mobile webview fallback under D5.

## Cargo workspace

Create a separate top-level `rust/` Cargo workspace with `rust/Cargo.toml` and a checked-in `rust/Cargo.lock`. Leave `apps/*` and `packages/*` untouched by the rebuild. They keep shipping 1.x until D9. Keep security patches and the final bridge on the 1.x release path.

Split CI by changed paths. Existing 1.x jobs use the frozen Bun lockfile, current native builds and schema checks. Changes under `rust/**` run formatting, locked builds, Clippy, tests and platform builds from `rust/`. Require Rust CI to run `cargo deny check licenses` against `rust/deny.toml` and `cargo xtask license-drift` to compare the [inventory](#d11-license-inventory) against `rust/Cargo.lock`. Both must pass on the checked-in files without regenerating them. Run both suites for shared CI, deployment or compatibility changes. Separate caches, artifacts, tags and signing jobs by line. Keep Rust builds on test channels until D9 and exclude them from 1.x installers and updates.

These are proposed package names. Each entry in braces expands to a separate crate. Only binaries choose concrete implementations. Add mobile and web packages at their milestones. Android packages remain experimental until the spike passes.

| Packages | Responsibility |
| --- | --- |
| `rust/crates/{domain,protocol,crypto}` | Typed server, account and resource IDs, invariants, versioned wire types, encryption envelopes and key-provider interfaces. No UI, network or server credentials. |
| `rust/crates/{api-client,sync,storage,storage-native,storage-web}` | Discovery, HTTP, WebSocket, backoff, subscriptions, projections, outbox and transactional storage adapters. |
| `rust/crates/{editor,documents,media,workspace}` | Block operations and position mapping, format capabilities, call state, layout tree and command routing. Put native codecs behind adapters excluded from Wasm. |
| `rust/crates/{tokens,ui-components,ui-gpui,ui-uikit,ui-android,ui-web}` | Typed tokens, component states, gestures, accessibility contracts and target renderers. |
| `rust/crates/bridge-generator` | Generate Android Activity, adapter, service and listener stubs, JNI signatures and shrinker rules. Check regeneration in CI. |
| `rust/features/{chat,calls,meetings,board,notes,github,calendar,drive,search,settings,admin}` | Each owns routes, view state, actions, validation hints and effects. Renderers supply views. Meetings links scheduled calls, call history and transcripts to call IDs. |
| `rust/apps/{desktop,mobile-ios,mobile-android,web}` | Assemble features, runtime, secure storage, push, capture, lifecycle, deep links and updates. |
| `rust/server/{api,auth,policy,postgres,objects,integrations,jobs,media-control,setup,migrate}` | Rust HTTP service, authoritative permissions, persistence, provider adapters, workers, room grants, install and import tools. |
| `rust/services/{push-relay,bot-runner,transcriber,smtp-gateway}` | Port Aulora-owned helpers to Rust. Isolate any approved bot interpreters and inference runtimes from the application process. |

Views dispatch feature commands. Features depend on domain types and ports. Sync drives storage and the API client. Server handlers share wire types and invariants but always reauthorize independently. CI compiles each target separately and rejects server dependencies in clients. Replay the same command traces against every shell.

## Workspace, tabs and split views

Use the header and `:root` of [01g Ember Loam](../../mockups/rust-app/01g-ember-loam.html) as the dark theme source of truth. Map all values and aliases into typed Rust tokens, including charcoal `bg` #17181a, Ember `accent` #ff9b68, warm `paper` #f5f1e8 and context-specific focus. Retire the old palette. Keep DM Sans, Space Grotesk, the six text sizes, 4-unit spacing grid, shape-coded presence, flat mentions and solid surfaces. In M1 design a matching light theme, then test both themes and system switching with text scaling, WCAG AA text and 3:1 control boundaries.

Port the M0a shell to the 01g layout. For later UI milestones, the header’s normative **Interaction spec (I-1 through I-16)** supplies the acceptance criteria as each feature ships. Use the [01g acceptance suite](../../mockups/rust-app/tests/01g.test.mjs) to check the reference behavior. Turn every entry under “Open items for Rust tests” into a Rust test, resolving the listed decisions as needed.

### Mockup vs build

- Switch the pane’s content when a tab is selected. The static mockup draws only one tab’s content per pane.
- Google files show save status, refresh state and revision information where available. Only Aulora Notes gets live remote cursors.
- Verify the composer focus ring at 3:1 or better against adjacent surfaces. Match the neutral divider’s 24-unit hit area and test pointer and keyboard resizing under I-14.
- Test the I-12 thread line in the GPU renderer. Draw it below the message action strip only when the viewports are adjacent and both endpoints are fully visible. Clip to the viewports and recompute on scroll, resize and reflow. Keep the line decorative with accessible links at both ends.

### Pane behavior

Switch installations in the title bar. “Show server list” adds a column to the left of the feature rail and hides the “elsewhere” activity chip. The rail follows the focused pane’s current tab across **Chat, Meetings, Board, Notes, GitHub, Calendar and Drive**. Keep active call controls and self-presence on the rail. Each Chat tab owns its directory preference (I-9). Tabs showing the same conversation share its draft and read state. Reflect operator capabilities and permissions, including disabled Board and Notes addons.

01g covers one or two panes. The proposed recursive binary split tree extends that model. Allow at most four leaves per window, each with its own tab stack. At the limit disable further splits and offer a new tab or window. Enforce the limit on restore too, collecting excess tabs in the last leaf.

```text
Window(server, account, focused_leaf, root)
Node = Split(axis, ratio, first, second) | Leaf(id, ordered_tabs, active_tab)
Tab  = (instance_id, route, resource_id, scroll_anchor, selection, history)
```

- Drop in the center to reorder or merge, at an edge to split, outside to detach. Clamp ratios to pane minima, collapse empty leaves in a split and keep the last pane open when empty (I-14). Provide keyboard equivalents, overflow, insertion markers and a separate 24-unit close target on active, hovered or focused tabs. Expose close through keyboard and assistive actions at all times.
- A server switch saves and restores that account's tree. Reject cross-account drops. Persist versioned layout and anchor IDs locally. Recheck rights on restore. Two views of one document share an edit session and undo history with separate carets. Closing the last dirty view requires saving or retaining a draft. A call belongs to the session and survives closing its tab or PiP.
- Phones show the focused leaf and a tab switcher, with the feature rail in a drawer and a persistent call bar. Back unwinds overlays and route history first. Tablets can show two leaves when both fit. Compact mode preserves hidden branches and restores them on expansion. Use native touch targets and action menus instead of hover.

## Backend and self-hosting

Today the [React web app inside Tauri](../../apps/desktop/README.md) and [Expo/React Native client](../../apps/mobile/README.md) talk to [Convex functions and Better Auth](../../packages/convex/README.md). [Compose](../../infra/docker/README.md) runs Convex locally over Postgres, with MinIO, setup, a web proxy and optional services. One installation hosts one workspace. A client can connect to several independently trusted installations.

| Option | Benefit | Consequence |
| --- | --- | --- |
| Keep self-hosted Convex and adapt Rust clients | Preserves reactive queries, existing authorization, jobs and upgrade path. Useful as a reference system during development. | TypeScript remains responsible for application behavior even behind a Rust facade. Fails the language requirement. |
| **Rust modular monolith** with Tokio, [axum HTTP/WebSockets](https://docs.rs/axum/latest/axum/extract/ws/), SQLx and Postgres | One Rust authority for identity, policy, commands, projections and workers. Keeps an operator-familiar database and object store. | Rebuild subscriptions, authentication, job recovery and compatibility. Requires a tested data import and coordinated client release. |

**D3 selects the modular monolith.** Keep Convex as a behavior reference through the transition. The existing Postgres tables belong to the Convex engine. Use a separate database and logical import.

- Publish matched, pinned Compose and Coolify images. Keep owner bootstrap idempotent, operator TLS termination, WebSocket forwarding, discovery, release-tag installs, backups and optional key manager. Setup runs migrations before readiness. Serve the upgrade page and Wasm assets from the same origin. No new mandatory Redis, cloud account or hosted sync service.
- Preserve local login, OIDC, invitation rules, session revocation, bans, roles and resource overrides. Validate input and check membership and permissions on every operation, including downloads, replay and jobs. Feature flags control presentation. Preserve server-side encryption of messages and uploads, including original envelope versions and key recovery. The operator remains trusted. This is not end-to-end encryption.
- **D7 launch check.** Require a configured outgoing SMTP relay and verify test delivery before setup or upgrade completes. Ship local email verification, self-service email password reset, TOTP enrollment and challenge, and backup code generation, use and rotation on every client. Test expiry, reuse, failed delivery and migrated factors. Password reset must never clear a second factor. Keep invitation challenges separate.
- **M2 decision on factor encryption, 28 December 2026.** Seal TOTP secrets and backup codes in the versioned text envelope, with the purpose as scope and the account as record, both authenticated. Convert imported factors from `SHA-256(BETTER_AUTH_SECRET)` only after a verified read of the old and new values. They rotate with the other sealed columns. See [the crypto crate](../../rust/crates/crypto/README.md#second-factors).
- **M2 decision on factor deletion, 28 December 2026.** Postgres triggers refuse to delete or weaken a confirmed factor without a single-use, ten-minute grant from a verified removal or recovery. The server connects as a role that can't change the triggers or grants. Test that password resets and direct writes cannot remove protection.
- Store ciphertext in Postgres and encrypted attachments in S3-compatible storage. Stage uploads, verify length and digest, commit metadata and clean orphaned objects. Authorize again before streaming. Versions of files are sealed in segments of 1 MB (`AUF2`), so that a download needs one of them in memory. A segment goes out before the whole digest could be compared, because each is authenticated in its place and bound to the digest, which was compared when the file was stored. See [the file log](../../rust/files/README.md#encryption). Keep chat search on device as in [current clients](../project-status.md).

### Discovery and version gate

Keep two distinct endpoints on the workspace origin throughout 2.x.

- **Legacy discovery.** Serve `/.well-known/aulora.json` with `apiVersion: 1`, the running `version`, `name`, `siteUrl`, `iconSeed`, `convexUrl`, `auth` and the optional public `encryption` descriptor. Preserve the [1.x allowlist](../../infra/docker/setup/well-known.mjs), including only `enabled` and `signup` under `auth.local`. Add no Rust fields. [Connect](../../apps/web/src/components/ConnectScreen.tsx) checks the API version and the [strict parser](../../packages/core/src/well-known.ts) requires a nonempty `convexUrl`. Point it at the installation's legacy public Convex origin, using the site origin on new installs.
- **Rust discovery.** From the normalized workspace HTTPS origin fetch `/.well-known/aulora-v2.json`. Require `{"apiVersion":2,"syncPath":"/v2/sync","configPath":"/v2/config"}`. Read version policy and capabilities from same-origin HTTPS config and open WSS on that host and port at `/v2/sync`. Reject cross-origin redirects and unknown versions. If v2 is invalid or unavailable, use same-origin public discovery only to identify a 1.x server under D13. Never send Rust commands to `convexUrl`.
- **Legacy notice.** [Saved profiles](../../packages/core/src/profiles.ts) can skip Connect and [reuse their stored URL](../../apps/web/src/lib/session-clients.ts). Keep DNS, TLS and proxy routes for every previously advertised Convex origin through the entire 2.x line. Serve a read-only Rust adapter for the [legacy WebSocket](../../infra/docker/nginx/default.conf.template) at `/api/<version>/sync` and legacy HTTP queries. Implement the handshake and subscription updates for `server:publicConfig` only. Return the old public shape including `features`, current version and `clientVersion.minClientVersion: "2.0.0"` so [ClientVersionGate](../../apps/web/src/components/ClientVersionGate.tsx) renders “Update required” even with an expired session. Allow anonymous config during reconnect, reject other operations independently and never accept a legacy write. Keep the adapter isolated from workspace data. Retire the adapter no earlier than the next major release with advance notice.

**M2 legacy adapter · 2–4 person-weeks.** Capture synthetic, sanitized protocol fixtures from both the bridge candidate and the oldest supported 1.x client. Pin each build and its resolved `convex` version, then refresh against the final bridge in M10. Replay HTTP queries, WebSocket connect, authentication, query-set changes, config transitions and reconnects with the original clients. After cutover return HTTP 401 on both legacy `/api/auth/get-session` and `/api/auth/convex/token` at every old auth origin. [SessionGate](../../apps/web/src/components/SessionGate.tsx) clears an invalid stored token on 401. Other errors can keep retrying as if the outage were temporary. Test stale credentials and in-flight refresh through token clearance to anonymous config and the update screen without a retry loop. Keep v2 auth separate.

**2.0 client on a 1.x server (D13).** If valid legacy discovery confirms version 1.x, stop before authentication or sync and show “This server runs Aulora 1.x. Ask its operator to upgrade to 2.0.” Offer no browser fallback. Keep the profile and retry discovery on reconnect. Once v2 is available, require fresh login. If neither document establishes a version, report a discovery error and allow retry. Test both outcomes at M2.

### Cutover contract

**One operator cutover after D9.** Rehearse in M0–M2 and M5, repeat on release candidates at M10. Follow [release compatibility](../releases.md), [Convex upgrade checks](../convex/README.md) and the [audit checklist](feature-audit.md#rewrite-risks-and-acceptance-gates).

1. **Prepare the bridge.** Update older installations through the supported 1.x upgrade path, finish backfills and verify the final bridge version before export. Reject any other source manifest before writing. Keep skipped-version fixtures on the 1.x side. Ship a compatible local recovery/export screen for all legacy platforms. Recommend the bridge via `AULORA_RECOMMENDED_CLIENT_VERSION`. Publish the breaking marker, downtime, migration steps, minimum version and rollback limits.
2. **Drain before blocking.** Verify working signed desktop downloads, iOS and Android distribution (or approved fallback), browser bundle and guest entry. Stop new submissions, drain authorized queued writes on Convex and reconcile acknowledgements. Preserve unsent and ambiguous items locally for export, using the bridge for browser exports before reload and retaining native recovery for offline devices returning after the flip. Never automatically replay legacy writes. Require users to check history, confirm the account and resubmit explicitly. Preserve access to recovery without workspace entry.
3. **Gate on the old server.** Freeze existing sockets, jobs and writes server-side, drain calls and pause external deliveries. Set `AULORA_MIN_CLIENT_VERSION=2.0.0` on the bridge before switching. Verify update, reload, store and recovery actions. Keep the same minimum on the legacy adapter. No platform has to wait for a replacement after migration.
4. **Restore into isolation.** Capture [backups](../../apps/docs/content/backups.md), configuration and separate keys. Inventory the [logical export](https://docs.convex.dev/cli/reference/export) and separately capture any missing Better Auth component data, file storage and external objects. Checkpoint bounded imports with stable IDs. Interrupt and resume. Recover password and provider identities, preserve two-factor protection, expire sessions and require proven recovery for incompatible credentials. Compare workspace description, unread state, jobs and permission decisions including overrides, private access and temporary bans with reason and expiry. Decrypt restored attachments and thumbnails with historical keys and compare digests. Suppress external effects.
5. **Verify and switch.** Test login, history, calls, reconnect across a missed event, duplicate sends, lost acknowledgements and access revoked while offline. Stop on any unexplained mismatch. Switch traffic once while frozen. Before reopening writes, rollback restores the frozen stack and version policy. Afterwards freeze again and reconcile the new write journal or repair forward. Keep the old stack offline until recovery sign-off.

### Client replacement during cutover

Stage the following paths on test channels in M5. Release through the existing channels only when D9 passes. Keep the bridge available separately for recovery. Test native upgrades from both the bridge and earlier builds that missed it while offline, with what [the handoff](client-handoff.md#where-the-native-files-are) promises for each.

**Desktop verification.** Publish a signed release manifest binding version, platform, architecture, filename and SHA-256 for each installer and AppImage. Distribute verification commands and the release key fingerprint through an independent trusted channel. Before launch or installation, verify the manifest against the pinned key, then match the requested target and artifact digest. For fresh installs the gate is that **documented verification commands fail closed** on missing or invalid signatures, wrong targets and changed bytes. Test OS rejection separately where policy enforces macOS notarization or Windows Authenticode. Preserve the Tauri updater’s independent signature check.

**Debian distribution.** Ship a signed apt repository with a dedicated `signed-by` keyring under `/etc/apt/keyrings/`. Verify its fingerprint independently. Publish only the Debian package verified against the signed release manifest. Require [apt archive authentication](https://manpages.debian.org/stable/apt/apt-secure.8.en.html) for the signed repository metadata and its chain of index and package hashes. Use the repository for fresh installs and upgrades. A standalone package install bypasses that chain.

| Client | In-place replacement and recovery |
| --- | --- |
| macOS, Windows and Linux AppImage | Publish [Tauri-compatible GPUI update artifacts](desktop-packages.md) through [a feed of their own](releasing-2.md#where-servers-and-apps-look), never through 1.x’s `latest.json`, which reaches people whose server still runs 1.x. The bridge uses the new feed once a server requires 2.0.0. Sign with the same updater key and preserve OS signing identity, application identity, install location, profile directory and deep links. Verify download, signature, restart and the next GPUI update. |
| Linux | Install the Debian package verified against the signed release manifest via the signed apt repository. Test an in-place upgrade preserving package name, paths and user data. |
| iOS and Android | Replace Expo in place on the same store listings, in [the channels that the owner sets](releasing-2.md#the-channels-in-the-stores). Preserve the [iOS bundle ID and Android package name](../../apps/mobile/app.json) (`dev.spwnd.aulora` on both), signing team, entitlements and Android app signing key. Increase build numbers and version codes. Verify sandbox continuity and store deep links. |
| Web | Export drafts and unresolved sends through the bridge before reloading on the same origin. Retire stale service-worker assets. The page speaks only to its own server, so the profiles that 1.x saved in the browser become a list of links to the other servers. The 2.0 web client cannot recover unexported 1.x drafts or sends. |

**Profile handoff.** The bridge reads `aulora.profiles.v1` and `aulora.activeProfile.v1` from [WebView or browser localStorage](../../packages/core/src/profiles.ts) and [Expo AsyncStorage](../../apps/mobile/src/lib/profiles.ts). On native clients atomically refresh a versioned, app-private `migration/v1/profiles.json` under the existing app data directory at startup and on changes. In 2.0 import once transactionally, preserving normalized server addresses, display names and active selection. Name every workspace whose address 2.0 can't open, and never merge two of them. Revalidate each origin under the [version gate](#discovery-and-version-gate), report malformed entries, deduplicate on retry and require fresh login. Never carry over cookies, tokens or cached endpoints. Web reads only the two profile keys for this handoff. For missed native bridge launches, phones use a one-time local reader of the preserved Expo store. The desktop has no reader for the WebView store: 1.x's updater always goes through the bridge, so only an install by hand can miss it. It keeps that store untouched, and says how to get back workspaces and unsent messages by opening the bridge once. Offer re-entry of the address.

**Bridge export.** Keep profiles and unsent work separate. Preserve a private recovery snapshot of drafts and unresolved sends before replacement, including a way for whoever skipped the bridge: a reader on phones, and on the desktop the bridge itself, installed over 2.0. Offer an explicit per-account export and a separate unassigned legacy export. Write `aulora-recovery-<date>.zip` with a versioned manifest, text and available local attachments to a user-chosen desktop destination, iOS Files or Android document picker, or browser Downloads. Identify missing files and uncertain sends. Warn about private content, exclude credentials and keep local originals until the user confirms recovery. Verify offline access to the archive after replacement. Never auto-send it.

## Realtime and offline behavior

**One session per server and account**, shared across windows. Read the authorized bounded snapshot and its per-stream high-water marks in one read-only `REPEATABLE READ` transaction.

- [Lock](https://www.postgresql.org/docs/current/explicit-locking.html) affected rows with `FOR UPDATE` in one order across commands. Claim the command receipt first. Take policy and resource rows in stable table/key order, then file heads by ascending ID, link rows by ascending ID, staged rows by ascending key and finally stream heads by ascending `(workspace ID, stream ID)`. Create missing stream heads in that order. Restart if the set expands. Validate versions, increment each stream head under lock, append ordered events and commit state and receipt together. Retry serialization failures and deadlocks from the start with bounded jitter and the same ID.
- Keep receipts for **at least 30 days after commit**. Bind new operations to a server-issued retry epoch valid for at most 14 days. Reject expired epochs even after receipt cleanup. Reconcile older drafts against history before explicit resubmission. Never quietly mint a new ID for an uncertain send.

Use [Postgres LISTEN](https://www.postgresql.org/docs/current/sql-listen.html) and NOTIFY only to wake readers. Register first, then drain durable events after the cursor and periodically catch up. Bound socket queues. Resume after disconnect, deduplicate repeats and resnapshot on gaps or expired history. Include deletion markers. Use separate expiring presence, typing and cursor signals. Recheck access before delivery, invalidate active scopes on policy changes and purge disallowed cached content and search entries on notification or reconnect. Offline devices cannot observe immediate revocation. Limit cached access with an expiring offline lease.

Start with the existing 100-message tail (`MESSAGE_PAGE_SIZE` in [use-channel.ts](../../apps/web/src/lib/use-channel.ts)) per visible conversation, indexed keyset history pages and batched hydration. Share identical subscriptions and release hidden ones after a bounded grace period. Measure rows by message ID, width, font scale and content revision. Invalidate heights after image loads, preserve the first visible ID and offset on prepend, and follow the tail only while pinned. Keep live regions quiet when loading history.

Use a transactional store per native account. Encrypt records, journal, search index, attachments and drafts. Use SQLite on macOS, Windows and Linux under D11. Use platform storage adapters on phones. Commit projections and cursors together. Persist optimistic sends in an outbox before rendering them as queued. Retry network failures with jitter and the same operation ID. Surface denied or conflicting writes for resolution. Refresh sessions without tearing down views. Revalidate before draining on foreground. On logout revoke the device, destroy local keys and clear that account. The [push relay](../../infra/push-relay/README.md) carries content-free wakeups. Fetch authorized data after wake and tolerate duplicates.

## Voice, video and meetings

**Proposed 2.0 scope** includes desktop and web audio/video, browser guests and calls on both phones with everything that 1.x has: sound that goes on when the phone is locked or another app is in front, others' cameras and shared screens, the own camera, PiP and sharing the phone's screen. Include device selection, Bluetooth, interruptions, mute, join, leave, reconnect, TURN and desktop PiP. Qualify desktop screen/system audio sharing separately. Scheduling grants no room access. Add explicit host mute, removal and room lock with server checks, audit and rejoin tests.

**D6 retires [peer mesh](../../apps/docs/content/self-hosting.md).** Self-hosted LiveKit carries all media, including two-party calls and shares. Without it advertise calling disabled, disable join and ringing, and refuse room grants. Test chat in that configuration. During outages report unavailability and never fall back to direct media.

**Operator release gate.** Record SFU transfer and compute samples during M0e. At M3 and again before 2.0 run 30-minute 2- and 8-person rooms on the M0 server, with audio alone and with 720p30 cameras, both directly to the SFU and through forced TURN. Publish per-case ingress, egress, peak Mbps, GiB per participant-hour, CPU, peak memory, port/TLS setup and a cost worksheet using disclosed compute and transfer rates. Include TURN separately without double-counting billable traffic. Block release on missing measurements, dropped rooms, or SFU CPU above 80% of allocated CPU capacity over any rolling 60-second window (same normalization as M0e). Resize and rerun before publishing a supported capacity.

- Mint room- and identity-bound tokens server-side only after authorization, **TTL ≤10 minutes**. [Self-hosted LiveKit cannot immediately invalidate issued tokens](https://docs.livekit.io/frontends/reference/tokens-grants/). Expiry does not disconnect active participants. Account for SFU-refreshed tokens on reconnect.
- On access loss deny reissue, persist the revocation and call [`UpdateParticipant` or `RemoveParticipant`](https://docs.livekit.io/reference/other/roomservice-api/) to narrow permissions or eject. Retry failures, reconcile joins and reject stale seats. Test original and refreshed stale tokens before and after expiry. A valid token can briefly rejoin. For strict exclusion, move authorized peers to a new room generation and stop media in the old one. Block release if revoked users can receive new protected media.
- Prototype the [Rust SDK](https://github.com/livekit/rust-sdks) and [mobile audio](https://github.com/livekit/rust-sdks/blob/main/examples/mobile/src/lib.rs) on real devices. Rust owns seats, ringing, capture and audio focus. Keep only the latest decoded frame per visible tile. Measure BGRA copies, drops, memory and battery. Keep audio independent of rendering.

**Media estimates** in person-weeks. The first one is part of 2.0 now, as is the service with its notification on Android. Neither is in the totals of M6 and M8 yet, and nobody has estimated PiP and sharing the screen of a phone. CallKit, PushKit and ConnectionService are post-2.0 extensions. The browser SDK is included in M9.

| Work | Effort |
| --- | --- |
| Mobile camera capture and playback | 6–10 per OS |
| iOS CallKit and PushKit | 5–8 |
| Android ConnectionService and background service | 5–8 |
| Rust/Wasm LiveKit SDK using browser WebRTC | 12–20 |

Test background wake, audio interruption and SFU protocol upgrades separately. Browser calls and guest links must pass before D9.

## Documents inside Aulora

Resolve an Aulora file by workspace, file ID and immutable revision. Resolve a Google-native document by account, grant and Drive ID. Check access and inspect content before choosing a renderer. Show local save and Drive sync status separately. A disconnected link must never block an authorized Aulora save. A tab advertises **view**, **edit original**, **save copy** or **unsupported** for the actual file. Show the reason when an operation is unavailable. Never follow a Drive viewer link, launch an external editor or silently convert an original.

The Rust editor stores stable block IDs for headings, paragraphs, lists, checklists, tables, inline marks, comment anchors and opaque unsupported objects. Commands operate on selections with undo groups. Map grapheme boundaries to UTF-8 byte offsets and provider UTF-16 indices explicitly. Keep IME preedit local until committed. Render a caret, selection and active formatting state from that model. Preserve [Markdown notes and revision history](../../apps/docs/content/notes.md) during import. Under D12/D15 a stale Aulora file save becomes a sibling off the opened revision. Keep the current head and show both versions for explicit resolution. Later use [Yrs Awareness](https://docs.rs/yrs/latest/yrs/sync/awareness/struct.Awareness.html) for ephemeral collaborator cursors **only in Aulora Notes**. The [Docs](https://developers.google.com/workspace/docs/api/reference/rest), [Sheets](https://developers.google.com/workspace/sheets/api/reference/rest) and [Slides](https://developers.google.com/workspace/slides/api/reference/rest) REST APIs expose no live collaborator cursor feed. Show save and refresh state there.

| Format | Required in desktop 2.0 | Concurrency and fidelity |
| --- | --- | --- |
| Google Docs | Edit [tabs](https://developers.google.com/workspace/docs/api/how-tos/tabs), paragraphs, headings, lists, tables and styles using tab IDs and [UTF-16 ranges](https://developers.google.com/workspace/docs/api/concepts/structure). | Send [`targetRevisionId`](https://developers.google.com/workspace/docs/api/reference/rest/v1/documents/batchUpdate) so Google merges concurrent changes. Read back the result. If the base is too old, reload and rebase with conflict review. |
| Google Sheets | Virtualize both axes. Edit values, formulas, formatting and sheet structure using narrow [ranges](https://developers.google.com/workspace/sheets/api/reference/rest/v4/spreadsheets.values/batchUpdate). Use RAW for literals. | [Atomic batches](https://developers.google.com/workspace/sheets/api/reference/rest/v4/spreadsheets/batchUpdate) have no revision precondition. Overlapping writes are last-writer-wins. Warn on detected changes, reread and offer recovery. No unattended offline overwrite. |
| Google Slides | Add and reorder slides, edit text, move and resize shapes and style elements by [object ID](https://developers.google.com/workspace/slides/api/reference/rest/v1/presentations/request). | Send [`requiredRevisionId`](https://developers.google.com/workspace/slides/api/reference/rest/v1/presentations/batchUpdate), refresh and reconcile on mismatch. Preserve untouched masters and animations. |
| Office | Edit DOCX paragraphs, styles and tables, XLSX sheets, cells, formulas and formats, PPTX slide order, text and geometry. Save in the original format as a new Aulora revision under D12. | Preserve the full package structure. Block unsafe edits with a reason. A CSV export, Notes copy or preview cannot satisfy D4. |
| PDF | Use [pdfium-render](https://github.com/ajrcarey/pdfium-render) with pinned C++ [PDFium](https://pdfium.googlesource.com/pdfium/+/refs/heads/main/LICENSE) and third-party notices. Tile pages, select text, highlight, draw ink, add comments and export annotated PDFs. | Commit annotations as Aulora revisions, preserve the source, reopen exports in independent readers and check print output. No signed-original modification, redaction or arbitrary reflow. |
| Images | Decode [PNG, JPEG and WebP](https://docs.rs/image/latest/image/codecs/) at bounded resolution. Zoom, rotate, crop and save an Aulora revision. | Later add markup, color-management tests and additional codecs. |
| Plain text, Markdown, CSV and code | Edit UTF-8 with undo, search and line-ending preservation. Show a grid for CSV. Save edits in the Aulora revision log. | Large-file paging, more encodings and semantic code tools later. Never execute file contents. |

**Snapshots.** Use [Drive exports](https://developers.google.com/workspace/drive/api/guides/ref-export-formats) for snapshots or previews. [files.export](https://developers.google.com/workspace/drive/api/reference/rest/v3/files/export) caps results at 10 MB. Fall back to structured reads or a visible limitation.

### Authoritative Office and PDF revisions

Before editing a picked non-Google file, confirm the Aulora destination, readers and any outbound sync. Import the verified original as revision one. Start local uploads the same way. Offer optional two-way links for Office files and PDFs. Picked CSV, plain text, Markdown, code and images are **import-only** in 2.0. Their edits use the same Aulora revision log and never write back to Drive. Google-native Docs, Sheets and Slides remain in Drive without conversion. Sheets last-writer-wins describes our serialized overlap tests, not a guarantee of ordered delivery from Google.

1. **Stage immutable bytes.** Return the opened revision ID to the editor. For each save or import validate the format, length and digest and encrypt the bytes. Before upload, commit a staged-object row with a fresh immutable key, digest, save ID and lease expiry. Upload to S3/MinIO and verify durability and integrity before attempting publication. Renew only a live lease. Retry an expired stage with a fresh key.
2. **Use one guarded commit.** Saves, imports (including pulls and race recovery), forks, resolutions and push receipts use the [command pipeline and lock order](#realtime-and-offline-behavior) with `SERIALIZABLE` and bounded retries. Enforce `UNIQUE (file_id, save_id)` with a payload digest and stored result. For imports deduplicate by `(link_id, drive_file_id, remote_revision_id)` so the original and conflicted copy have separate histories. Serialize per file across links. Recheck authorization on every attempt. Reject mismatched reuse and return the original result for authorized duplicates before requiring another upload.
3. **Publish atomically.** For each new object require its locked stage to be live, unclaimed and verified for this save. Convert it into a reference. Append parents, author or import origin, key, digest and time. Advance the head only if the opened base still matches. Otherwise preserve a sibling off its base and alert the editor. Explicit conflict imports always stay on the designated branch. Commit receipts, revisions, gaps, any common-pair transition (or frozen pair and branch tips), ordered stream events and delivery or notification jobs in this transaction. Subscribers see head advances and conflicts. Acknowledge only after commit.
4. **Resolve explicitly.** Show authorized editors both versions with compare, download and keep both. **Merging by hand isn’t offered in 2.0** (lead decision · 28 December 2026): keeping both loses nothing, and either file can take over what the other one has. The log and the server accept a merged version already, see [the backlog](../../rust/BACKLOG.md#files-section-of-the-native-apps). Guard the selected outcome against both tips and append a resolution with both parents. Keep both also forks the other version into a new Aulora file with confirmed access and no inherited sync link. For linked divergence enqueue [resolution delivery](#two-way-drive-sync). Never auto-promote an unresolved sibling.
5. **Retain and collect.** Keep all versions unless the operator sets retention. Require at least 30 days and through explicit resolution, whichever is later. Protect heads, unresolved branches, bases of open gaps, common bases and pending deliveries. Log expiry and remove references transactionally. After the last reference expires, defer physical deletion for at least the full backup retention period and through any active backup. In a transaction claim only expired, unreferenced objects with `FOR UPDATE SKIP LOCKED`, rechecking eligibility under lock. A claimed key can never be published or reused. After commit delete objects and retry failed or interrupted deletes from durable claims. Sweep late uploads against claim tombstones.
6. **Restore consistently.** Snapshot Postgres before the bucket. Preserve matching keys separately. On isolated restore verify every referenced object key and digest against the database snapshot before enabling writes, sync or collection. Reconcile surplus objects as unreferenced stages. Stop on missing or corrupt data.

D15 protects committed Aulora versions throughout retention. D16 recovery of an unseen remote edit depends on Drive history.

**File safety.** Bound decompression, dimensions, page count and CPU. Disable PDF scripting, macros and external resource loads. Isolate parsers where the OS permits and fuzz with synthetic malformed inputs. The file log’s [type check](../../rust/files/README.md#type-check) is no decompression limit: every parser that opens a package must cap the bytes it actually inflates.

### Office and PDF fidelity workstream

Budget 42–67 sequential person-weeks within M4, including the revision store, guarded saves, fixture design, rendering and independent verification. Start the riskiest sample in M0. Treat these as engineering estimates. Delay 2.0 if the corpus fails.

- **Choose targeted Rust OOXML edits.** Keep original package entries, relationships and unknown XML. Use [zip](https://docs.rs/zip/latest/zip/) and [quick-xml](https://docs.rs/quick-xml/latest/quick_xml/) to patch only affected nodes and dependent references. Read the opened server revision, validate the result and stage a separate immutable object. Use [docx-rs](https://github.com/bokuweb/docx-rs), [umya-spreadsheet](https://docs.rs/umya-spreadsheet/latest/umya_spreadsheet/) and [powerpoint-ooxml](https://docs.rs/powerpoint-ooxml/latest/powerpoint_ooxml/) for typed reads and trial writes against fixtures. Never assume a whole-model rewrite preserves unknown parts.
- [calamine](https://docs.rs/calamine/latest/calamine/) reads spreadsheets and [rust_xlsxwriter](https://docs.rs/rust_xlsxwriter/latest/rust_xlsxwriter/) creates new ones. That pair alone cannot edit existing workbooks. A sandboxed [LibreOffice](https://help.libreoffice.org/latest/en-US/text/shared/guide/ms_import_export_limitations.html) service can compare previews but conversion risks layout changes. Use this approved service as an isolated rendering oracle. Only Rust writes the package.
- **Acceptance corpus.** Run no-op and targeted edits on synthetic DOCX with headers, nested tables, comments and images, XLSX with multiple sheets, cross-sheet formulas, named ranges, charts and merged cells, and PPTX with masters, notes, media and transitions. Compare untouched part digests, XML relationships, rendered pages and intended changes. Reopen in Word, Excel and PowerPoint without repair prompts. For rotated, scanned and mixed-size PDFs verify annotation positions, text, page count and intact source after export. Include corrupted inputs, interrupted saves and concurrent changes. Repeat the [M0d proofs](#reproducible-evidence) for all four formats. Reopen committed server bytes, both branches and the resolved version after restart and restore. Check digests, access, copy visibility and notifications. Any lost save or silent divergence blocks release.

## Google and GitHub connections

Use a **server-brokered authorization code flow** for each self-hosted origin. Operators register their own Google OAuth clients and GitHub App with exact HTTPS callbacks. Keep integrations optional for local or private installations. Show which server will hold the grant before connecting. Linking a provider never changes the user's Aulora sign-in identity or shares their files with a channel.

1. **Client.** Start a short-lived transaction tied to the signed-in device, workspace, provider and requested capabilities. Use the system authorization session per [Google policy](https://developers.google.com/identity/protocols/oauth2/policies). The client observes completion over its authenticated connection. No provider tokens, app secrets or reusable login credentials in redirect links. A ban on even system consent would prevent interactive Google linking.
2. **Server.** Bind single-use state to that transaction, use S256 PKCE where supported, verify the callback and exchange codes server-side following [OAuth security guidance](https://datatracker.ietf.org/doc/html/rfc9700), [Google web-server flow](https://developers.google.com/identity/protocols/oauth2/web-server) and [GitHub App user flow](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app). Confirm the selected provider account before activating. Encrypt grants per user and provider with separate key material. Keep signing keys in the server secret store. Serialize refresh, replace rotated tokens atomically and redact codes, URLs and tokens from logs.
3. **Local secrets.** Store only Aulora session renewal material and wrapped cache keys in [Apple Keychain](https://developer.apple.com/documentation/security/keychain-services), Android app-private ciphertext protected by [Keystore](https://developer.android.com/privacy-and-security/keystore), Windows Credential Manager or Linux Secret Service through [Rust keyring adapters](https://docs.rs/keyring/latest/keyring/). Fall back to memory and reauthentication if secure storage is unavailable. Browser sessions use secure HttpOnly same-site cookies and CSRF protection. Never persist provider tokens on clients.
4. **Disconnect.** First show the [affected Drive links](#google-picker-and-per-file-grants). Revoke provider credentials where supported, cancel watches and jobs, invalidate projections and purge provider caches on connected devices. Keep imported Aulora revisions under their own ACL and retention policy. Handle revoked consent as a reconnect prompt. Keep workspace membership and provider ACL checks separate on every fetch and write.

### Google Picker and per-file grants

**Q5 closed by D15.** Each operator registers a broker, consent screen and exact HTTPS callback. Complete applicable branding and basic verification. The only Drive scope is [non-sensitive `drive.file`](https://developers.google.com/workspace/drive/api/guides/api-specific-auth). Use a dedicated OAuth client for Drive and Picker in its own Google Cloud project, separate from Calendar and sign-in. [Google revocation](https://developers.google.com/identity/protocols/oauth2/web-server#tokenrevoke) affects the user’s grants across clients in the project. Show authorized picked and app-created files in Drive. Reopen Picker to add existing files. No whole-Drive browser, search or directory import.

While the user grant, account access and file capabilities remain valid, this scope permits ongoing [reads](https://developers.google.com/workspace/drive/api/reference/rest/v3/files/get), [updates](https://developers.google.com/workspace/drive/api/reference/rest/v3/files/update), [creation](https://developers.google.com/workspace/drive/api/reference/rest/v3/files/create), [start tokens](https://developers.google.com/workspace/drive/api/reference/rest/v3/changes/getStartPageToken) and [Changes reads](https://developers.google.com/workspace/drive/api/reference/rest/v3/changes/list). The three Google editor write methods above accept it too. Method authorization alone cannot establish complete event delivery or grant access to a selected file’s parent.

**Disconnect and reconnect.** Before confirmation show every personal and workspace link affected by the grant, its writer and any independently shared copies. Pause jobs, settle or flag uncertain writes, invalidate cursors and warn about copies that will need manual permission management. Treat revocation as loss of [per-file access](https://developers.google.com/workspace/drive/api/guides/api-specific-auth). Consent alone does not restore picked files. Retain the expected IDs securely. Require the same account to re-Pick them, reject substitutions, verify each with [`files.get`](https://developers.google.com/workspace/drive/api/reference/rest/v3/files/get), then reconcile permissions, copies, cursors and both heads before resuming each verified link. Leave missing or denied links paused.

### Two-way Drive sync

- **Authority.** Default to a private link using the owner’s grant. A workspace link requires explicit approval from a workspace manager and the named Google account holder. Record the destination and audience and show contributors where edits go. Every push runs as that holder, including coworkers’ edits. Audit editor and writer separately. Recheck Aulora export rights, Drive capabilities and audience on each job. Pause on changes pending review. Never borrow another grant. Rebinding requires approval, Picker and reconciliation.
- **Durable state.** Enforce one link authority per `(workspace_id, aulora_file_id, drive_file_id)`. Two grants picking the same pair share one writer, cursor reconciliation queue, import ledger and echo receipts. Keep grant access checks separate. Serialize jobs per file and per link, using durable claims and checking the generation on commit. Never hold database locks across provider calls. Store parent, shared drive, common Aulora revision and [Drive head, version and checksum](https://developers.google.com/workspace/drive/api/reference/rest/v3/files), branch tips, pending operation ID, expected digest, returned revision or copy ID, retry time and status. Journal intent before sending. Reconcile uncertain acknowledgements against receipts and bytes before retrying. Suppress only a verified echo matching authority, target ID, revision and digest. Never skip changes by author alone or push an import back to its source.
- **Discovery.** Capture a user start token per grant before initial reconciliation. Derive shared-drive logs only from stored link metadata for picked or app-created items (`sharedDriveId` from Drive’s `driveId`, plus known parent metadata). Never enumerate with [`drives.list`](https://developers.google.com/workspace/drive/api/reference/rest/v3/drives/list), which requires restricted scopes. Under `drive.file` call [`changes.getStartPageToken`](https://developers.google.com/workspace/drive/api/reference/rest/v3/changes/getStartPageToken) with `driveId` and `supportsAllDrives=true`, and [`changes.list`](https://developers.google.com/workspace/drive/api/reference/rest/v3/changes/list) with `driveId`, `supportsAllDrives=true` and [`includeItemsFromAllDrives=true`](https://developers.google.com/workspace/drive/api/guides/enable-shareddrives), for each such log. Include shared items and removals. After discovering a log, take its token before reconciling linked IDs and draining changes. Filter to explicit IDs. Commit each page’s jobs and cursor together, saving `newStartPageToken` only after the final page. Replay after restart. On gaps reset the token and reconcile authorized IDs again. Periodically reread them because [changes can coalesce](https://developers.google.com/workspace/drive/api/guides/about-changes).
- **Revision observations.** Keep a durable Postgres ledger by link, target Drive ID and opaque revision ID across syncs and retries. Append source, operation, observation time, available checksum, size, modified time, observed head and page or cursor position. Record IDs from pre-check and recovery listings, head reads, upload responses and [Changes](https://developers.google.com/workspace/drive/api/reference/rest/v3/changes) entries that expose `file.headRevisionId`. Changes can show only the updated file state. Save observations with each page’s progress and before acting on a head, including the final pre-check. Retain observations across completed syncs for the life of the link and preserve the evidence behind gap and cleanup audits. Never seed production with test harness IDs. A Changes entry for a file alone does not establish a revision ID.
- **Shared drives.** Set `supportsAllDrives=true` in the provider context of **every** shared-item call, including file, revision, permission and Changes operations, retries and copy handling. Send it on the wire wherever [Drive v3 defines the parameter](https://developers.google.com/workspace/drive/api/guides/enable-shareddrives). [Revision listing](https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions/list), [reads](https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions/get), [updates](https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions/update) and [deletes](https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions/delete) expose no such query parameter. Bind those requests to the same authorized file and shared drive and verify them live.
- **Pull the current head without pinning.** Read `headRevisionId` and `md5Checksum`, download with [`files.get?alt=media`](https://developers.google.com/workspace/drive/api/guides/manage-downloads), then read both fields again. Require identical metadata pairs and a matching MD5 of the bytes before computing the local digest. Discard unstable reads and retry from the first read. Pause visibly on exhausted retries. Never pin on this path.
- **Classify against the common pair.** For a remote-only edit use the [guarded commit](#authoritative-office-and-pdf-revisions) off the common Aulora base. Advance the pair on convergence. If a racing local save won or both sides already advanced independently, preserve the Drive edit as a sibling, leave the original untouched and enter `Diverged`. A local save never depends on Drive history.

#### D16 local-only push

1. **Prepare.** Drain the link’s pending changes and check the queued local head and common pair. Open a [resumable](https://developers.google.com/workspace/drive/api/guides/manage-uploads) [`files.update`](https://developers.google.com/workspace/drive/api/reference/rest/v3/files/update) session on the **same Drive file ID**. Send all but the last chunk. For a single chunk hold the entire payload. Page through the current revision list and save the baseline before the final check.
2. **Check again and finish.** Drain again. Revalidate authority, generation and queued head. Compare both `headRevisionId` and `md5Checksum` with the expected Drive base P. Abandon the session on any failed check. Pull and reclassify on change or pause visibly if evidence is missing. Otherwise record P and send the final chunk immediately. A Drive edit B can still become head after this pre-check and be displaced by upload U before completion. The window runs from pre-check to upload completion and can grow with payload size and latency. Holding only the final chunk limits the bytes still to send. M0f must verify the commit point.
3. **Establish U’s commit.** Persist the final upload result tied to the operation and session. Request `id,headRevisionId,md5Checksum,size,version` in the completion response. Require the target ID, a new revision U and both MD5 and size matching the queued bytes. After a lost response reconcile against the same session’s completion result or a durable receipt. Matching content alone cannot identify the writer. If commit remains uncertain, record G8, keep the last committed common pair and require visible review before another push. Never blindly resend.
4. **Inspect P–U even if the head moved.** Read the current head separately. Follow every [revision page](https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions/list), reconcile both boundaries and compare the intervening entries with the observation ledger. Exclude both endpoints and later changes. Take chronology from head and `version` observations. Use revision times as corroboration only (council decision · 21 December 2026). Opaque IDs, page order alone and [file version](https://developers.google.com/workspace/drive/api/reference/rest/v3/files) cannot establish a complete sequence. File version also counts metadata changes. Flag a known intervening ID missing from the listing as G1 and try reading it directly. Exclude known older revisions and audited D17 removals. Use G7 for missing boundaries, conflicting pages, ambiguous order or unexplained evidence without an ID. Preserve verified bytes even if placement needs review.
5. **Commit recovery per push.** In one [guarded commit](#authoritative-office-and-pdf-revisions) record the receipt, the common pair of U and its Aulora source, captures, gaps and notice jobs. For each push with captures, start a distinct unresolved branch keyed by operation off that push’s P on the Aulora side. Chain only that interval’s ordered captures, oldest first. Never extend a previous push’s unresolved branch. Keep the local head on the uploaded revision or its newer descendant. Neither a capture nor a gap creates a copy.
6. **Check convergence separately.** Only a fresh matching head and checksum establish that U is still current. In `P → B → U → C`, capture B off P and record U even if the first post-check already sees C. Then process C through ordinary pull and classification against U, preserving any newer local work. Never suppress C as an echo, attach it to B or resend U. Retry a failed current read visibly. Apply the separate pair rules below for copy and resolution jobs.

#### Historical capture and gaps

- **Before linking**, disclose that each capture permanently keeps one old Drive version pinned, using one of the file’s 200 pin slots and its Drive storage, charged to the [owner’s storage](https://developers.google.com/workspace/drive/api/reference/rest/v3/files) or [shared-drive organization](https://developers.google.com/workspace/drive/api/guides/about-shareddrives). Aulora keeps its own verified copy under D15 retention and never removes versions from Drive history. Show observed history depth, unpinned count, remaining pin slots and Aulora’s capture headroom below 180 pins together at link time and during sync. In both places warn that once a file has 100 unpinned revisions, the next upload can purge older revisions before 30 days. Mark incomplete counts as lower bounds and exact headroom as unknown.
- **Account for pins.** Count distinct pinned IDs across the entire file, including external and `unattributed` pins. Reuse existing pins without taking ownership. Reuse needs no slot at any count. For an unpinned B, check permission and headroom. Request a new pin only while the pinned count (`keepForever=true`) from a bracketed revision snapshot is below 180, leaving 20 slots for Drive users. The count is a lower bound. At 180 or more record G5 with reason `pin-headroom` and notify the editor. A concurrent Drive pin can push the count past 180 between the count and Aulora’s pin, which is acceptable. After a refused pin, reread: a lower bound of 200 or more is G5 `pin-limit`, otherwise G3. Undercounting can leave Drive users fewer than 20 free slots. Otherwise persist intent with file, revision, operation, writer and prior flag, then request [`keepForever=true`](https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions/update). Save the acknowledgement and verify the flag. [Revision metadata](https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions) has no pin-owner field. Require evidence that Aulora effected the transition for `owned`. Live grants cannot provide it, so live pins are never `owned`. Even a successful update returning true can race an external pin. If attribution is ambiguous, including intent followed by a lost acknowledgement and observed true, persist `unattributed` across restarts. Never promote it by retry or inference.
- **Capture B.** Drive [requires a pin](https://developers.google.com/workspace/drive/api/guides/handle-errors#download-restricted-revision) to download an older blob. Fetch [`revisions.get?alt=media`](https://developers.google.com/workspace/drive/api/guides/manage-downloads) by exact ID, verify MD5 and size against revision metadata, then stage and publish the verified bytes. Never publish a failed verification.
- **D17 cleanup.** Drive [rejects clearing the flag](https://developers.google.com/workspace/drive/api/guides/handle-errors#illegal-keep-forever-modification). Never unpin. A separate job may [permanently delete](https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions/delete) only the exact old blob revision Aulora pinned. Live grants cannot prove ownership, so on live grants this job never deletes. Only synthetic fixtures exercise deletion. Recheck authority, non-head status, the original job’s proof of ownership, verified durable log bytes and explicit resolution of the associated branch before every attempt. An acknowledged loss cannot substitute for stored bytes. If any check fails, retain the pin. Never delete external or unattributed pins, even at capacity. Journal intent and outcome, reconcile uncertain results by ID and refresh headroom before counting a freed slot. Cleanup never deletes Aulora history.
- **Notices.** Queue one durable Aulora inbox notification per push branch or conflict per recipient, listing every captured revision. A gap recorded with a capture appears as a line inside that notification, such as “Aulora couldn’t prove where this version falls in the file’s history”. A gap without a capture gets its own notification. Every gap keeps its own ledger and audit entry. Direct recipients to the preserved branch or Drive version history. Notify the Aulora editor and each authorized Drive author mapped through a verified linked account. Google supplies [`lastModifyingUser`](https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions) only for signed-in users. For an unknown author, missing account or failed delivery, route to the authorized grant holder, then the link owner. Recheck access, deduplicate recipients and audit the intended role, fallback reason, actual recipient and outcome. Surface undeliverable jobs for review without disclosing content. Require delivery to both in the controlled success case. If no authorized recipient is reachable, audit a terminal delivery failure.
- **Residual risk.** [Google typically keeps unpinned older blob revisions for 30 days](https://developers.google.com/workspace/drive/api/guides/manage-revisions). Once a file has 100 unpinned revisions, another upload can trigger earlier purging. Listings can omit entries. Disclose at link time that a write leaving no observable trace in history, head reads or Changes can escape detection and recovery. This includes a stale Aulora worker completing an abandoned upload after a scheduler pause, within the same limit accepted for the [M0b delivery lease](#m0b-delivery-lease-assumption). A prior observation makes an omission auditable even after restart. Absence of evidence cannot certify complete history.

#### Gap reasons and fault fixtures

Run one isolated fault per reason in both M0d and M0f on each drive type. Record the specific failed step and provider response. G1 covers a known omission even if direct recovery later succeeds. G2 covers a listed revision that disappears during recovery. For an unproven upload use G8 before attempting interval classification.

| Reason | Single fault fixture | Expected evidence |
| --- | --- | --- |
| G1 · Observed revision omitted | F1 · Persist B from a production recovery page, restart and omit B from the replayed listing. | Recover B’s ID from the ledger, record the omission and attempt direct retrieval. |
| G2 · Listed revision lost | F2 · Purge listed B before pinning while file access remains valid. | Record the unavailable ID and failed lookup. |
| G3 · Pin denied or failed | F3 · Deny `revisions.update` for unpinned B with capacity available. | Record pin denial without claiming ownership. |
| G4 · Download denied or failed | F4 · Allow the pin and deny the media read. | Record download denial and retain the pin. |
| G5 · Pin headroom or limit | F5 · Occupy 180 pinned slots with B unpinned. | Record `pin-headroom` without a pin request or eviction. A pin refused at Drive’s 200 limit records `pin-limit`. |
| G6 · Byte verification failed | F6 · Return same-length bytes with a different MD5 from `revisions.get`. | Record the mismatch and reject the bytes. Treat size mismatch identically. |
| G7 · Interval unverifiable | F7 · Withhold boundary P from recovery pages after proving U. | Record the uncertain interval even with no intervening ID known. |
| G8 · Upload commit unverifiable | F8 · Lose the completion response and make session reconciliation inconclusive. | Record the uncertain write, preserve the pair and block automatic resend. |

After bounded retries close each failed job with a durable gap containing link, target, operation, base, known IDs, time window, reason and supporting observations. Keep any verified captures. For G1–G7 continue sync from the established U on an ordinary push. For G8 reconcile the write before advancing. An authorized user may supply missing bytes for a guarded sibling import off the recorded base or acknowledge loss. Append recovery or acknowledgement to the permanent audit without erasing the gap. A notice, acknowledgement or listing never proves a commit or restores bytes.

#### Pre-push divergence and resolution

- `Diverged{aulora_branch, drive_branch, copy_id}`. Enter only when independent changes are detected before push. Freeze the common pair and pause ordinary in-place pushes to the original. Chain later edits on their respective branch tips. Show authorized users both branches and repeat unresolved conflict reminders until resolution.
- **One copy.** Leave the original untouched. Create one named Drive conflicted copy of the Aulora branch. Persist a [generated ID](https://developers.google.com/workspace/drive/api/reference/rest/v3/files/generateIds) before creation and check it before retrying. Update that same ID with `drive.file` using the full D16 procedure, including the final pre-check against the last verified copy head and checksum, post-check, capture and gaps. On a pre-existing copy edit, abandon the upload, preserve the edit and require review. For a proven copy upload record its receipt and expected copy head at U. If C is already current, preserve it as a later copy edit and require review. Base any captured branch on the prior copy’s Aulora revision. Keep the original pair frozen and never create another copy.
- **Equivalent access.** Check [permissions](https://developers.google.com/workspace/drive/api/reference/rest/v3/permissions/list), inheritance and sharing capabilities before sending bytes. Use the original parent only when safe and authorized. Otherwise stage privately and [share](https://developers.google.com/workspace/drive/api/reference/rest/v3/permissions/create) where permitted. Match direct, inherited and group readers and preserve [permission expiry](https://developers.google.com/workspace/drive/api/guides/manage-sharing) with `expirationTime`. Track independent grants on each copy, even after resolution. Reconcile on original or copy access changes, at expiry and periodically. Remove stale grants promptly. If equivalence cannot be maintained, withhold delivery, restrict access where possible and alert the grant holder to repair any remaining exposure. Never count a private or over-shared copy as delivered.
- **Resolution delivery.** Enqueue one durable, guarded job for the explicit resolution. Verify both expected branch tips, the actual Drive head, copy state and permissions. Apply the full D16 push and capture procedure against that reviewed head, update the linked original and retain or rename any copy. Persist each step’s receipt and suppress verified echoes on both IDs. After interruption reconcile and resume the same job. Only after verifying matching heads and bytes and the copy outcome advance the common pair and clear divergence transactionally. If the reviewed tips change before delivery or convergence fails, remain diverged and require renewed review. A captured race or G1–G7 alone does not prevent convergence. G8 blocks advancement.
- **Lifecycle.** Recheck removals by ID. Follow moves only after revalidating parent, audience and cursor. On trash, deletion or unsharing stop writes, hide inaccessible provider metadata and offer restore or explicit relinking. Never recreate automatically or delete Aulora history. Apply the [disconnect rules](#google-picker-and-per-file-grants) on grant loss.
- **Limits.** Meter [quotas](https://developers.google.com/workspace/drive/api/guides/quotas) per project and user. Bound concurrency, coalesce redundant reads and retry rate-limit 403, 429, transient failures and timeouts with jittered exponential backoff, at most five retries per job. Bound request times and persist the deadline and retry budget across restarts. Reconcile ambiguous writes first. End an uncertain upload with G8 and visible review. For a verified write with incomplete recovery finish with a gap. Refresh expired credentials once. Pause the affected link on grant loss. Release claims on every terminal outcome.

### M0 provider prototype

Register the Drive/Picker and Calendar/sign-in test projects in week 1. Use synthetic accounts in both operator-controlled projects for the revoke test. Exercise the [desktop/mobile OAuth Picker redirect](https://developers.google.com/workspace/drive/picker/guides/desktop-mobile-picker) with `response_type=code`, `access_type=offline`, `prompt=consent`, `trigger_onepick=true` and `drive.file` alone. Set `allow_multiple=true` for multiple files. Test the [web application broker](https://developers.google.com/identity/protocols/oauth2/web-server) on every initiator. Replace `team.example` with the installation host and register the exact HTTPS callback.

| Initiator | OAuth client type and Picker redirect URI | Callback and completion |
| --- | --- | --- |
| macOS, Windows and Linux | Web application · `https://team.example/oauth/google/picker` | System browser returns to broker. GPUI observes transaction completion over its signed-in connection. |
| iOS | Web application · `https://team.example/oauth/google/picker` | Open Safari, return to the app manually and fetch the transaction on resume. |
| Android | Web application · `https://team.example/oauth/google/picker` | Open the default external browser and check status on Activity resume. |
| Chrome, Firefox and Safari | Web application · `https://team.example/oauth/google/picker` | Open a new tab. Redirect to a clean completion page. The initiating tab polls authenticated status. |

Treat redirect support on each surface as a hypothesis. At the broker validate single-use state and scope, exchange the code, verify the account via [about.get](https://developers.google.com/workspace/drive/api/reference/rest/v3/about/get) and parse callback `picked_file_ids`. Verify each ID with an authorized Drive read and confirm the selection before linking. On cancellation or missing IDs link nothing. Compare a known selection manifest with broker receipts and the client projection. Inspect sanitized network traces, app storage, logs and redirects for provider token exposure. Return only Aulora status and authorized metadata. Reject replay, substituted IDs outside the grant and cross-account completion. Unsupported redirects block M0f and require owner review. The [in-page web Picker](https://developers.google.com/workspace/drive/picker/guides/web-picker) requires a client access token for private views and is excluded.

**Picker oracle.** Run five isolated fixtures on each of eight initiators (macOS, Windows, Linux, iOS, Android, Chrome, Firefox and Safari). The broker serves all eight. Bind fixture IDs A and B to known test files before each run. Require no token exposure and compare both broker state and client results.

| Case | Required outcome |
| --- | --- |
| Single | Link exactly A once. |
| Multiple | Link exactly A and B once each, independent of order. |
| Cancel | End as cancelled with no grant activated and no links. |
| Replay of completed single | Reject the reused transaction and leave the original single A link unchanged. |
| Wrong account | Reject the account mismatch with no grant activated and no links. |

**M0f sync traces.** With two users in My Drive and shared drives, pick existing files and create others through the app. After refresh and broker restart prove authorized reads, writes and Changes access for both sets and denial for an unselected control. Require actual Changes entries before polling repair. Trace user and shared-drive tokens and pages under `drive.file` alone. Derive every shared log’s `driveId` from stored link metadata and forbid `drives.list`. Inspect every provider call in shared-drive fixtures. Assert `supportsAllDrives=true` in context for files, revisions, permissions and Changes, and in every supported request’s query. Assert [`includeItemsFromAllDrives=true`](https://developers.google.com/workspace/drive/api/guides/enable-shareddrives) with `driveId` on every shared-drive `changes.list` call. For methods without the parameter record the method, bound target and live outcome, and require success for the authorized file. This verifies A10 in the [closure proposal](drive-sync-gate.md#assumptions-and-unknowns). Include copy operations and retries. Compare 1,000 distinct linked items with an independent manifest. Inject page interruption, replay, coalescing, cursor loss, ambiguous uploads, moves and 20 quota errors. Record writer identity, retries and blocked deliveries.

Repeat the [M0d sync fixtures](#reproducible-evidence) against live grants on both drive types. For multi-chunk updates inspect the target from the second account after session creation and each non-final chunk. Require unchanged head, bytes and revision history until the last chunk commits U. Abandon one session after a competing edit and verify no Aulora revision appears. Test single-chunk uploads too. Require zero pin growth on repeated ordinary pulls. Run the 10/10 production capture test with real second-account uploads. Also run `P → B → U → C` and captures on consecutive pushes. Record history depth, pin attribution, headroom, timing by payload size and independent history availability. Require [8/8 gap fixtures](#gap-reasons-and-fault-fixtures) and the D17 and delivery checks below. Label injected recovery faults separately from live observations. Verify copy access, expiry and revocation from the affected accounts and denial for an unrelated account.

**M0f revoke and reconnect.** Link personal and workspace files. Compare the disconnect warning to the full link manifest. Revoke with work queued. Check that Calendar and sign-in still work, stale jobs stop and fresh consent alone resumes nothing. Record provider access before re-Pick. Try a wrong ID, omit one file and deny one read. Require the expected IDs, successful `files.get` checks, fresh cursors and reconciliation before resuming each link. This lifecycle case is additional to the 40 Picker cases.

For each Google editor format run five disjoint and five overlapping writes from the same base using the [format rules](#documents-inside-aulora). Require Docs to return a verified merge or a visible rebase conflict, Sheets to preserve disjoint cells and surface detected same-cell divergence on reread, and Slides to reject a stale required revision without mutation. Preserve both test inputs in the harness. Sheets cannot promise detection of every intervening edit.

**Sheets oracle.** Reset A1 and B1 to 0 before each case. Both writers read that base. A writes 11 to A1 and B writes 22 to B1 (disjoint) or A1 (overlap). Both complete preflight before either write. Hold unrelated refreshes and serialize operations at the broker using barriers. W means acknowledged write and R means that writer's immediate uncached reread of its target. Log each response before releasing the next operation. Then fetch both cells independently and refresh both clients.

| Write and reread order | Disjoint final (A1, B1) | Overlap final (A1, B1) | Required overlap behavior |
| --- | --- | --- | --- |
| A W → B W → A R → B R | (11, 22) | (22, 0) | A reads 22 and shows a conflict. |
| B W → A W → B R → A R | (11, 22) | (11, 0) | B reads 11 and shows a conflict. |
| A W → B W → B R → A R | (11, 22) | (22, 0) | A reads 22 and shows a conflict. |
| A W → A R → B W → B R | (11, 22) | (22, 0) | Both read their own write. Document last-writer-wins, B wins. |
| B W → B R → A W → A R | (11, 22) | (11, 0) | Both read their own write. Document last-writer-wins, A wins. |

Require 10/10 exact outcomes. In all disjoint cases each reads its own write without a conflict. On divergence only the losing writer must see a conflict and recoverable input before refresh. Matching rereads give no immediate conflict signal. Both clients must show the final values after refresh, with no automatic overwrite.

### Other integrations

**Google Calendar.** Request calendar scopes separately, starting read-only and enabling writes on demand. Track each calendar's [incremental sync token](https://developers.google.com/workspace/calendar/api/guides/sync) after the final page. On HTTP 410 rebuild that projection. Renew [notification channels](https://developers.google.com/workspace/calendar/api/guides/push) before expiration and poll when public callbacks are unavailable. Preserve time zones, recurrence exceptions and attendee permissions. Start writes with single events and link them to Meetings.

**GitHub.** Use selected repositories and minimum GitHub App permissions. Perform personal actions with expiring [user tokens](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/refreshing-user-access-tokens) and restrict installation tokens to background work. Filter projections by current user access. [Validate webhook signatures](https://docs.github.com/en/webhooks/using-webhooks/validating-webhook-deliveries), deduplicate delivery IDs and refetch authoritative issue and pull request state. Respect provider retry windows. Begin with lists, diffs and comments.

## Delivery sequence

One maintainer works sequentially. All effort below is in full-time person-weeks. The budgets and acceptance thresholds are planning targets. Measurements begin in M0. Re-estimate at each stop. M0 starts with the workspace and desktop shell. Register the Drive/Picker and Calendar/sign-in test projects in week 1. M5 is an internal rehearsal. Only M10 publishes 2.0.

### Drive sync entry gate

**Closed · 21 December 2026.** The council (Astra 6.3 high, Opus 5.5 high and DeepSeek v4.1 flash) unanimously accepted the complete D16/D17 plan in the [closure proposal](drive-sync-gate.md#council-decisions-21-december-2026) at `c93f7335`, after three review rounds and final checks. Owner decisions 7–11 in the proposal were the escalation the stall rule below required.

M0d and M0f each now require only Checkpoint B (M0d’s server side [started early](#m0d-early-start-23-december-2026)). Collect live implementation results in M0f for Checkpoint C, including live verification of assumptions A10, A14 and A15 and the fixture (m) measurements. M0a–M0c and Checkpoints A and B proceed independently. The [D16 mechanism](#d16-local-only-push) in steps 3–6 and the later-head result in [fixture (d)](#reproducible-evidence) are settled.

| Open item | Owner | Required decision for council review |
| --- | --- | --- |
| D16 · Remaining proof and evidence rules | Drive sync maintainer | Document what proves commit and interval order with tied timestamps or shifting pages. Identify unreachable cases and justify each exclusion. For reachable but unprovable cases show the evidence for G8 (commit uncertain) or G7 (commit proven, interval uncertain). |
| D17 · Proof of pin ownership | Drive sync maintainer | Identify evidence that excludes a concurrent external pin between the prior read and an acknowledged update. If Drive cannot provide that proof, document the affected paths as permanently ineligible for deletion and test retention. Lost acknowledgements followed by a true flag already require `unattributed`. |

### M0 work packages

Use these reference machines or record and rebaseline any substitution before testing.
The [Checkpoint B session runner](../../rust/checkpoint_b/README.md) runs M0b across them and records substitutions.

- **Mac** · [MacBook Air M2](https://support.apple.com/en-us/111867), 16 GiB, macOS 15.
- **Win** · [ThinkPad T14 Gen 3](https://psref.lenovo.com/Detail/ThinkPad/ThinkPad_T14_Gen_3_AMD?M=21CF000BUS), Ryzen 5 PRO 6650U, 16 GiB, Windows 11.
- **Linux** · Framework Laptop 13, Ryzen 5 7640U, 16 GiB, Ubuntu 24.04, native Wayland on Mutter. WSLg is not a reference platform.
- **Host** · dedicated Ubuntu 24.04 VM with 4 vCPU, 8 GiB and SSD on a wired LAN. Require a round trip to Host of ≤5 ms for every package that uses Host. Keep load generators off Host.
- **M0b network** · Use wired Ethernet (built-in, USB or Thunderbolt) on all three desktops and on the physical machine running Host. Turn Wi-Fi off on all four machines. Require a desktop-to-Host probe round trip ≤1 ms for each desktop.
- **Recorded substitution** · The [vps3 M0b series](../../rust/evidence/substitutions/vps3/README.md) ran all roles on one 4-vCPU Debian 13 KVM guest under Xvfb. It is not Checkpoint B evidence.
- **Phones** · iPhone 15 and Pixel 8. Use small Rust launchers or the browser transaction page for provider tests before full native shells exist.

“Desktops” means all three, tested separately. Use release builds, synthetic data and three runs per case. Each run must pass. Record OS, build, driver, scale, fixture seed, timings, resident memory and sanitized failure traces. Use a 1440 × 900 logical-pixel content area at 60 Hz, 2× backing scale on Mac and 100% on Win and Linux, with an external display where needed. Use default text size. In M0a, M0g and M1 measure **application render time** with Rust monotonic `Instant` spans from entry to the shell’s GPUI render pass through layout and the final paint callback in the same frame. This excludes GPU submission, GPU completion and compositor presentation. For M0g and M1 compute nearest-rank p95 over all active frames in the trace. Sample call processes every second. Client CPU counts one busy logical core as 100%. Normalize SFU CPU to all four allocated vCPUs and check every rolling 60-second mean.

**M0a performance gates.** After warm-up, continuously scroll and resize for 300 seconds at fixed 60 Hz. Start the clock at `capture-start` on the submission and presentation timebase. Apply the [reducer](../../rust/crates/ui-gpui/examples/summarize.rs) to each run independently.

- **Render time.** Require nearest-rank gate p95 ≤16.7 ms at full precision. Include every render submitted in `[capture_start, capture_start + duration)`, including lead-in frames and discards, even if feedback arrives later. App p95 includes the coverage tail at and after the scheduled end and serves only as a cross-check.
- **Startup.** In both calibration and qualification, require first display within four refresh periods of capture start (about 66.7 ms at 60 Hz). Count every complete period before first display as a lead-in miss. A healthy pipeline can first display after one or more complete refresh periods, so exclude only these lead-in misses from the consecutive-gap test.
- **Presentation.** Correlate compositor timestamps and frame IDs with all 18,000 scheduled refresh slots. Count at most one hit per slot. A slot without a newly displayed frame is a miss, including each repeat and every interval of a stall. Allow at most 90 misses (0.5%) including lead-in misses. After first display, fail on two or more consecutive misses, including at the end of the window.

**M0a presentation capture.** Reserve 0.5–1 week within M0a’s 3–5 weeks for validation and, if GPUI lacks presentation feedback, a minimal Rust instrumentation shim at the platform submission boundary. Assign a monotonically increasing frame ID per window at render entry and carry it to the submitted surface. Record window, surface generation, ID, submission and presentation timestamps on a calibrated monotonic timebase. Count only newly displayed IDs.

| OS | Presentation source and frame correlation |
| --- | --- |
| macOS | Capture the ID in the [presented handler](https://developer.apple.com/documentation/metal/mtldrawable/addpresentedhandler%28_%3A%29) for the exact `CAMetalLayer` drawable. Read `presentedTime` and cross-check with Instruments. |
| Windows | Emit an ETW marker with the ID around each Present call. Join [PresentMon](https://github.com/GameTechDev/PresentMon/blob/main/README-CaptureApplication.md) / ETW records by process, thread, swap chain and call sequence within the marked interval. Use the display event time and retain dropped presents. |
| Linux | Correlate each Vulkan present with its actual native Wayland surface commit and [`wp_presentation` feedback](https://wayland.app/protocols/presentation-time) on Mutter. Record the frame ID, advertised clock, presentation time, refresh sequence and discarded commits. A queue submission alone is insufficient. |

Follow the [qualification runbook](../../rust/README.md#reference-hardware-qualification-runbook) on each desktop. Assume an honest operator following the procedure on their own hardware. The tools check format, completeness and consistency. Evidence is editable text and the build manifest is unsigned. Deliberate tampering, including padding a trace and rewriting its summary, is outside the threat model.

Select one reducer mode per capture. Reduce the raw log, replay its CSV in the same mode and require successful exits and byte-identical CSV output. Retain the trace and both stderr summaries.

- Run `--calibration 60 0.01` for the ten-second numbered capture before qualification. Verify unique joins, alignment to the refresh grid and the deliberate 100 ms pause at frame 120. Frames 119 and 120 must both display at least 90 ms and three slots apart, with frame 120 taking at least 99 ms to render. Calibration skips the five-minute performance limits and emits no qualification marker.
- Run `--qualify 60 0.01` for the 300-second trace. Require exactly one `qualification-passed,300s` line in each summary. Diagnostic mode cannot qualify a run.

Missing feedback, ambiguous joins, trace loss or a failed calibration means **instrumentation not ready**. Block Checkpoint A. Cap validation, instrumentation repair and rerun at the reserved 0.5–1 week in total. If still unready, escalate to the owner before spending more or judging the renderer. With a valid trace, repeated or absent frames count against the renderer even during stalls.

| Package and deliverable | Fixture or corpus | Hardware | Pass in every run or owner action | Weeks |
| --- | --- | --- | --- | --- |
| Drive gate · Registration and plan review | Register Drive/Picker and Calendar/sign-in test projects in week 1. Prepare proof rules, examples and responses to council objections | Both projects and drive types | Retain registration records and the council decision. Council acceptance was recorded on 21 December 2026. | 1–2 |
| M0a · GPUI Ember Loam shell | [01g Ember Loam](../../mockups/rust-app/01g-ember-loam.html) layout, feature rail, title-bar server switcher, server list off by default, seeded Ridgeline Chat tab with 1,000 messages and roadmap in two initial panes, divider, 100 focus/drag cycles and 20 IME compositions | Desktops | Pass calibration and five-minute qualification. First display within four periods of capture start, gate p95 ≤16.7 ms, ≤90/18,000 misses including lead-in and no consecutive misses after first display. 100/100 focus sequences and 20/20 exact commits. Test VoiceOver, NVDA and Orca. Require correct reachability and announcements of name, role, state and actions for 100% of manifest controls in every scripted state and 100% of scripted caret, selection, live-announcement and activation behaviors per reader. Zero unexplained mismatches. Pass [D11](#d11-license-inventory) and check in [evidence](#reproducible-evidence) | 3–5 |
| **Owner checkpoint A** | Verify both committed [D10 digests](#d10-pace-rule). Inspect calibration, frame, focus and IME traces, reader results and D11 reports | All desktop OSes | **Require every M0a criterion and all evidence**, including validated calibration and presentation capture, qualification markers for the trace and replay, first display within four periods of capture start, five-minute gate p95 ≤16.7 ms, ≤90/18,000 misses including lead-in, no consecutive misses after first display, 100/100 focus sequences, 20/20 exact IME commits, 100% of manifest controls in every state and 100% of scripted caret, selection, live-announcement and activation behaviors per reader. Block M0b on any failure, missing evidence, a D10 digest mismatch, inventory drift or license policy failure. Repair the affected component and rerun. | — |
| M0b · GPUI → axum → Postgres send and subscribed echo | Two authorized subscribers, one denied observer, 1,000 sends at 10/s, 100 lost acknowledgements and retries | Six directed desktop pairs + Host | 1,000 stored rows and 1,000 unique deliveries per subscriber, no duplicate displays or unauthorized deliveries, p95 send to remote paint ≤200 ms | 2–3 |
| M0c · v1.9.1 export and resumable import | Identity-100, 60 local and 40 linked accounts, including 2 owners, 10 verified TOTP enrollments and 1 pending, 21 ban rows (20 active and one expired), 100 encrypted message bodies and 50 encrypted uploads | Linux + Host | Interrupt at 50 accounts and resume. Match 100/100 identities, 11/11 factor rows including recovery state, 100/100 body and 50/50 file plaintext digests and 200/200 policy decisions. No duplicate rows or live sessions | 3–5 |
| **Owner checkpoint B** | Require all [M0b and M0c evidence](#reproducible-evidence), including both generators, seeds and verified fixture digests, across three runs per case | Six directions + Host, Linux + Host | **M0b** · Check send, commit, proxy and retry traces for 1,000 sends at 10/s and 100 lost acknowledgements retried with the same IDs. Require 1,000 stored messages, 1,000 unique deliveries per subscriber, zero duplicate displays and zero unauthorized deliveries in row counts, subscriber traces and denied-observer logs. Check clock probes (≤5 ms combined error), presentation joins and latency traces for p95 send to remote paint ≤200 ms per run including error. **M0c** · Verify that each run started with a v1.9.1 source reseeded from the verified fixture. Check export counts, the SHA-256 match between the export and importer input, importer logs for interruption at 50 accounts and resume, the rejected-row report and final counts. Require 100/100 identity matches (60 local, 40 linked, 2 owners), 21/21 ban rows, no duplicate rows, unexpected rejects or live sessions, 10/10 fixed-clock TOTP verifications with recovery preserved or explicitly blocked, the pending factor’s secret and backup-code envelopes decrypted with the factor still inactive, matching plaintext digest manifests for 100/100 bodies and 50/50 files across both key versions and 200/200 policy matches against the old server. Inspect identity, ban, factor, recovery and policy comparisons. Block progression on any failure or missing evidence. Repair and rerun. | — |
| M0d · Server revision log, sync conflicts and fidelity | 10 concurrent save races, storage and [sync fixtures](#reproducible-evidence), 10 XLSX round trips, DOCX, PPTX and PDF smoke cases | Linux + Host, Win for Office | 10/10 atomic saves preserve both versions. Pass receipt, GC, restore and sync cases including same-ID round trips without pull pins, 10/10 exact production captures per drive type, [8/8 gap fixtures](#gap-reasons-and-fault-fixtures), D17 checks and competing copy edits. Require 60 in LibreOffice and Excel for every save (20/20 oracle runs). All three smoke cases pass without repairs or unexpected part changes | 7–12 |
| M0e · Two-device LiveKit call | Bidirectional 720p30 and audio for 30 min per pair with scrolling chat | Mac ↔ Win, Linux ↔ Mac, Host SFU | Client peak RSS ≤800 MiB, growth from minute 5 to 30 ≤50 MiB and mean CPU ≤150%. SFU peak RSS ≤512 MiB, sustained CPU ≤80% over 60 seconds. No disconnects. Record bandwidth and cost | 2–4 |
| M0f · [Picker, `drive.file`, sync and Google editors](#m0-provider-prototype) | Five Picker cases on eight surfaces, two users, 1,000 linked items, 20 quota errors, ten competing edits per Google format | Desktops, phones, Chrome, Firefox, Safari + Host | Picker 40/40 across eight surfaces, zero exposed tokens. Pass refresh, shared-drive traces, revoke/re-Pick, same-ID round trips without pull pins, final-chunk commit checks, 10/10 exact live production captures per drive type, [8/8 gap fixtures](#gap-reasons-and-fault-fixtures), D17 checks and competing copy edits. Require 1,000/1,000 reconciled states, ≤5 retries per quota error and 30/30 editor outcomes including all ten Sheets cases | 6–11 |
| **Owner checkpoint C** | Review M0d–f before grid work | All required traces | Require D12/D15 saves, recovery, conflict visibility and resolution. For each drive type in both M0d and M0f require same-ID round trips, zero pull pin growth, D16 windows by payload size, 10/10 exact captures by Aulora alone, [8/8 gap fixtures](#gap-reasons-and-fault-fixtures), later-head and consecutive-push cases, mapped delivery failure with audited fallback, replay without duplicates and terminal failure when unreachable, fixture (f) evidence of the 100-unpinned-revision early-purge warning before linking and during sync, D17 pin attribution and cleanup checks and competing copy edits. Review independent history evidence separately. Require live final-chunk commit proof, 20/20 fidelity, 40/40 Picker, all sync and editor traces and D6 cost review. Block M0g on any failure. Escalate unsupported behavior to the owner. | — |
| M0g · GPUI Sheets grid and Slides canvas | `Trail-Grid` with 10,000 × 100 cells, 100 formulas and frozen headers. `Trail-Deck` with 20 slides and 100 text, image and shape bounds | Desktops | 100/100 formulas match provider reads, 100/100 bounds within 2 logical pixels at 100% zoom, p95 ≤16.7 ms over 5 min of two-axis scrolling and slide changes | 3–5 |
| **Final M0 owner sign-off** | All required evidence, D12, D16 and D17 results, [D10 forecast](#d10-pace-rule) and Picker and sync results by surface | All runs | Record exclusions, the owner’s scope decision and revised estimate before M1. | **27–47 required** |

The [Drive sync entry gate](#drive-sync-entry-gate) closed on 21 December 2026. M0d, M0e and M0f each start after Checkpoint B, apart from M0d’s server side under the [owner decision of 23 December 2026](#m0d-early-start-23-december-2026). The gate's stall rule applied when the second council round ended without acceptance. It required recording outstanding objections and escalating to the owner. Owner decisions 7–11 in the [closure proposal](drive-sync-gate.md) were that escalation. M0g starts only after Checkpoint C. Escalate failures immediately. Retain package diffs, traces, failure logs and the owner’s decision at each checkpoint. Missing or failed required evidence stops progression until repair and rerun. Refusing saves, skipping a Picker surface, leaking a token or silently downgrading a two-way link fails the gate.

#### D10 pace rule

**M0a precondition.** Commit the frozen mapping and week ranges before starting M0 work or collecting timings. Record the commit ID and both SHA-256 digests in the M0 evidence. At Checkpoint A recompute both and stop on missing evidence or any change. Use UTF-8 and LF line endings.

- **Revision 16 mapping** · `f60f6b565889cdbf5008d2c7f30ccaa5b1729536900c2706a2b041d15d729d15`. Hash the table below from the header’s first pipe through the final row’s terminating LF, including the separator and all spaces.
- **Revision 16 week ranges** · `561dfb26d2eee6da0307d91a3f85feeeb67a205db418818414718cee9fa85e9c`. Take the Weeks cells for Drive gate and M0a–M0g in table order, then M0–M10 in [Milestones through release](#milestones-through-release). Trim outer spaces and append one LF per cell, including the last. Keep the entire M9 cell with both alternatives. Exclude headers, checkpoints and final sign-off.

Each percentage applies to both endpoints of the named estimate. Each share has exactly one multiplier. Rows follow the work breakdowns in order, excluding totals. For M6, M8 and M9 apply each entry separately to every priced cell in that row, choosing just one M9 column. Unmatched work always uses **exactly 1.0**.

| Work row | Frozen shares and multipliers |
| --- | --- |
| M1 · Shell and import | 80% shell M0a, 20% import M0c |
| M2 · Foundation (16–26) | 30% sync M0b, 25% migration M0c, 45% auth, encryption and operations 1.0 |
| M2 · Legacy protocol (2–4) | 100% 1.0 |
| M3 · Navigation, channels, DMs, timeline, composer and offline sends | 40% shell M0a, 40% delivery M0b, 20% channel rules 1.0 |
| M3 · Replies through read state | 30% delivery M0b, 70% interactions and policy 1.0 |
| M3 · Uploads and viewer | 100% 1.0 |
| M3 · Search through typing | 100% 1.0 |
| M3 · Notifications and badges | 100% 1.0 |
| M3 · Call lifecycle and operator benchmark | 50% room transport M0e, 50% grants, ringing and operations 1.0 |
| M3 · Desktop sharing through PiP | 50% capture and playback M0e, 50% effects and window controls 1.0 |
| M3 · Meetings and guests | 100% 1.0 |
| M3 · Consent through follow-ups | 100% 1.0 |
| M4 · Board | 100% 1.0 |
| M4 · Notes | 100% 1.0 |
| M4 · Provider service and GitHub | 20% connection service M0f, 80% GitHub and Board 1.0 |
| M4 · Calendar | 40% sync M0f, 60% views, recurrence and Meetings 1.0 |
| M4 · Picker and grants | 100% M0f |
| M4 · Two-way Drive sync | 40% conflict handling M0d, 60% provider sync M0f |
| M4 · Docs | 25% provider writes M0f, 75% editor 1.0 |
| M4 · Sheets | 70% grid M0g, 30% provider writes M0f |
| M4 · Slides | 70% canvas M0g, 30% revision handling M0f |
| M4 · Office and PDF | 100% M0d |
| M4 · Images through code files | 100% 1.0 |
| M5 · Workspace and member administration | 100% 1.0 |
| M5 · Owner dashboard | 100% 1.0 |
| M5 · Licensing | 100% 1.0 |
| M5 · Bot identities and editor | 100% 1.0 |
| M5 · Supervisor | 100% 1.0 |
| M5 · External bots and SDKs | 100% 1.0 |
| M5 · MCP and webhooks | 100% 1.0 |
| M5 · Installer and deployment | 100% 1.0 |
| M5 · Backups and restore | 25% import reconciliation M0c, 75% operations 1.0 |
| M5 · Signed artifacts and handoff | 100% 1.0 |
| M5 · Downloads and guides | 100% 1.0 |
| M5 · Scale and rollback rehearsals | 20% desktop accessibility M0a, 80% other rehearsals 1.0 |
| M6/M8/M9 · Shell and renderer | 100% 1.0 |
| M6/M8/M9 · Profiles and login | 100% 1.0 |
| M6/M8/M9 · Chat through badges | 100% 1.0 |
| M6/M8/M9 · Board and Notes | 100% 1.0 |
| M6/M8/M9 · GitHub | 100% 1.0 |
| M6/M8/M9 · Calendar | 100% 1.0 |
| M6/M8/M9 · Picker, previews and sync status | 100% 1.0 |
| M6/M8/M9 · Meetings | 100% 1.0 |
| M9 · Host controls | 100% 1.0 |
| M9 · Transcripts | 100% 1.0 |
| M9 · Guest entry | 100% 1.0 |
| M6/M8/M9 · Moderation | 100% 1.0 |
| M9 · Administration | 100% 1.0 |
| M6/M8/M9 · Bot messages | 100% 1.0 |
| M9 · Bot management | 100% 1.0 |
| M6/M8 · Foreground audio and seat takeover | 100% 1.0 |
| M9 · Wasm LiveKit SDK | 100% 1.0 |
| M9 · Web call views | 100% 1.0 |
| M9 · Wasm noise suppression | 100% 1.0 |
| M9 · Segmentation and blur | 100% 1.0 |
| M9 · Browser PiP | 100% 1.0 |
| M9 · Seat takeover | 100% 1.0 |
| M6/M8/M9 · Builds, recovery and rehearsals | 100% 1.0 |
| M7 · Android spike | 100% 1.0 |
| M10 · Coordinated release | 100% 1.0 |

1. Record original ranges, actual maintainer person-weeks through acceptance (including reviews, repairs and device tests), agent runtime, elapsed days and external waits separately for every M0 package. For each of M0a–M0g divide actual effort by its original midpoint. Count Picker and sync traces together in M0f. Record project registration and closure work once on the Drive gate line. Include its actual effort in M0 without assigning it a pace multiplier. Count spent effort on failed or unfinished packages, flag them and use 1.0 until accepted.
2. For each endpoint, sum each remaining row’s weeks times each fractional share times its multiplier. Add actual M0 effort once to get total rebuild effort. For one maintainer use **elapsed working weeks = ceil((actual M0 rebuild effort + weighted remaining effort) / 0.8)**. This budgets maintenance across the entire project, as in the [timeline](#milestones-through-release). Do not add observed M0 elapsed time again.
3. Round only after summing. Publish original and measured low-confidence bands with midpoints and external waits separately. One observation per package cannot establish statistical coverage. Show any discretionary adjustment, rationale and resulting alternative separately from the measured forecast. Report any repricing at gate closure here as a discretionary adjustment. Keep both frozen baselines unchanged.

#### Reproducible evidence

- **M0a manifest.** Before exercising the build, check in the synthetic generator, fixed seed, fixture digest, timed inputs, IME strings and a control manifest authored from the design, commands and scripted states. Never derive the denominator from the emitted tree or nodes advertising focus. Enumerate stable IDs, expected presence, name, role, state, actions, focus order and reader output per state, including disabled controls and dynamic controls revealed on focus or hover. Include offscreen rows when brought into view and the focused row through recycling. Missing controls count as failures.
- **M0a focus and text.** Start each cycle in the Design composer. Expect F6 to focus the Roadmap document, a divider drag to focus the divider and F6 back to restore the composer. Record every intermediate stop and surviving tab ID after reorder and close. Replay Japanese composition with macOS Japanese Input, Microsoft Japanese IME and fcitx5 with Mozc on Wayland. Require the exact committed string once per composition.
- **M0a reader scripts.** Pin reader versions, language, verbosity, navigation commands and expected utterances in the manifest. For caret steps specify the grapheme or word spoken and expected text offset. In a composer containing `Map`, start at offset 0, move right to 1 and announce the traversed “M”. Extend right to 2 and announce “a selected”, then collapse to 2 and announce selection cleared. For selection extension, reversal and collapse specify anchor, active end, selected text and selection or deselection speech. For live announcements specify message, trigger, order and count (one for a new reply, zero for history prepend). For each action specify its spoken availability, activation command, exactly one resulting change, focus destination and announced state. Disabled actions must announce unavailable and cause no change.
- **M0a results.** Test VoiceOver with Accessibility Inspector, NVDA with Accessibility Insights for Windows and Orca with Accerciser. Require AccessKit updates and platform trees to match the manifest independently of actual reader speech and activation. Each reader must pass 100% of controls in each state and every scripted behavior with zero unexplained mismatches. Allow only predeclared equivalent phrasing. Check in sanitized calibration and frame-time traces including presentation data, focus sequences, IME commit logs, per-reader tree dumps, speech transcripts, action results, counts and discrepancy logs for every run, plus the D11 inventory, policy and passing license and drift reports.
- **M0b sends.** Run Mac ↔ Win, Mac ↔ Linux and Win ↔ Linux in both directions against axum and Postgres on Host. Reset the test database, receipts and client state before each run. Use a fresh private channel. Both authorized sessions subscribe and follow the visible tail. On the third desktop, have an authenticated workspace member without private-channel membership or any read grant attempt subscription and replay before, during and after the sends. Require denial and zero channel data.
  - Check in the generator and UTF-8 fixture. Use seed `m0b-v12` followed by a hyphen and the four-digit counter `0001` through `1000`, one ID per line with LF endings including the final LF. SHA-256 is `a11a3e21d7ed05e06334cdc3afcfe9c5a1f4928f2e21b1b87064523a0f1855dc`. Use the ID as the message body and operation ID. Submit one new send every 100 ms. For every tenth ID drop only the first post-commit acknowledgement at a test proxy. Leave subscription events intact. Retry each lost send once with identical ID and payload. Drain retries and both subscriptions before counting. Require 1,100 attempts, 1,000 distinct operations and exactly 1,000 message rows.
  - Measure from first send-command entry before local queuing to the first **on-screen presentation** containing that ID on the receiving desktop. Join visible message IDs to M0a’s window, surface generation, frame ID and compositor presentation record. Ignore discarded frames and render-pass completion. A message persisting across frames counts as one display. Fail missing or ambiguous joins.
  - Use M0a’s calibrated monotonic timebase on each desktop for clock probes, send-command entry and presentation. Record any clock conversions. Probe Host from each desktop in bursts of eight once per second, starting at least five bursts before the first send and continuing through a final burst after the run. Keep every sample. Use the minimum-RTT probe in each burst and require its round trip to be ≤1 ms. Bracket each Host timestamp with local send and receive times. Use Host minus the local midpoint as offset and half the round trip as uncertainty.
  - Interpolate each event’s offset between the two selected probes bracketing it. Budget the larger of their uncertainties plus the absolute difference between their offsets. Start measured sends only if every pre-run burst on each desktop has a minimum RTT ≤1 ms and the combined sender and receiver error is ≤5 ms for every consecutive pair of pre-run bursts. Both in calibration and during measurement, missing probes, an RTT breach or combined sender and receiver error above 5 ms mean **instrumentation not ready**. Reject the run and block Checkpoint B. Allow one rerun after repair per run ([owner confirmation](#m0d-early-start-23-december-2026)) within M0b’s budget. If still unready, escalate to the owner without judging product performance. For valid runs add the combined error to each corrected latency and require nearest-rank p95 (950th of 1,000) ≤200 ms in each run.
  - Check in sanitized per-ID send, commit, proxy drop and retry logs, both subscribers’ delivery and display traces, the denied-observer request and response log, row and distinct-ID counts, clock probes, presentation joins, latencies and p95. Compare each subscriber and the database independently to the fixture. Require one displayed message per ID per subscriber, including reconciliation of the sender’s optimistic row.
- **M0c Identity-100.** Check in the generator, fixed seed `identity-100-v15`, fixed verification clock (`2026-12-16T12:00:00Z`), synthetic provider configuration and SHA-256 of the canonical fixture (UTF-8 JSON with sorted keys, no extra whitespace, stable IDs and array order). Exclude credentials, random key material and runtime timestamps from the manifest. Before each of the three runs per case, regenerate the fixture, verify its digest, start the v1.9.1 backend clock two seconds before verification, seed two one-second bans and advance to the verification time. Prune only 059’s row. Keep 057’s expired row through export and seed 20 active bans at the fixed time. If the clock is still past expiry, [`attachRolesFromAuth`](../../packages/convex/convex/members.ts) calls `pruneExpiredBans` during seeding and deletes the temporary bans again. Use a local synthetic OIDC provider named `Ridgeline` with issuer `https://oidc.example.test` and 40 distinct subjects. Create ten verified TOTP enrollments and one pending enrollment on local accounts through the server API because 1.x clients have no 2FA UI. Enrollment may use real time. Spend one backup code per verified account before verifying TOTP at the fixed time. Preserve the legacy verification flag interpretation, failure count and lock deadline. Check 77 memberships including a synthetic stale membership for banned user 081, 19 actively banned non-members and four unbanned non-members after a kick, two ban expiries and invite-only signup.
  - Before any answer-key evaluation, export the seeded v1.9.1 source and record the export’s SHA-256. At `expiresAt + 1 second`, write evaluations call [`pruneExpiredBans`](../../packages/convex/convex/lib/bans.ts), which deletes expired rows and can leave fewer than 20 bans for the next run. Before importing or resuming, the importer must log the SHA-256 of its input, compare it with that run’s recorded export digest and stop on a mismatch.
  - On reads, `listActiveBans` checks `Date.now()` inside a Convex query whose result may be cached. Force fresh execution for every evaluation. By default, restart the v1.9.1 backend before each evaluation. Use distinct query arguments only when the query already accepts an argument that naturally varies between evaluations. Extra arguments can fail 1.x validation. Record the method and evidence of fresh execution for each case.
  - Run the v1.9.1 backend in an isolated VM with NTP off and its clock set to the fixed time, or use `libfaketime`. Give the Rust server an injectable test clock. Seed bans relative to the fixed time. For each of the ten one-hour bans, set both servers’ clocks to `expiresAt − 1 second` and then `expiresAt + 1 second` for the two policy evaluations. Record each server’s clock source and evaluation timestamps in the evidence.
  - In canonical fixture order, encrypt bodies 1–50 and uploads 1–25 with the older historical key version and bodies 51–100 and uploads 26–50 with the newer version. Include each encrypted record’s key version in the canonical JSON before hashing.
  - Stop immediately after the durable checkpoint for account 50. Restart from that checkpoint against the same target. Compare all local identities and issuer/subject pairs, owner assignments and ban records including reason and expiry. Check row uniqueness and zero live sessions before any login tests. Require no unexpected rejections.
  - A factor matches only if a TOTP generated from the original enrollment at the fixed clock verifies after import and recovery state is preserved or explicitly blocked. For preserved recovery, reject a previously spent backup code, accept an unused one once and reject reuse. For blocked recovery, verify a recorded block and denial pending verified recovery. Never count skipped TOTP verification as a match.
  - Use a v1.9.1 answer key at identical clock settings. Run 40 checks each for owner/role grants, category/channel overrides, private membership, bans (permanent and temporary before/after expiry) and attachment scope. Pair 20 allowed with 20 denied cases per group. Compare plaintext SHA-256 digests for bodies and uploads across two historical key versions.
  - Check in sanitized export counts, the export SHA-256, the importer’s input SHA-256 and match result, importer checkpoint and resume logs, rejected-row report even when empty, final row and session counts, identity, ban, factor and recovery results, source and target digest manifests, the old-server answer key and per-case policy comparisons. Keep secrets and codes out of evidence. Replace this research fixture with the bridge candidate for M2/M5 and pin the production importer to the final 1.x manifest.
- **M0d server races.** Open the same revision in two authorized sessions. Force A first five times and B first five times by holding the transaction lock. In 10/10 require one initial head advance, one visible sibling off the common base, both exact digests and a stale-editor alert. Resolve explicitly and verify both parents. Replay after a lost acknowledgement and inject crashes before and after commit. Require no duplicate revisions, orphan references or missing jobs. Reject unauthorized saves and too-short retention. Advance the fixture clock across expiry with an unresolved branch and restore both objects.
- **M0d receipts and streams.** Race a save, a push receipt, pulls on two links to the same Aulora file and a resolution. Trace the [command lock order](#realtime-and-offline-behavior), including missing stream heads and restart on set expansion. Require serialization per file and per link. Reject changed payloads under a reused save ID. Crash after inserting an import but before advancing the common pair, then after commit before acknowledgement. Require all-or-nothing state and exactly one import, receipt and applicable pair transition after retry. Two authorized subscribers see each committed head change and conflict once. A denied observer sees none.
- **M0d storage concurrency.** Interleave stage, upload, lease expiry, commit and GC with barriers. Crash before upload, after upload, after claim and during deletion. Inject a failed delete and a late upload. A locked live commit wins or GC claims an expired stage and publication fails. Require eventual cleanup, no published claim and no dangling reference. Snapshot Postgres, expire a reference, run GC and take the bucket snapshot. Restore every referenced key and digest, reject a missing key or altered digest, then advance past backup retention and verify eligible deletion.
- **M0d sync fixtures.** Use a deterministic adapter. Repeat each case on My Drive and shared-drive fixtures. Record sanitized IDs, digests, cursor, writer, receipts, access checks and notifications.
  1. **Ordinary sync.** Push to the original ID and verify independently. Repeat remote edits and pulls on that ID. Require matching heads and digests, one import per revision, zero copies, zero pin writes and no pin growth. Move the head during download and require a fresh stable read or visible failure without misattributed bytes. Replay echoes and lose an acknowledgement. Expect no duplicate or loop. Have two grants pick the same shared file for one Aulora file. Require one authority and writer.
  2. **D16 race tests for M0d and M0f.** Use single- and multi-chunk payloads. Measure from the final pre-check response to the upload completion acknowledgement on one monotonic clock. Report each duration, median and maximum by payload size, separating harness delay. Mark lost acknowledgements as missing timings and report the reconciliation deadline separately. Score the following independently.
     - **(a) Production capture.** Without injected faults, run ten races per drive type per run. Commit a distinct second-writer revision between each final pre-check and upload completion. Withhold the harness’s recorded IDs and expected bytes from Aulora. Require Aulora itself to discover and preserve **10/10** exact revisions. Check stored bytes, parents and both mapped authors’ inboxes. A listing, alert, gap, copy or harness retrieval cannot earn capture credit.
     - **(b) Faults.** Run [F1–F8](#gap-reasons-and-fault-fixtures) separately from capture scoring. Require **8/8** durable terminal gaps with matching reason, evidence and notices. A gap with a capture is a line in that push branch’s single notice. Check bounded completion across restart, released claims, intact existing pins, retained verified bytes, no copy and no silent success. Verify continued sync from U for G1–G7 and review with no pair advance for G8. Exercise authorized sibling recovery and acknowledgement of loss separately. Retain both audit trails.
     - **(c) Independent history availability.** Only after scoring production, let the harness use its own IDs to check exact bytes in history. Report availability, missing bytes and any separate harness pins as residual-risk evidence. Never feed results to Aulora or count them toward (a).
     - **(d) Later head.** Force `P → B → U → C` with C committed before the first post-check. Require a receipt and pair at U, exact B off P and then one ordinary import of C off U with the pair advanced to C. No duplicate upload, copy or divergence. **Council decisions · 21 December 2026.** Revision `modifiedTime` is corroboration only. It never proves membership or order and never excludes a candidate (A1 rejected 2–1). Resume after 308 and D17 are accepted (3–0). See the [proposal](drive-sync-gate.md#council-decisions-21-december-2026). Record B with G7 “ambiguous placement” unless head observations ordered by `version` place it. C is excluded as the observed head.
     - **(e) Consecutive pushes.** Run `P₁ → B₁ → B₂ → U₁`, leave the conflict open and push again from `P₂ = U₁` through `B₃ → U₂`. Require B₁ off P₁ and a separate B₃ off P₂. Require B₂ off B₁ only where head observations ordered by `version` prove the order. Otherwise B₁ and B₂ are siblings off P₁ with G7. **Council decisions · 21 December 2026.** Revision `modifiedTime` is corroboration only. It never proves membership or order and never excludes a candidate (A1 rejected 2–1). Resume after 308 and D17 are accepted (3–0). See the [proposal](drive-sync-gate.md#council-decisions-21-december-2026). Verify both branch tips survive restart and the pair reaches U₂ without a copy.
     - **(f) D17.** Capture the link and sync displays at 100 unpinned revisions. Require the early-purge warning on both, including the risk on the next upload. Verify history depth, unpinned count, pin headroom and the permanent-pin and storage disclosure. With a lower bound of 179 pinned revisions capture an unpinned B and require exactly one new pin. With 180 require G5 `pin-headroom`, an editor notice and no pin request. At 180 capture an already pinned B with no pin request and no G5. When a refused pin's reread undercounts, require G3. Let a Drive user pin between Aulora’s count of 179 and its pin request and accept 181 pinned. In the synthetic fixture refuse Aulora’s pin at the 200 limit and require G5 `pin-limit` with no eviction. Also cross from 99 to 100 during sync and verify the count updates. Reuse a pre-existing external pin. In a separate race let a second account pin B after intent, lose Aulora’s update acknowledgement and restart. Require `unattributed`, one occupied slot and no deletion or unpin even after resolution. Repeat with a successful acknowledgement while the external writer wins the race. Require the same protection. In the synthetic fixture withhold each D17 condition separately (Aulora pinned it, job proof, verified log bytes, resolved branch) and require zero deletes. Also reject a head revision. Replay interrupted cleanup with all four D17 conditions present (and non-head) and verify only that old version disappears, Aulora still reads its exact bytes and capacity refreshes once. On live grants require zero Aulora deletes or unpins. Never inject synthetic proof into a live delete.
     - **(g) Delivery.** For controlled mapped accounts require both inbox entries exactly once after replay. Repeat with absent `lastModifyingUser`, an author without an Aulora account and an unavailable grant holder. Separately fail inbox delivery to a mapped author. Require one authorized fallback to the grant holder, or to the link owner if the holder is unreachable. Restart after fallback delivery but before job acknowledgement and replay. Require no duplicate in any inbox. With nobody reachable require an audited terminal failure and a visible review item. Check intended role, reason, recipient and outcome for conflicts and gaps. Each push branch gives exactly one notice per recipient, listing every capture and gap line.
  3. **Pre-push divergence.** Advance both sides before the final check. Require session abandonment. Preserve the original, import its sibling and deliver one copy. Edit each side twice more. Require consecutive branch parents, the same updated copy ID, frozen pair, paused original and reminders. In separate runs edit the copy before its final check and during its final upload. Require the first to stop for review and the second to capture the competing bytes and notify both mapped fixture authors. Replay F4 on the copy and require G4 without adding a new fault category. Keep one copy ID and the original pair frozen throughout. Exercise merge and keep both separately. Verify the latter forks a new unlinked Aulora file. Crash between original update and copy handling. Replay the same resolution job, retain or rename the copy, suppress both echoes and advance once after verification. Intervene again before delivery and require renewed review.
  4. Check direct, inherited and group readers, denied parent creation, independent sharing, permission expiry, early revocation and blocked repairs. Require matching expiry, removal of revoked access and no widened access or false success. Deny a repair and require a visible access alert and blocked delivery. Delete, trash and unshare separately. Require paused delivery, intact Aulora history and no recreation. Test move revalidation and disconnect with queued work.
  5. **Import-only formats.** Edit each format and verify a new local revision with no Drive write.

- **M0d XLSX.** For ten uncontested saves require one new Aulora head each and no sibling. Download the committed revision for independent verification. In `Ridgeline-Budget.xlsx` change `Costs!B7` from 10 to 12. Keep `Summary!B2` as `=Costs!B7*5` and remove its cached `<v>` of 50. Only `xl/worksheets/sheet1.xml` (input) and `xl/worksheets/sheet2.xml` (dependent cache) may change. Omit the calculation chain. Include a named range, a merged heading and a chart over unrelated cells. Check uncompressed part digests before opening. Force a full recalculation on every oracle run in sandboxed LibreOffice and Excel on independent copies, then read 60 in both.
- **M0d smoke cases.** Reopen no-op and targeted round trips in independent readers. Change one DOCX paragraph and one PPTX title, allowing edits only to `word/document.xml` and `ppt/slides/slide1.xml` respectively. Check relationships, media, headers, notes and masters. Export one PDF highlight, verify page boxes, text, page count and annotation coordinates, and compare the unchanged source digest. Reserve the full [fidelity corpus](#office-and-pdf-fidelity-workstream) for M4.

### Audit coverage and estimate basis

These are **planning floors**. The tables below map [audited capabilities](feature-audit.md#inventory) to their primary implementation work. Ranges are inclusive. Within the mapping, D and M codes with two digits are **audit IDs**. Owner decisions and milestone names elsewhere use their own numbering. Cross-platform adaptations and tests follow the [proposed release matrix](feature-audit.md#platform-release-matrix) in M6–M9. Scope still awaiting approval can raise the floor.

| Primary milestone outside M3–M5 | Audit IDs | Work included |
| --- | --- | --- |
| M1 | D01–D02, D04–D07 | Feature rail, server switcher, optional server list, Chat tabs, recursive splits, theme, diagnostics, menus, links and window restoration |
| M2 | A01–A16, O07–O08, I02, I04–I05, I13 | Identity, access policies, SMTP, encryption, sync, installer foundation, Compose, Coolify baseline, proxy, migrations and bridge import (16–26 weeks) |
| M2 legacy protocol | Part of A04–A05 | Additional **2–4 weeks** for the read-only adapter, captured old-client fixtures and 401 recovery |
| M6 and M8 | M01–M06, M08–M11 | Native adaptations of all required [matrix rows](#m6-m8-and-m9-work-breakdown), review mode and in-place store upgrades. Test in both builds that a call goes on when the app isn't in front, and that nothing else keeps the app running. |
| Post-2.0 mobile media | M07 (system calling) | OS integration such as CallKit. Camera, screen capture, PiP and calls in the background are part of M6 and M8 now, because 1.x has them. See [the iPhone's plan](ios-client.md#calls) and [media estimates](#voice-video-and-meetings). |
| M9 | N04, V15, H06 | Web Push, browser PiP, visitor lobby and guest calls plus web adaptations of all required rows below |
| M10 | All required rows | Final bridge, distribution and coordinated acceptance |

M0 measures feasibility. M1–M5 implement shared behavior and desktop delivery. Carry R16 into M2 policy tests and M3 moderation review, D03 into M1 research and V12 into M3 audio research. Price any newly approved work separately. M5 documents the six proposed cuts (R10, C06, T11, M12, I03, P02) and tests their replacements or recovery routes. M10 repeats those checks.

### M3 work breakdown

| Sequential work | Primary audit IDs | Weeks |
| --- | --- | --- |
| Chat & Calls navigation, channels, categories, DMs, timeline, composer, offline drafts and sends | R11–R15, C01–C05 | 6–10 |
| Replies, edits, moderation, mentions, pins, reactions, threads, inbox and read state | C07–C16 | 6–10 |
| Encrypted upload, thumbnails, downloads and viewer | F01–F04 | 4–7 |
| Search, directory, profiles, private notes, presence and typing | F05–F11 | 4–6 |
| Notifications, device registration, push relay, fan-out recovery and desktop badges | N01–N03, N05–N07, D08 | 4–7 |
| Call lifecycle, simultaneous ringing, grants, LiveKit, TURN, reconnect, revocation and operator benchmark | V01–V07 | 6–10 |
| Desktop sharing and capture, stage, device controls, effects, degradation and PiP | V08–V11, V13–V14, D09–D10 | 6–10 |
| Meetings agenda, scheduling, invitations, waiting rooms, guest management, host mute, removal, lock and call/occurrence links | H01–H05, H07 | 5–9 |
| Capture consent, Rust transcription service, transcript library, summaries and follow-up permissions | H08–H11 | 6–10 |
| **M3 total** | | **47–79** |

### M4 work breakdown

| Sequential work | Weeks |
| --- | --- |
| Board, permissions, linked cards and typed resource links (K01–K09) | 6–10 |
| Notes editor, history, collaboration, meeting links and follow-up notes (K13–K18) | 8–14 |
| Shared provider connection service, GitHub App grants, repository browser, diffs, comments and Board links (K10–K12) | 5–9 |
| Google Calendar views, sync, recurrence, single-event edits and Meetings projection | 6–10 |
| Picker, per-file grants, linked views, previews, disconnect and re-Pick | 3–5 |
| Two-way Drive sync, jobs, quotas, resumable pushes, revision observations, D17 cleanup, gap recovery, notices, divergence, copy permissions and resolution delivery | 11–18 |
| Docs editor, tab ranges and conflict handling | 12–20 |
| Sheets grid, two-axis virtualization, formulas and narrow writes | 16–26 |
| Slides canvas, object editing and revision reconciliation | 14–24 |
| Office/PDF fidelity, server revision log, guarded saves, staging and GC, PDF annotation, export and independent readers | 42–67 |
| Image transforms, plain text, Markdown, CSV grid and code files | 4–7 |
| **Required M4 subtotal** | **127–210** |

### M5 work breakdown

| Sequential work | Primary audit IDs | Weeks |
| --- | --- | --- |
| Workspace and member administration, role and override editors, moderation, audit and addon controls | R01–R09 | 4–7 |
| Owner dashboard, provider and environment settings, mail, limits, push health, key status and version controls | O01–O06, O09–O10 | 4–7 |
| License activation, metering, reporting and retries | O11–O12 | 3–5 |
| Bot identities, grants, source editor, environment and diagnostics | T01–T04, T07 | 4–7 |
| Opt-in supervisor, dependency builds and isolation, subject to Q2 | T05–T06 | 5–9 |
| External bots, event contract, legacy SDK bridge and Rust SDK | T08–T10 | 4–7 |
| MCP drafts and approval, webhook administration and delivery | T12–T15 | 3–5 |
| Installer entry points, Coolify controls, updates, macOS service, deployment and rollback | I01, I06, I10–I12 | 5–8 |
| Backup scheduling, exports, isolated restore and reconciliation | I07–I09 | 3–5 |
| Signed artifacts, update paths, profile handoff, release checks and license inventory | D11, I14 | 4–7 |
| Downloads, guides, migration, provider instructions, notices and generated settings reference | P01, P03–P04 | 3–5 |
| Scale, accessibility, mixed-client and rollback rehearsals, including mobile replacement test builds | Cross-cutting | 4–7 |
| **M5 total** | | **46–79** |

**M5 rehearsal.** Replay both captured protocol versions from fresh Connect and offline saved profiles on same-origin and separate Convex hosts. Require 401 recovery, the update screen, zero accepted legacy writes and working rollback. Exercise the [replacement contract](#client-replacement-during-cutover) from the bridge on every platform and from skipped-bridge installs on native clients. On the desktop the latter means that the app says what to do, and that nothing of the old store is lost on the way over the bridge and back. Upgrade Tauri via the signed feed and Linux via apt, reload web and update Expo via test tracks with minimal same-identity native readers. Verify multiple profiles, active selection, interrupted import, fresh login, offline export location and recovered files without duplicate sends. Use test builds for unfinished platforms and repeat with full clients at M6, M8, M9 and M10.

**M5 installer cases.** Test valid artifacts, invalid signatures and modified bytes. Require the updater to reject bad feed artifacts. Require apt to reject invalid repository signatures and mismatched package hashes. Verify an in-place upgrade with the Debian package verified against the signed release manifest. For every fresh desktop installer, prove the documented verification commands fail closed before launch or install. Test OS-enforced rejection only under applicable macOS notarization and Windows Authenticode policies. Negative cases must leave the installation and data unchanged.

### M6, M8 and M9 work breakdown

Price the [release matrix](feature-audit.md#platform-release-matrix) after shared behavior and desktop delivery. Split the first two matrix rows into their component features. Each estimate includes platform views, integration and acceptance tests. Dashes exclude deferred or unsupported work. Rows deferred or unsupported across all three targets add zero here, including D4 editing, other file editing, native system audio capture, system calling on phones and peer mesh. Camera, PiP, sharing and calls in the background on phones aren't priced here yet.

| Platform work and required matrix coverage | M6 iOS | M8 Android | M9 GPUI web | M9 Leptos |
| --- | --- | --- | --- | --- |
| Shell, navigation, input, scaling, accessibility and renderer qualification | 4–6 | 5–8 | 3–5 | 6–10 |
| Profiles, version checks, isolated storage, login, D7 verification, reset, TOTP and backup codes, roles | 3–5 | 3–5 | 2–4 | 3–5 |
| Chat, drafts, search, files, push and badges | 5–8 | 5–9 | 3–5 | 5–8 |
| Board, Notes editing and history | 3–5 | 3–5 | 2–3 | 4–6 |
| GitHub browser, diffs, comments and Board links | 2–3 | 2–3 | 1–2 | 2–3 |
| Calendar views, recurrence, single-event edits and Meetings links | 2–4 | 2–4 | 1–2 | 3–5 |
| Picker, linked previews, sync status and conflict notices | 2–3 | 2–3 | 1–2 | 2–3 |
| Meetings agenda, scheduling, join, waiting room and capture notice/opt-out | 2–4 | 2–4 | 1–2 | 2–4 |
| Host admit, deny, mute, remove, lock, guest links and transcription controls | — | — | 1–2 | 2–3 |
| Transcript library, corrections and summaries | — | — | 1–2 | 2–3 |
| Account-free guest lobby and call entry | — | — | 2–3 | 2–4 |
| Member moderation and role colors | 2–3 | 2–3 | 1–2 | 2–3 |
| Workspace and instance administration, licensing and backups | — | — | 2–4 | 4–7 |
| Bot messages, badges and webhook posts | 1–2 | 1–2 | 1–2 | 1–2 |
| Bot management, source, deployment approval, MCP and webhook settings | — | — | 2–3 | 4–6 |
| Foreground audio, mute, routing, reconnect and seat takeover on phones | 4–7 | 5–8 | — | — |
| Rust/Wasm LiveKit SDK, browser WebRTC, audio routing, reconnect, camera, playback, degradation, screen/window and tab sharing with sound where supported, receiving shares | — | — | 12–20 | 12–20 |
| Web call views, stage, tiles, device and share controls (adapt GPUI views or build new semantic DOM in Leptos) | — | — | 3–5 | 6–10 |
| Wasm noise suppression and audio worklets (V11) | — | — | 2–4 | 2–4 |
| Segmentation, blur and replacement backgrounds (V13, runtime pending Q1) | — | — | 3–6 | 3–6 |
| Browser document or video PiP (V15) | — | — | 1–2 | 1–2 |
| Seat takeover across devices, including stale seat and reconnect tests | — | — | 1–2 | 1–2 |
| Store builds and review mode on phones, web reload, recovery and final device or browser rehearsals | 3–5 | 3–5 | 2–4 | 2–4 |
| **Total person-weeks** | **33–55** | **35–59** | **48–86** | **71–120** |

M8 assumes the M7 spike passes. For M9 choose one column. Both include 1–2 weeks in the shell row for an early GPUI-web trial in Chrome, Firefox and Safari, including mobile browsers. If accessibility, IME or browser support fails, switch to the Leptos column for semantic DOM views and repeat qualification. Web media totals **22–39 weeks for GPUI** or **25–44 for Leptos**, including the SDK once per alternative. Guest entry reuses that stack. Both floors include V13 effort pending Q1. Use synthetic outputs until the owner approves an inference runtime.

### Milestones through release

| Milestone | Weeks | Deliverable and stop criteria |
| --- | --- | --- |
| M0 · Feasibility | 27–47 | Pass the seven required packages, three owner checkpoints, the Drive sync entry gate and final sign-off. |
| M1 · Shell and import | 8–12 | Finish light theme, tabs, splits, detach and restore. Test RTL, emoji, scaling, keyboard, VoiceOver, NVDA and Orca. Stop on inaccessible controls, p95 frame above 16.7 ms for 100,000 mixed-height messages on any desktop or failed identity and encrypted attachment recovery. |
| M2 · Sync, auth and migration | 18–30 | Includes the 2–4 week adapter. Clean Compose and Coolify installs, D7 and SMTP tests, bridge-only import, interruption, rollback and replay. Run the strict 1.x parser against new discovery, test fresh Connect and publicConfig, v2 endpoint resolution, and malformed contracts. Verify the D13 message, profile retention and fresh login after upgrade. Reject older direct imports. Stop on permission drift, lost or duplicate writes, key failures, unbounded queues or a wrong gate. |
| M3 · Chat and meetings | 47–79 | Channels, DMs, threads, files, search, unread, push, scheduling and desktop calls. Pass D6 operator benchmark, forced TURN, no-LiveKit mode, revocation and capture consent. |
| M4 · Work surfaces | 127–210 | Complete the required breakdown above. Stop on missing D4 edits, failed fidelity, unsafe conflicts or grant leakage. Repeat D16 and D17 checks for linked Office files and PDFs. |
| M5 · Desktop and server rehearsal | 46–79 | Complete the M5 breakdown, repeat M2 at scale and pass the client replacement rehearsal. No public cutover. |
| M6 · iOS | 33–55 | Signed Rust/objc2 UIKit build. Stop on broken VoiceOver, Dynamic Type, dictation, IME, push, foreground audio, editing or account isolation. |
| M7 · Android spike | 2 | Timebox generated JNI and signed, shrunk builds on two devices. Require TalkBack, composition, recycling, rotation, process recreation, back, audio and 100 reopen cycles without stale callbacks or leaks. On failure seek approval and re-estimate the fallback. D9 stays closed. |
| M8 · Android | 35–59 | Assumes M7 succeeds. Pass shared traces, permissions, device routing, foreground audio, push and store packaging. An approved fallback must pass the same gates. |
| M9 · Web and guests | 48–86 GPUI web or 71–120 Leptos | Include browser and Wasm LiveKit delivery. Qualify GPUI or Leptos for accessibility, IME, storage isolation, guest and member calls and reload from 1.x. |
| M10 · Coordinated 2.0 release | 6–10 | Finalize the 1.x bridge. Repeat M2/M5, D6 and D7 on release builds. Verify the [audit](feature-audit.md), distribution, rollback and upgrade actions on all platforms. Publish only after D9 passes. |

**Timeline to 2.0 · floor.** Allow 46 working weeks per year. Until D9 reserve one day in five for 1.x security triage, fixes, regression tests and releases. For one maintainer use **elapsed working weeks = ceil((M0 effort + M1–M10 effort) / 0.8)**. The [D10 review](#d10-pace-rule) replaces the M0 estimate with actual effort and weights M1–M10 before the same division. For example, the GPUI low case takes ceil((27 + 370) / 0.8) = 497 working weeks.

**Revision 12 estimate changes from revision 11.** Add 1–2 person-weeks for week-1 project registration and Drive gate closure, including council review and revisions. The seven M0 packages still total 26–45 weeks. The D10 mapping and M1–M10 ranges are unchanged.

| Scenario | Rebuild person-weeks | Person-years at 46 weeks | Elapsed working weeks | Elapsed years at 46 weeks |
| --- | --- | --- | --- | --- |
| D4, D9 and D15–D17 with GPUI web | **397–669** | **8.6–14.5** | **497–837** | **10.8–18.2** |
| D4, D9 and D15–D17 with Leptos | **420–703** | **9.1–15.3** | **525–879** | **11.4–19.1** |

Estimates exclude critical-path provider and store waits, unplanned rework, an Android replacement if M7 fails and additional scope from unresolved questions. Platform estimates assume shared Rust behavior and the proposed matrix. No AI productivity multiplier is assumed before M0 evidence. The bridge is scheduled transition work in M10.

### M0b send order

The [sync journal](../../rust/crates/sync/README.md) preserves enqueue
order for one author's successful sends from one locked profile. It
pipelines current-epoch operations on the ordered socket. An unconfirmed
save, stale epoch, history check or Absent decision fences successors until
resolved. An automatic Absent retry retains its ID and position. A Conflict
ends that operation. A new-ID resend is a new message at the tail.
Independent profiles and devices have no shared enqueue sequence.
Each outstanding Send or Check must receive a matching reply within eight
seconds of its first write on the socket, even during active replay.
Pong extends the session deadline only after Ready when no reply is awaited.

**Open M2 decision on late commits.** `Check` reads committed history at
one instant. `Absent` does not fence writes for the operation ID. An
authorized old-epoch Send can stall past the eight-second deadline, then
commit after a reconnect and an Absent reply. The same-ID retry under
the new epoch can then receive Conflict even with an identical body.
The UI can show “Not sent” for a committed message and Try again can
duplicate it under a new ID. Decide whether Check must serialize with
in-flight writes or a reauthorized, identical resend can recover the
original Ack across epochs. Test both commit orders, changed bodies and
revoked access before changing the receipt contract.

### M0b delivery lease assumption

The [Design stream](../../rust/server/README.md#delivery-and-revocation-ordering)
checks the deadline before each content write. We accept a bounded scheduler
risk for M0b. A five-second lease and two-second write deadline leave a
three-second margin. Multi-instance deployments assume stable clocks and no
process pause longer than this margin. A process suspended between the check
and socket write could resume after lease expiry and send a stale frame.
Revisit recipient-side fencing at M2, for example by tagging frames with
the authorization epoch and rejecting obsolete epochs at the receiver.

**Accepted M0b revocation boundary.** No content frame is written after
`revoke_access` returns successfully, subject to the scheduler bound above.
The first commit sets `revoked_at` and closes admission to new deliveries.
Earlier admissions may still write within their original deadline of at most
two seconds. The procedure drains those deliveries before returning. Callers
treat revocation as complete only on successful return.

**Accepted M0b storage limit.** If the filesystem refuses every write at
revocation, tombstone creation, denial marking and in-place truncation can
all fail together. The journal survives without a denial marker. The next
launch opens with `denied=false` and restores the outbox before authorization.
It contains only the user's own pending messages, including committed messages
awaiting acknowledgement. It contains no other members' content.

After a regrant with a new epoch, offline entries never bound to an epoch
bind to the new one and send automatically. Uncommitted sends bound to the
old epoch receive `Expired` and enter `Checking`. The server acknowledges
already committed operations by their original IDs.

The running client clears the view and blocks sending. If any purge or
marker step fails, it logs an error and shows “Couldn't confirm local data
was cleared”, even if the tombstone or fallback truncation succeeded.

### Open M0b product risk from rendering under CPU load

The [software-rendered receiver](../../rust/evidence/m0b/README.md#superseded-runs-and-diagnosis)
took 715 ms from delivery to the first visible frame for one message.
In a separate controlled CPU contention test, send-to-remote-paint p95
rose from 78 ms to 289 ms during contention and returned to 80 ms afterward.
Users running other applications may see a backlog even when delivery is prompt.

Before M3, measure both stages on reference hardware at idle and with
reproducible background CPU load. Compare GPU and software rendering,
coalescing message inserts into one frame and raising render priority.
Report the loaded window separately from the full run and the idle baseline.

### Backend benchmark

At M2 measure p95 and p99 time from calling `revoke_access` to successful
return under sustained `FOR SHARE` admission load. Record individual lock
waits, retries, drain time and failed calls separately.

At M2 and M5 compare [Postgres NOTIFY](https://www.postgresql.org/docs/current/sql-notify.html) per write, coalesced wakeups and polling with identical hot-channel and many-stream loads. Record hardware, dataset, clients, message and heartbeat rates, fan-out, rows and bytes, queue usage, lock waits, retries, p95/p99 commit and delivery latency, CPU and memory. Include slow listeners and reconnect storms. Stop if contention stalls unrelated streams or backlog fails to drain. Retain durable replay in every variant.

[Many devices at once](../../rust/evidence/m5/devices.md) has the first numbers of M5: what a change for everybody costs, and what opening everything after an update does.

## Owner review

D1–D17 are binding. Resolve the [remaining questions](feature-audit.md#open-questions-for-the-product-owner) before the affected work. Neither runtime decision blocks the synthetic M0 packages.
