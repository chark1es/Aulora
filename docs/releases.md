# Releases and client compatibility

Aulora clients and the self-hosted server are versioned separately. A client
does **not** need to be on exactly the same version as the server. Older desktop,
mobile and web clients remain supported until a release explicitly declares a
breaking change and raises the minimum compatible client version.

The one version that must match exactly is the discovery **API contract**
version (`API_VERSION`, currently `1`). It describes the well-known document
and public config shape, not the application release. A client refuses a server
whose `apiVersion` it does not support; see
[`ConnectScreen.tsx`](../apps/web/src/components/ConnectScreen.tsx). Changing
that contract is a breaking change for every supported client.

## How compatibility is advertised

- `server.publicConfig.version` reports the running server version.
- `server.publicConfig.clientVersion` carries two optional settings read from
  the deployment environment by
  [`getClientVersionPolicy`](../packages/convex/convex/lib/env.ts):

  | Variable | Effect | Default |
  | --- | --- | --- |
  | `AULORA_MIN_CLIENT_VERSION` | Clients older than this show an update-required screen and cannot enter the workspace. | unset (no gate) |
  | `AULORA_RECOMMENDED_CLIENT_VERSION` | Older clients still work but see a dismissible update notice. | unset (no notice) |

  Both accept a full stable SemVer such as `1.4.0`. An invalid value is ignored.
  The client compares them with the version injected from its own manifest at
  build time ([`client-version.ts`](../packages/core/src/client-version.ts)).
  Desktop starts the signed updater, web reloads for the newest bundle, and
  mobile links to its store listing.

- `server.publicConfig.features` advertises operator kill switches stored in
  `server.settings` (see [releasing.md](releasing.md#kill-switches)). They let a
  release disable a new code path without shipping a client. They are product
  guards, not authorization.

- `server.publicConfig.pushRelay.serverId` is an additive, public identifier
  (`AULORA_SERVER_ID`, else `SITE_URL`, else `CONVEX_SITE_URL`, else the literal
  `aulora`) that mobile wakes carry. It is never a credential. Older backends
  omit it, so clients fall back to matching a saved workspace address; older
  clients ignore the new field. The strict `/.well-known/aulora.json` document
  does not include it.

There is no separate changelog file. GitHub Releases are the changelog:
automatic releases use GitHub-generated notes from merged pull request titles,
and a manual run can supply full notes. Conventional Commit titles are therefore
the release-note input.

## Marking a breaking change

A release is breaking when an older supported client cannot safely keep using
the new backend. Examples: removing or renaming a public function, argument or
response field; adding a required field or argument; changing stored data so an
old client writes an invalid shape; changing authentication or discovery in a
way old clients cannot follow; or changing `API_VERSION`.

There is **no automatic "breaking" marker** in the updater code. The release
author declares the change through all of the following:

1. **Commit and pull request title.** Use a Conventional Commit breaking marker,
   such as `feat(api)!: remove the legacy upload argument`, and explain the
   migration in the pull request body. Conventional Commits also allow a
   `BREAKING CHANGE:` footer. GitHub-generated release notes include the pull
   request title, so the `!` stays visible in the published notes.
2. **Release notes.** For a manual release, pass a `Breaking changes` section
   through the Release workflow's `notes` input. State what breaks, the minimum
   client version, and any operator migration steps.
3. **Minimum client version.** Set `AULORA_MIN_CLIENT_VERSION` on the deployment
   (or in the instance admin Environment section) to the first client that
   supports the new backend. Raise `AULORA_RECOMMENDED_CLIENT_VERSION` first so
   users can update before the gate becomes mandatory.
4. **Schema compatibility gate.** Add synthetic fixtures for every supported
   older release, keep the snapshot current, and never remove or require a field
   without a completed backfill and the documented marker. See
   [Convex performance and upgrades](convex/README.md#evolve-schemas-and-apis-across-versions)
   and the release checklist's schema gate.

Bump `API_VERSION` only when the discovery/public-config contract itself must
change incompatibly. Clients reject a mismatch outright, so this is a hard gate
that strands any client that cannot update.

## Message validation and pagination bounds

The backend now enforces the composer limits in `messages.send`, including for
older clients: at most 4000 characters and 10 attachments (mention lists are
not capped). Whitespace-only messages without attachments are rejected;
attachment-only messages remain valid. Edits
validate the new body against the message's existing attachments: an empty
body is valid when attachments remain, including for attachment-only messages.

Attachments require the current `AttachFiles` permission and an existing file
that is either unscoped and owned by the sender or already scoped to the target
channel. Files from other channels or kanban boards are rejected. Sending an
unscoped upload binds it to the channel so recipients can access it.

Public paginated history queries clamp requested page sizes to 100;
`members.page` directory queries cap them at 500. Clients must follow
`continueCursor` until `isDone` rather than assuming a
page contains the requested number of records.

These are server-side validation and authorization changes: older clients may
receive errors for formerly accepted oversized or empty sends or unavailable
attachments, and may receive smaller pages. Existing function names, arguments,
response shapes and stored records remain compatible; valid messages and
cursor-based pagination continue to work. No required schema backfill, version
bump, discovery `API_VERSION` change or minimum-client gate is required
for these guards. Include these behavior changes in the GitHub Release notes;
they do not require a breaking-change marker under the policy above. Before
release, verify supported older clients handle validation errors and continue
pagination; backend regression tests alone do not verify that client rollout.

## First-run owner and multiple owners

A fresh instance no longer seeds the owner from Docker environment defaults. The
app claims it with a one-time setup token printed by the setup container; the
`OWNER_EMAIL` / `OWNER_PASSWORD` environment path and an explicit `SETUP_TOKEN`
override remain supported for automation and existing deployments. Public
sign-up is denied while no server/owner exists, so an outsider cannot
pre-register the operator's address; the setup claim bypasses that policy
explicitly. Instances that already have an owner never see the setup screen.

Multiple owners are stored additively in the optional `server.ownerIds` array.
The required legacy `server.ownerId` stays populated with one of the owners, and
the server treats a missing `ownerIds` as `[ownerId]`, so an older client or a
database restored from an older release keeps working. This is a compatible
expansion, not a breaking change; no backfill is required before the new
backend runs. `setup` runs an idempotent `ensureOwnerIds` migration to complete
the stored shape on older workspaces.

If the setup action dies between creating the credential and finalizing the
claim, the operator's retry reports that the email already exists. On an
uninitialized instance the setup path recovers that orphan only by signing in
with the password the operator supplied: a matching password reuses the account
as the new owner, while a different password leaves the existing account
untouched and the claim fails. It never deletes a pre-existing account, so an
uninitialized instance cannot be taken over with a different password. Setup
attempt counters keep verified tokens in a namespace separate from
invalid-attempt buckets, so junk guesses that collide with the operator's bucket
cannot lock the real token out.

An interrupted account deletion can leave an owner id whose Better Auth user is
gone. The last-owner guard treats such a ghost as not live and fails closed, so
it cannot be used to remove the only real owner. The hourly recovery prune
completes the idempotent cleanup when another live owner exists; otherwise it
keeps the reservation and writes an `owner.deletion.orphaned` audit row for the
operator. Expired reservations are never simply dropped.

Time passing is not treated as proof that a pending deletion failed: Better Auth
removes its own user row in a separate transaction after the reservation is
written. A reservation therefore keeps its place until the recovery prune has
confirmed the auth user is still present after a one-hour grace period
(`OWNER_DELETION_RESERVATION_GRACE_MS`), which is longer than any request or
action lifetime. A retried deletion refreshes `reservedAt` instead of losing its
place. The prune also checks the stored `server.ownerIds` themselves for ghosts
that have no reservation (an interrupted upgrade or an older release), healing
one only while another live owner remains and otherwise flagging it. The
`owner.deletion.orphaned` audit row is recorded once per state transition
(persisted in `server.ownerDeletionAlerts`), so the hourly prune does not append
another row on every run.

The local password minimum (`AUTH_MIN_PASSWORD_LENGTH`) is exposed only through
the live `server.publicConfig` query, not the `/.well-known/aulora.json`
discovery document. That document's strict key set is part of the discovery
contract older clients validate, so adding `auth.local.minPasswordLength` there
would strand a 1.4.0 client after a server upgrade. The setup container's
generator (`infra/docker/setup/well-known.mjs`) therefore allowlists every
discovery field to the previous release's contract instead of copying the live
public config. New public-config fields stay additive and must not reach the
static document until a release raises the strict contract.

## Native and desktop OAuth handoff

Provider sign-in for the desktop and mobile clients finishes through
`/api/auth/native/start`, `/finish` and `/exchange`. The handoff code is now an
opaque random value stored only as a SHA-256 digest. It is single-use, expires
after two minutes, and is sealed at rest with the workspace encryption key.
For client-started flows the client sends a PKCE-style verifier with the
exchange, and that verifier never leaves the install that started the flow; a
remote attacker who did not initiate the flow cannot complete a sign-in. A
malicious app on the same device that claims the `aulora://` scheme is outside
this protection: verified app links (Android) and universal links (iOS) are the
robust fix. A callback with no matching pending transaction, for another
workspace, or after the local TTL is rejected. The start, finish and exchange
routes rate-limit by the proxy-derived client address
(`X-Real-IP`, or the last `X-Forwarded-For` hop; see the
[proxy contract](../infra/docker/proxy/README.md)), hash that address into a
bounded bucket set, and apply a shared per-action ceiling, so a spoofed or
distributed flood cannot grow storage without bound or turn the routes into
repeated provider or database work. A request that the per-address bucket
already refuses does not spend the shared ceiling, and a request that presents a
live start transaction or a redeemable code skips it, so one flooded address
cannot lock everyone else out of signing in. A signature-valid transaction
cookie can outlive its row, so it is not by itself proof of a live transaction:
the shared ceiling applies unless the exact transaction row is still live.
Finish also limits per session, and each live transaction records its own finish
counter: 5 attempts per minute, updated on that transaction row, so a caller
who covers the shared hash buckets with precomputed transaction ids cannot spend
another flow's allowance.
Error redirects carry both `error` and `server` (the workspace origin), and an
untrusted `return` sends the browser to the workspace's own error page instead
of raw JSON.

**Desktop and mobile provider sign-in requires both the client and the server on
this release.** Older clients lack the `tx`/`challenge` binding, and a new client
calling an older server gets `404` from `/api/auth/native/start`. Operators must
upgrade the server first, then recommend the new client, and only after that
raise `AULORA_MIN_CLIENT_VERSION`. Local email/password sign-in and existing
sessions are unaffected.

Clients also mint a random `tx` (at least 128 bits, URL-safe) per sign-in and
pass it to `/api/auth/native/start` with the challenge. The server stores a
short-lived (ten-minute) start transaction keyed by the digest of `tx` and sets
a signed, HttpOnly, `SameSite=Lax` cookie scoped to `/api/auth/native`. Each
transaction gets its own cookie name (`aulora_native_auth_tx_<digest prefix>`,
with a `Max-Age` 30 seconds longer than the server transaction lifetime), so two
sign-ins started in one browser coexist instead of overwriting each other; a
mismatch never clears any cookie; only the transaction named by the request is
ever expired, after a successful mint, after a finish that consumed its
transaction, or when its row has expired. `native/finish` requires that cookie, verifies
that the supplied
`challenge`, `return` and `tx` equal the stored transaction, and consumes it in
the same mutation that mints the code. Without a matching transaction cookie,
finish mints nothing and redirects to the workspace error page. That binding
matters because `SameSite=Lax` cookies are sent on a cross-site top-level
navigation: a crafted finish URL with an attacker's own challenge would
otherwise read the victim's ambient session and mint a code for it. The server
echoes `tx=<value>` on every redirect back, including success and error
redirects and a same-origin web return, and the client accepts a callback only
when it matches the pending transaction's `tx` and workspace. Matching the
public origin alone no longer authenticates a callback: a forged error or code
link is ignored without clearing the pending sign-in. The same rule applies to
an error delivered on the custom scheme: the desktop shell and mobile app store
it for the sign-in screen only when it names their pending transaction and
workspace. A client treats a callback with no `tx` as invalid for this flow, so
an older workspace that does not echo `tx` cannot finish native or desktop
provider sign-in. Those workspaces also do not serve
`/api/auth/native/start`, so the client update and the backend update must ship
together for provider sign-in; local email/password sign-in and existing
sessions are unaffected. The server and both clients share one ten-minute
transaction lifetime (`NATIVE_AUTH_TX_TTL_MS` in `@aulora/core`). A finish after
that lifetime redirects with the allowlisted `auth_expired` code, which the
clients show as "Sign-in took too long, please try again." The client writes its
pending record before the start request, so its local lifetime can lapse just
ahead of the server row; the transaction cookie therefore lives 30 seconds
longer than the row. If the local pending record is missing anyway (for example
cleared storage), a callback still shows that one message only when it is an
`auth_expired` redirect with a well-formed `tx` that names the workspace the app
is currently using. No other error or code is accepted without a pending record,
and that display-only case neither completes a sign-in nor clears anything.

A custom-scheme (`aulora://`) return is bound to the start transaction and the
PKCE verifier, but any app on the device can claim that scheme. A malicious app
that receives the callback is outside this protection, even though it still
cannot exchange the code without the verifier for a client-started flow. Treat a
compromised device as compromised: the binding prevents a remote attacker who
did not initiate the flow from completing it, not local malware from observing
the callback. Verified app links (Android) and universal links (iOS) are the
robust fix.

Deep links are no longer allowed to carry a session cookie. Older mobile builds
that accepted `aulora://auth/callback?cookie=…` (or the fallback launch-URL
cookie) must update before provider sign-in works against this backend. There is
no link-driven cookie fallback in the current client. When rolling this out to a
mixed fleet, treat the client update as required for provider sign-in and raise
`AULORA_MIN_CLIENT_VERSION` after the recommended-version notice has run. Local
email/password sign-in and existing sessions are unaffected.

The new `nativeAuthHandoffs` and `nativeAuthTransactions` tables are additive.
Handoff rows are deleted when exchanged and start transactions when consumed or
after ten minutes; both are swept in bounded batches by a cron through the
`by_expires` index. An upgrade needs no backfill, and older rows from before the
feature do not exist.

## Solo-call timeout

The backend now disconnects a person who has been alone in a voice channel or
conversation call for the workspace's solo-call timeout (five minutes by
default, `AULORA_CALL_ALONE_TIMEOUT_SECONDS`, overridable at runtime). This is a
compatible expansion:

- `calls` gains the optional `aloneSince`, `aloneDeadline`, `aloneJobId` and
  `endedReason` fields, and the call queries gain optional `aloneDeadline`,
  `aloneTimeoutSeconds` and `endedReason` response fields. `aloneJobId` tracks
  the single pending enforcement job so re-arming cancels the previous one.
  Older clients ignore them; older stored calls simply have none.
- `calls.stay` is a new mutation used by the **Stay** button. Clients from
  before the feature never call it and lose nothing.
- An existing solo call needs no backfill: the 30-second call sweep arms it the
  first time it runs, and a call that has already exceeded the window ends on
  that pass. Newly solo calls are armed immediately by the mutation that removed
  the second-to-last participant.

Older clients are still disconnected by the server. Enforcement deletes the
solo participant's seat and ends the call; every client already treats a call it
is no longer part of, or one that ends, as a reason to tear down its media and
leave. Older clients just do not show the explanatory notice or the last-minute
**Stay** hint, which are additive UI.

No minimum client version change is required. LiveKit rooms are not touched:
the repo mints room tokens but has no media-server admin API, so a disconnected
device closes its own room connection when the roster change tears the call
down.

## Call seat generations

Every client pairs its peer-to-peer connection with a participant's seat
`session`, and rebuilds the connection when that number changes. The backend
used to raise it only when a different device took the seat over. A device that
came back to its own still-live seat (the app was killed, crashed or reloaded
without reaching `calls.leave`) kept the same session, so the participant that
makes the offer kept its connection to the engine that was gone and never
offered again: both people stayed in the call, but neither heard the other.

`calls.start`, `calls.join` and `scheduledCalls.join` now start a new session
whenever they re-seat someone who already holds a seat in that call, from the
same device too, and drop the signalling addressed to or from the old one. No
function, argument, response field or stored shape changes, and released web,
desktop and mobile clients already handle a new session, so they recover from
such a rejoin without an update.

Current clients no longer claim a seat they are already connected to when Start
or Join is pressed for that call. A released desktop or mobile build that does
(for example the direct-message call button pressed during that call) restarts
its own connections: when that device is the one that makes the offer, the pair
stays silent until either side leaves and rejoins. Updating the client removes
this. No minimum client version change is required.

## Release-author checklist for a breaking change

1. Prefer a compatible expansion: add optional fields or a versioned API, deploy
   readers that accept both shapes, and keep existing names and response shapes
   for supported clients.
2. Backfill stored data in bounded, resumable batches and verify completion
   before tightening validators.
3. Ship and verify the new client against the new backend before enforcing a
   minimum.
4. Publish the breaking change in the release notes, then raise
   `AULORA_RECOMMENDED_CLIENT_VERSION` and finally
   `AULORA_MIN_CLIENT_VERSION`.
5. Test the oldest supported client against the new backend, plus a new client
   during the rollout window where the old backend may still be serving.
6. Keep the minimum in place while the incompatible backend runs. Lower it only
   with a compatible backend, and never set it above the oldest client the
   release notes still support.

The broader publication process, deploy order, rollback limits and upgrade
evidence are in [Preparing and publishing a release](releasing.md).

## Upgrade behavior for chat data

On the first signed-in shell mount after upgrade, the web client removes the old
shared, un-namespaced outbox and v1 drafts. Their queued unsent message and draft
text is preserved in a one-time recovery notice under the **first account that
signs in on that browser**. The notice is scoped to that account, persists locally
until dismissed, and is never shown to other accounts. These old records lack
server/account identity, so they cannot safely be restored for automatic sending.

`notifications.unreadSummary` now excludes thread replies from both unread and
mention counts. This changes badge counts for older clients too; thread inbox
participation continues to track replies separately.

Deleting a message redacts it but does not revoke its attachment bytes. This is
a known limitation: channel-authorized users can still access those files.

A minute cron automatically backfills legacy attachment channel scopes and the
member-role reverse index, up to 500 messages or 1000 members per tick. The
additive `migrationProgress` table stores cursors and counts atomically with each
page. No released server wrote the optional legacy server cursor fields, so an
interrupted older run without persisted progress restarts safely from the
beginning. A previously scheduled `backfillMemberRoles({cursor})` job may fail
argument validation once because the mutation now accepts no arguments; the
minute cron supersedes it. Intermediate ticks leave the public-config server
row unchanged; its completion markers are written once and completed jobs read
only that singleton.
Until attachment backfill reaches a historical message, its unscoped uploads
remain readable only by their uploader. Repair requires the file uploader to
match the legacy message author; foreign-author references are skipped and
counted, preserving private uploads. Role-expanded mentions are restricted
to the target channel's audience; explicit user mentions retain their behavior.

Finalize retries keep their original file scope: same-scope retries remain
idempotent, while a different channel or board returns an explicit error.
Until role backfill completes, expansion still scans legacy members and is
subject to Convex transaction limits.

## Broadcast mention markers

Mention lists remain uncapped, and role mentions now expand to all matching members,
including while the member-role reverse index is being backfilled. Large thread mention
fan-out is processed in background chunks after the first 100 users, so those thread
inbox entries may appear shortly after sending. The API changes are additive: sends
accept optional `mentionEveryone` and `mentionHere` arguments, message views include
those fields, and thread inbox rows add `viewerMentioned` and `mentionedUserIds`. Older
clients need no update. Pagination bounds each read batch, not the total work in a send:
very large lists can still hit Convex transaction, document or scheduler payload limits.

`messages.send` accepts optional `mentionEveryone` and `mentionHere` booleans.
`server.publicConfig.capabilities.mentionMarkers` is `true`; clients must omit these
arguments when that capability is absent on an older server (Convex rejects unknown
arguments). Message views always return both booleans, defaulting to `false` for old
rows; stored fields are optional and require no backfill.

The server honors a marker only with the channel-effective `MentionEveryone` permission
and its matching whole token outside quotes and code (using the case-insensitive
boundary regex documented below). Otherwise the message sends normally with no broadcast
marker or ping. Legacy explicit `mentionUserIds` remain accepted unchanged, and
mentionable roles still expand server-side with channel access checks.

Broadcast recipients are resolved at dispatch time with current channel access,
workspace membership, bans, preferences and presence. `@everyone` addresses the visible
channel audience; private channels require channel membership. DMs, group DMs, and
thread replies (`threadRootId` set) treat both marker tokens as plain text and never
honor markers. Thread replies notify according to the channel's recipient rules;
participation governs thread inbox discovery and badges. `@here` addresses online
members only for push, excluding stale/offline sessions. DND excludes mass-only push for
both `@everyone` and `@here`. Existing active-device suppression still applies. Both
markers count as a mention for every viewer except the author in lazy badges, including
offline viewers of `@here`. Optional `notificationPrefs.suppressMassMentions`, available
via `notifications.setPref` and in web and mobile settings (and returned by `getPrefs`),
suppresses broadcast push at server or channel scope; channel settings override the
server default. It does not suppress badges.

`LEGACY_BROADCAST_EXPANSION_LIMIT = 100` preserves old-client highlights: an honored
marker additionally stores the visible audience in `mentionUserIds` when that audience
has at most 100 members. Resolving a small audience in a large workspace can finish
asynchronously. Message and bot-event views expose optional `broadcastDirectUserIds`
only when a snapshot exists; use it instead of expanded `mentionUserIds` to distinguish
direct mentions for suppression. `readStates.summary` adds `massMentionCount`, the
mass-only subset of `mentionCount` in the same bounded scan (explicit/role mentions take
priority). No extra reads are required. Larger audiences store just the marker (plus any
explicit/role mentions). Old clients still receive server push/wakes, but lose the
broadcast highlight in very large channels. No minimum-client or API-version change is
required. Verify both client/server rollout directions before release; synthetic backend
tests do not replace a live upgrade test.

An edit cannot add a ping; an existing marker persists even if its token is deleted. Any
recognized broadcast token consumes a separate per-author mass-ping rate limit of three
sends per 60-second fixed window, across channels and both markers. This also applies to
legacy pre-expanded sends without marker arguments, when the sender has
`MentionEveryone` in a non-DM context, including thread replies (whose markers are
ignored but still consume this budget); excess sends fail with "You're mentioning
everyone too often. Try again in a minute." Ordinary sends retain their existing limit.
Broadcast badges ignore messages older than the viewer's workspace join or
private-channel join; history highlights may remain. Explicit user/role and accessible
#channel/#category mention reasons are merged before mass-only suppression and @here
presence filtering, with the ordinary candidate's preference channel preserved: source
membership uses source preferences, otherwise the first mentioned channel governs;
active-device, mute and notification-level checks still apply. Senders must be able to
view mentioned channels and all channels in a mentioned category. Thread inbox/badge
discovery is participation-based. The legacy array inbox examines at most 500
participation candidates. The additive `messages.threadInboxPage` endpoint, advertised
by `capabilities.threadInboxPaging`, pages 50 participation candidates at a time,
mentioned first, without a total candidate cap. Current web and mobile clients expose
Load more threads and use the legacy endpoint only against servers without that
capability. Mentioned threads precede the remaining activity-ordered pages. The legacy
inbox retains its 50-row display cap. The badge independently examines the newest 50
unacknowledged mentioned participation rows through
`threadParticipants.by_user_mentioned` (`userId`, `mentioned`, `lastReplyAt`),
rechecking roots and channel access. It can undercount when inaccessible or stale roots
occupy that bounded window. `messages.markThreadMentionsSeen({ lastReplyAt?: number })`
clears at most 50 caller-owned mentioned rows, optionally through the supplied activity
watermark, and returns `{ cleared: number, hasMore: boolean }`. Repeat while `hasMore`
is true; a full batch conservatively reports true. New mentions rearm the badge.
Acknowledgement also clears inbox `viewerMentioned`; historical root mention lists never
restore an acknowledged badge. Older clients keep working but do not acknowledge
mentions. Neither root nor reply broadcast markers scan channels to discover threads;
ordinary explicit/role mentions retain participation behavior.

Historical `@everyone`/`@here` rows render as plain text on new clients when their flags
are false. There is intentionally no marker backfill: the database has no historical
channel-effective permission snapshot for the author at send time. Current roles,
membership and overrides cannot prove that permission. Inferring it would retroactively
manufacture broadcasts and unread mentions. As with Discord messages sent before a
permission change, those rows remain plain text. Marker fields are stored only when
true; views retain false defaults.

`notifications.setPref.level` is optional; omitted fields preserve existing
preferences, allowing suppression toggles without overwriting notification level. New
channel rows without an explicit level copy the server-level level at creation (default
`all`); later workspace-level changes do not overwrite that channel level.
`getPrefs.suppressMassMentions` is `boolean | null`: `null` means unset, so a channel
row falls through to workspace suppression. Pin/hide/mute row creation leaves this flag
unset. Pin/hide-created rows copy the workspace level and `muteUntil` at creation;
explicit mute/unmute overrides these with its own level and deadline. Suppression
continues to inherit dynamically. Suppression affects server push and local sound/OS
notification cues; badges keep counting both broadcast markers. The exact
case-insensitive token regex is `/(?<![\w@.-])@(everyone|here)(?![\w.-])/i`; email-like
tokens do not ping. Before token recognition, split on CRLF/LF, blank lines whose first
non-whitespace character is `>`, and blank fenced code (including delimiters). Fences
open with at most three spaces followed by at least three backticks or tildes; close
with the same character, at least the opening run length, and only trailing whitespace.
Quoted lines cannot open/close a surrounding fence; an unclosed fence consumes the rest
of the text. Join remaining lines with LF, then replace inline code spans with a space:
an opening backtick run pairs with the next exactly equal-length run (even across
lines); unmatched runs remain prose. Then mask bare URLs with a space before applying
the regex. These rules apply to marker recognition and legacy-send budget accounting.

Broadcast delivery now uses five-minute leases and a bounded minute recovery cron. The
initial page job is persisted atomically with the send. Each page and each
`(message,user)` recipient receipt has a transactional unique indexed key; completed
receipts skip subsequent attempts, expired leases can be reclaimed, and stale workers
cannot complete a newer worker's lease. Pre-upgrade claims without leases are
recoverable. Recovery reads at most 100 expired and 100 legacy claims per tick.
Completed receipts and leases are retained for the existing 24-hour replay window and
pruned in bounded 500-row batches. Each page or recipient receipt has at most 12 lease
claims (including the first attempt); legacy rows start counting on their next claim.
Permanently failing endpoints that do not return `gone` are retried after five-minute
leases expire, until that attempt cap or the 24-hour window is reached. Exhausted claims
become terminal during recovery; a partial multi-device retry may repeat successes.

**Remaining transport limitation:** delivery attempts are at least once within that
replay window, but external wakes are not exactly once. A crash after a provider accepts
a wake and before the receipt commits can repeat that wake; a partial multi-device
failure can also retry a successful device. Neither empty Web Push nor the current
mobile relay offers a durable message/user idempotency acknowledgement. End-to-end
duplicate prevention requires that protocol/receiver change; a database claim alone
cannot supply it. Do not advertise exactly-once push. Internal cursors retain the
`aulora-broadcast-v1:` prefix. `notifications.dispatchNow` remains a compatibility no-op
returning `{ sent: 0, skipped: "noop" }`.

Large broadcasts are delivered in pages. A page schedules its continuation as soon
as the page is first claimed, before its recipients are delivered, so a transport
outage does not stop later pages from being created, and each page has its own 12
attempts (about an hour of five-minute leases). The continuation is chained from
that claim, not stored independently. If a continuation fails before it claims its
page, it is rescheduled only while the previous page is still being retried. Once
the previous page completes or exhausts its attempts, the remaining recipients are
not reached and are dropped at the 24-hour replay horizon.

Unread summaries expose the additive `massMentionCount` subset of `mentionCount`. Web
and mobile projections retain it; the shared core summary helper subtracts only that
subset for suppressed unopened-channel cues, preserving direct user and role cues. Older
servers without the split retain conservative suppression. Both clients now use core's
reply-first `sendThreadReply` for **Also send to #channel**. The reply owns uploads; the
additional channel copy contains text and its own channel-eligible mentions. A copy
failure is reported separately and never retries an accepted reply.

Legacy highlight limitation: clients before the marker-aware 1.5.0 client still lose
broadcast highlights when the visible audience exceeds 100. Version 1.5.0 and later
derive highlights from the marker regardless of audience size. The server retains its
bounded expansion for old clients: expanding arbitrarily large audiences into one
`mentionUserIds` array would exceed Convex's document limit, even with chunked writes.
This does not cap broadcast recipient delivery or lazy badges. No minimum-client gate is
raised by this additive change.

Autocomplete now shares a stable core ordering: `@here`, `@everyone`, roles, then users,
before the suggestion display limit. Broadcast suggestions and channel-copy markers
remain permission-gated and hidden in DMs. Deleted message views redact broadcast and
direct-mention metadata along with text; edits never create new mention markers or
delivery jobs.

## Backup requests

The backup runner and the server can be updated separately, and all of this is additive.

| Runner | Server | Result |
| --- | --- | --- |
| older | newer | Nightly backups and their results work as before. The runner never checks in, so `backups.request` is refused with the reason. Before, it stored a request that nobody answered. |
| newer | older | `backups:poll` is unknown. The runner logs that once and makes the nightly backups. It sends `requestId` only for a request it got from the server. |

`backups:poll` also answers whether nightly backups are on, and the runner asks before each one.
Only a clear "off" stops it: with an older or unreachable server it makes the backup. Up to
release 1.9.1 the runner ignored **Disable nightly backups**, so owners who used it may rely on
backups they believe are off. `instanceSettings.backupsChangedAt` is absent on those servers, and
the panel warns until an owner confirms or changes the setting. Name this in the release notes.

`backups.status` gains `runner`, `request` and `frozen`. A client on an older server finds
none of them and leaves the button as it was. An expired request is stored as `failed` with a
message, because older clients and schemas don't know another status.

Polling is one HTTP request every 30 seconds for each runner. The query reads at most three documents
and no clock, so Convex serves it from its cache until a request, the freeze or the instance
settings change. A check-in writes one small row every 5 minutes. That row has its own table, so it only
refreshes `backups.status`, which the open Backups panel uses. A `settle` job runs every
15 minutes only while a request is open.

## Push endpoints

Clients register the URLs that pushes go to, so servers treat them as untrusted.

- **Push relay, UnifiedPush.** Up to release 1.9.1 it sent a request to any URL. It now needs
  `https` and public addresses, connects only to the addresses it checked, and follows no
  redirect. **A UnifiedPush server on a home network stops getting wakes until it is listed in
  `UNIFIEDPUSH_ALLOWED_HOSTS`.** Name this in the release notes. A refusal is answered with 410:
  every released server repeats a broadcast wake after any other error but 404.
- **Web Push from the server.** It needs `https` and a public host name, and follows no redirect.
  Endpoints that browsers hand out meet this. Convex can't look names up, so a public name that
  points to a private address isn't noticed. The request then still fails, unless that service has
  a valid certificate for the name.

## Bundled call relay

With the coturn service of release 1.9.0 or 1.9.1, a direct call fails if **both** members need the
relay. They reach each other at the relay's external address. coturn turns that into its own address
in the Docker network, which the ranges added in 1.9.0 refuse. The Compose files now allow that one
address. Calls where only one member needs the relay were not affected. Streams through LiveKit
never use this relay.

`deploy.sh` and the staged updater now also update a running push relay and call relay. Up to
release 1.9.1 no update reached them. A server that takes this release with the updater of 1.9.1
needs `docker compose --profile turn up -d --no-deps coturn` and
`docker compose --profile push-relay up -d --no-deps push-relay` once, where these run.

## Beside Aulora 2

2.0 is another server, and its apps can't open servers of 1.x. Nobody may get there by an
ordinary update. Since release 1.9.2 the installers, the updater and the desktop app stay on major
version 1 by themselves. **Older releases don't, and nobody can change them any more. Only the names
below protect them.**

### Never publish this in this repository

| Never | What would happen |
| --- | --- |
| A tag `v2.0.0`, or any other `vX.Y.Z` that isn't 1.x | `install.sh` and `install.ps1` of 1.7.0 to 1.9.1 take the highest such tag when the checkout isn't exactly on a release. Every updater up to 1.9.1 offers it if `latest.json` can't be read and GitHub calls it the latest. With automatic updates it then builds that commit on the live server |
| A tag such as `v2.0.0-rc.1` | The same updaters offer it on the beta channel, even if it is never the latest |
| Anything but the newest 1.x release as GitHub's "latest" | 1.x servers and desktop apps look there. Create every other release with `--latest=false`, also `apps-stable`, `server-stable` and `server-beta` |
| A "latest" release without `latest.json`, or one whose `version` or `workspace` isn't 1.x | Apps and servers find no update, or 2.0 |
| 2.x images as `latest`, `1` or `1.x` of `aulora-web`, `aulora-setup`, `aulora-smtp-gateway`, `aulora-bot-runner`, `aulora-transcriber`, `aulora-backup` or `aulora-push-relay` | Servers that set `AULORA_IMAGE_TAG=latest` would run them |
| 2.x on the branch `release` | Installations up to 1.6.2 were made from it and pull it |
| A deleted or moved 1.x tag, release or image | Older servers update through them, and people come to 2.0 through 1.9.2 |

2.x uses the tags `aulora-2.Y.Z`, `apps-stable`, `server-stable` and `server-beta`. No released updater or installer
takes them for a version.

### How people get the 2.0 app

| Their app | After their server has moved |
| --- | --- |
| Desktop from 1.9.2 | **Update now** reads `releases/download/apps-stable/latest.json`, which is built in, and installs 2.0. If that fails, **Get Aulora 2** opens the page of `apps-stable` |
| Phones from 1.9.2 | **Get Aulora 2** opens that page. It never leads to the store |
| Any from 1.9.2, on a system that is too old for 2.0 | They stay as they are. The app says what 2.0 needs, and **Open in browser** opens the workspace |
| Desktop and phones before 1.9.2 | Their button leads to the newest 1.x. After that update they get the row above. So 1.9.2 or newer has to stay the latest release and the store's app |
| Browser | A reload brings 2.0 |

A 1.x app never asks for 2.0 by itself: not in the update settings, the menu or the recommended
version. It does so only while the connected server requires 2.0.0 **and** reports a 2.x version. A
server that requires 2.0.0 but still runs 1.x is moving. Its apps say so and offer nothing, so a move
that is called off leaves nobody with the wrong app.

If a server gives no answer, or stays "moving", an app from 1.9.2 reads
`/.well-known/aulora.json` at the workspace's own address, after 5 seconds and then every minute. So it
finds a server that has moved, also if the old Convex address is gone. Older apps don't. They need that
address, or the workspace removed and added again.

`apps-stable` needs these before the first server moves:

- `latest.json` in Tauri's format with `version`, and the targets `darwin-aarch64`, `darwin-x86_64`,
  `windows-x86_64`, `linux-x86_64` (AppImage) and `linux-x86_64-deb`, all signed with the updater key
  of 1.x. A signature that names a version has to name the announced one.
- Links for iOS and Android in its text, because phones open the page itself.
- `needs` in `latest.json`, once a limit differs from what 1.9.2 has built in (macOS 12, Windows 10
  version 1809, iOS 18, Android 10). The feed wins in both directions, and a damaged entry counts as none:

  ```json
  "needs": {
    "macos": { "version": "12.0", "name": "macOS 12" },
    "windows": { "version": "10.0.17763", "name": "Windows 10, version 1809" },
    "ios": { "version": "18.0", "name": "iOS 18" },
    "android": { "version": "10", "name": "Android 10" }
  }
  ```

  `glibc` stands for Linux and has no built-in limit. The name is what people read, up to 60 characters.

**What the 2.0 packages must keep, so that the 1.x updater can install them:**

| System | Needed |
| --- | --- |
| macOS | A `.app.tar.gz` with one app folder at its top. The updater puts it where the old app was and starts `CFBundleExecutable`. Keep the bundle ID `dev.spwnd.aulora`, the signing team and the scheme `aulora` |
| Windows | An `.exe` installer that understands `/P`, `/UPDATE`, `/R` and `/ARGS` like Tauri's NSIS template, installs for the current user, and uses the product name `Aulora`. By that name it finds the old folder and uninstaller |
| Linux, AppImage | One AppImage. It overwrites the old file, whose name stays |
| Linux, Debian | The package name `aulora` and a program at `/usr/bin/aulora-desktop`, or the app doesn't come back after the update. `dpkg -i` installs no dependencies, so a new one makes it fail. The person then needs the page |

1.x has no autostart entry to take over.

### Before 1.9.2 is published

It is the app that people have on the day of their move. A 1.9.3 only helps those who install it before.

What has to be in it, beside what `main` has already:

| Change | Why only 1.9.2 can bring it |
| --- | --- |
| Freezing a large server (#265, in `main` since #272) | The last step of the old server. Without it, a large one can't be exported |
| Finishing the backfills before the freeze (#330) | A server that came from 1.4.1 or older only recently would have to wait hours before it can be frozen |
| Offering 2.0 only where it runs, and finding a server that has moved (#288) | The old app decides both, on the day of the move |
| Leaving the choices for a device to 2.0: sound, voice, theme (#309) | They are in the web view of 1.x, which 2.0 can't read. Without it, people set them again |
| The push relay understands `"v": 2` (#286) | Its image comes only with a release of 1.x. Without it, phones with 2.0 still get their notifications, but Android shows only "New message" |
| The push relay tells a phone that a notice is over (#310, after #286) | The same image. An older relay refuses these pushes, and a notice stays until somebody opens the app |

What has to have passed:

- [ ] The large rehearsal, with 50,000 messages in one channel, into the 2.0 that people will get
- [ ] The checks of #286, #288, #309, #310 and #330, and those of `main` after all of them
- [ ] An app that says that its system is too old, seen once on a real one: macOS 10.15 or 11, or an iPhone before
      iOS 18. After the move, **Open in browser** has to work there. The web client needs Safari 16, Chrome or Edge
      108, or Firefox 102, so on macOS 10.15 it needs Firefox
- [ ] A phone with 1.9.x that still gets its notifications through the new relay
- [ ] The oldest iOS and Android of 2.0 are confirmed. The feed can still correct them
- [ ] It is on Google Play and in TestFlight, not only on GitHub. Older phones reach 2.0 only through it
- [ ] Fixes for phones without a store work ([mobile OTA](github-actions.md#faster-desktop-and-mobile-updates)):
      `EAS_PROJECT_ID` is set when 1.9.2 is built, and one was tried. Desktop has nothing like it
- [ ] Every desktop package of 2.0 has replaced a 1.x app once, with the updater that 1.9.2 contains
- [ ] Every operator we can reach has a backup made by hand. On most Linux servers 1.1.0 to 1.9.1 never made the
      nightly one, and their list shows **Requested** for each night as if they had
- [ ] The [release notes](release-notes-v1.9.2.md) are still right. They name the backups, the second **Restart**
      after the first one stops ("Expected one engine image"), the [list for UnifiedPush](#push-endpoints) and the
      [two commands for the relays](#bundled-call-relay)

Not solved by 1.9.2, and why:

| What | Instead |
| --- | --- |
| A Linux computer without a driver for Vulkan or OpenGL | No question to the system answers that safely, and a wrong "no" would lock people out. 2.0 says so when it starts, and 1.x can be installed again |
| Apps before 1.9.2 on a system that is too old | They can't get 2.0 directly, because their feed only has 1.x. They get 1.9.2 first, and that checks |
| Somebody who installs 2.0 by hand on an old system | The page names the oldest systems. The Windows installer refuses, and macOS doesn't open the app |
| Intel apps on a Mac with an Apple chip | They get the Intel app of 2.0. Its own updater can change that later, which isn't built yet |

**Stores.** While 1.x servers exist, 2.0 must not replace the app on today's store listings: a store
updates every phone, whatever its server runs. If it is published there later, set the Actions variable
`STORES_SERVE_2=true` first. `release.yml` then sends no 1.x build to Google Play or TestFlight, which
would replace 2.0. TestFlight builds expire after 90 days, so until then 1.x needs a new one in time.
