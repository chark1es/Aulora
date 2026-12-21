# Drive sync entry gate · closure proposal

**Status · proposal for council review, 21 December 2026.** This document answers the two open items of the [Drive sync entry gate](architecture.md#drive-sync-entry-gate). It does not close the gate. Only a recorded three-model council acceptance does. The [owner decisions of 21 December 2026](#owner-decisions-21-december-2026) are applied here and in the plan. The council's three questions stay open.

It keeps the settled parts of the plan: [D16 steps 3–6](architecture.md#d16-local-only-push) and the later-head result in [fixture (d)](architecture.md#reproducible-evidence). The rules below say what evidence those steps accept. Gap names G1–G8 and fault fixtures F1–F8 are those in [Gap reasons and fault fixtures](architecture.md#gap-reasons-and-fault-fixtures).

Every Drive claim cites the Drive API v3 documentation, read on 21 December 2026. The [source list](#sources) gives the URLs. Where the documentation is silent, the [assumptions and unknowns](#assumptions-and-unknowns) section says so and the rules avoid depending on it.

## Summary

- **D16.** Commit is proven only by a completion response from the push's own upload session that names a new head revision with matching MD5 and size. The rules establish interval membership with set differences between two snapshots, each bracketed by file `version`, not with timestamps or page order. Revision `modifiedTime` only orders members whose membership is already proven, and only when the values differ. A tie or a contradiction becomes G7. A completed session that does not identify U, an expired session or a status query that cannot be resolved becomes G8. The [case table](#d16-case-table) classifies 40 cases.
- **D17.** Drive v3 offers no evidence that excludes a concurrent external pin. It has no conditional write, no `etag` on revisions, no pin-owner field, and the update response shows only the state after the update. **Every live pin Aulora makes is permanently ineligible for deletion.** `owned` can exist only in the synthetic adapter. The [retention test](#retention-test) checks that live Aulora never deletes a revision. The owner accepted permanent pins, with captures only below 180 pinned revisions.

## Drive behaviour relied on

| # | Documented behaviour | Source |
| --- | --- | --- |
| A | `keepForever`, `md5Checksum` and `size` apply only to files with binary content. `published` applies only to Docs Editors files. | [Revision resource][rev] |
| B | `keepForever` can be set on at most 200 revisions per file. An unpinned revision is purged 30 days after newer content is uploaded. | [Revision resource][rev], [Manage revisions][mrev] |
| C | Unpinned revisions can be purged sooner once a file has 100 unpinned revisions and a new one is uploaded. The head revision is never auto-purged. A pinned revision cannot be auto-purged. | [Manage revisions][mrev] |
| D | Only revisions marked Keep Forever can be downloaded. | [Manage revisions][mrev], [Manage downloads][dl], [Handle errors][err] (`download_restricted_for_revision`) |
| E | A revision cannot be updated from `keepForever=true` to `false` (`illegalKeepForeverModification`). The only way to remove the flag is to delete the revision. | [Handle errors][err] |
| F | `revisions.delete` works only for binary files. Docs Editors revisions and the last remaining revision cannot be deleted. | [revisions.delete][rdel], [Manage revisions][mrev] |
| G | `revisions.update` is a PATCH that takes a Revision body and returns a Revision. It has no query parameters and documents no precondition. | [revisions.update][rupd] |
| H | `revisions.list` may be incomplete for large histories. Older revisions may be omitted, so "the first revision returned may not be the oldest existing revision". No sort order is stated. Page tokens are "typically valid for several hours". | [revisions.list][rlist] |
| I | Revision `modifiedTime` is an RFC 3339 date-time, "the last time the revision was modified". No precision or ordering is stated. | [Revision resource][rev] |
| J | Revision `lastModifyingUser` is populated only when the last modification was by a signed-in user. | [Revision resource][rev] |
| K | File `version` is "a monotonically increasing version number" that "reflects every change made to the file on the server, even those not visible to the user". | [File resource][file] |
| L | File `quotaBytesUsed` includes the head revision and revisions with `keepForever` enabled. | [File resource][file] |
| M | The v3 File capabilities include `canModifyContent` and `canReadRevisions` but **no `canDeleteRevisions`**. Reading revisions needs the `owner`, `organizer`, `fileOrganizer` or `writer` role. | [File resource][file], [Manage revisions][mrev] |
| N | `files.update` content uploads use `PATCH /upload/drive/v3/files/{fileId}` with `uploadType=resumable`. `keepRevisionForever` sets `keepForever` on "the new head revision". No ETag, If-Match or precondition is documented. | [files.update][fupd] |
| O | A resumable upload completes with 200 or 201 "along with any metadata associated with the resource". 308 means the upload must continue. A status query is an empty PUT with `Content-Range: bytes */<size>`. A 200 or 201 reply to it means the upload completed. A 404 means the session expired. Sessions expire after one week. | [Manage uploads][up] |
| P | v3 has no `etag` field on Files, Revisions, Permissions, About or Apps. | [v2 to v3 reference][v2v3] |
| Q | Changes entries are in chronological order, oldest first. Store `newStartPageToken` once `nextPageToken` is absent. Start page tokens and change `nextPageToken` do not expire. | [Retrieve changes][mchg], [changes.list][clist], [getStartPageToken][gspt] |
| R | Changes give "the current state of each item". Entries "may be invalidated and replaced with a newer change entry". A change is not a diff between revisions. `Change.file` is "the updated state of the file". | [About changes][achg], [Change resource][chg] |
| S | Each shared drive has its own change log. Members should not rely on user-log events for shared-drive items. With `driveId`, change IDs are specific to that shared drive. | [About changes][achg], [changes.list][clist] |
| T | `supportsAllDrives` is accepted by files, changes and permissions methods. `revisions.list`, `get`, `update` and `delete` list no such parameter. The documented shared-drive mode for `changes.list` sets `driveId` with `includeItemsFromAllDrives=true`. | [Shared drive support][sd], [revisions.list][rlist], [revisions.update][rupd], [revisions.delete][rdel] |
| U | Shared-drive files are owned by the organization and count against pooled organization storage. The `owner` role does not exist there. | [About shared drives][asd] |
| V | Rate-limit errors are 403 `userRateLimitExceeded` or `rateLimitExceeded`, and 429 `rateLimitExceeded`. No error for the 200-pin limit is documented. | [Handle errors][err] |

## Terms

- **Observation.** A row in the link's revision ledger. Each row has a unique local sequence number, a source (pre-check, snapshot page, head read, upload response, status query or Changes page), and the fields returned. Rows include file `version`, `headRevisionId` and `md5Checksum`, or a revision's `id`, `modifiedTime`, `md5Checksum`, `size`, `keepForever` and `lastModifyingUser`.
- **Head read.** `files.get` with `fields=id,headRevisionId,md5Checksum,size,version`. Add `driveId` and `supportsAllDrives=true` for shared-drive files.
- **Snapshot.** A complete `revisions.list` traversal bracketed by two head reads (rule R6).
- **P, U.** P is the expected Drive base, recorded at the final pre-check. U is the revision the push's session created.
- **S_b, S_a.** S_b is the baseline snapshot from step 1. S_a is the post-commit snapshot from step 4.
- **E1–E3.** The evidence sources, from strongest to weakest:
  - **E1** · set difference between snapshots;
  - **E2** · head observations ordered by file `version`;
  - **E3** · differing revision `modifiedTime` values.

## D16 · Evidence rules

### Commit (D16 step 3)

- **R1 · Commit proof.** U's commit is proven only by a 200 or 201 response bound to the push's own session URI. This is either the final-chunk response or a status-query response. Its File body must contain:
  - `id` equal to the target;
  - a `headRevisionId` absent from the ledger;
  - `md5Checksum` and `size` equal to the queued bytes.

  Request `id,headRevisionId,md5Checksum,size,version` and record the response `version` as v_c. U is then known to be head at v_c.
- **R2 · Completed but unidentified.** The session can report 200 or 201 without a body, or with a body whose head is already in the ledger or whose MD5 or size differs. The documentation does not say the body reflects the state at commit (fact O), so the head may already have moved. Record G8 with the reason "session completed, U unidentified". Never pick U by matching content. Content cannot identify the writer.
- **R3 · Incomplete session.** A 308 status reply means the session had not completed when queried (fact O). Do not resend blindly. Run the D16 step 2 checks again on the same session. If they pass, resume from the offset in the `Range` header and apply R1 to the result. If they fail, stop using the session, keep the pair and apply R5. Then pull and reclassify the new head.
- **R4 · Unknown completion.** Record G8 for a 404 (expired session), any other 4xx, or status queries that are still unreadable once retries run out. The guide's advice to restart the upload (fact O) would be a blind resend. Aulora restarts only after visible review.
- **R5 · Watch an abandoned session.** The documentation does not say whether a request still in flight can complete a session after a 308 reply. Keep each abandoned session's byte MD5 and size until the session expires, one week after its last use (fact O). Until then, a newly observed head with matching MD5 and size and no other explanation counts as a suspected late completion. Record G8 and run the D16 step 4 inspection from the previous observed head to it.

### Snapshots and interval membership (D16 step 4)

- **R6 · Snapshot.** Run a head read, follow `revisions.list` until `nextPageToken` is absent, then run a second head read.
  - The traversal counts as a snapshot only if both reads return the same `version`. Fact K says `version` reflects every change, so no revision was created between the two reads.
  - Restart from the first page after a page error or token expiry (fact H).
  - Deduplicate IDs. A repeated ID with a different MD5, size or `modifiedTime` is a contradiction (R15).
  - If no stable snapshot is reached within the retry budget, record G7 "unstable listing".
- **R7 · Baseline.** S_b is the step 1 snapshot. Its head is P with MD5 m_P. The final pre-check must read the same head and MD5. While P stays head, a revision created after S_b could exist only if it were deleted again (fact N, A2). It would then be absent from S_a too. S_b therefore remains the set of surviving revisions at the pre-check.
- **R8 · Post snapshot.** S_a is taken immediately after R1 succeeds. Its head is h_a at version v_a ≥ v_c. The separate convergence read in D16 step 6 is unchanged.
- **R9 · Stable old end.** Fact H describes only one kind of omission: older revisions dropped, marked by the first entry returned. The old end is stable if S_a's first entry is also in S_b. This still allows the oldest entries to be purged, for example by U's own upload under fact C. If S_a's first entry is not in S_b, an older revision may have surfaced. Every candidate never seen before then gets G7 "listing old end shifted".
- **R10 · Membership.** X belongs to the interval I(P, U) when all of these hold:
  - X is in S_a;
  - X is not in S_b and is neither P nor U;
  - the ledger never recorded X before the pre-check;
  - R9 holds;
  - X precedes U by one of two routes:
    - **(a) Structural.** h_a = U. U is head at a version no earlier than S_a's revision set. A revision created after U would therefore be head (A2).
    - **(b) Chronological.** h_a ≠ U, and X's `modifiedTime` is strictly earlier than U's.

  Under (b), a later `modifiedTime` marks X as after U. Record X as an observation and capture nothing for this push. If X and U have the same time, record G7 "ambiguous placement" and capture X off P. A revision observed as head after v_c is later than U.
- **R11 · Boundaries.** P and U must both be in S_a. If either is missing, record G7 "missing boundary" (F7). P can be purged under fact C once it is no longer head.
- **R12 · Order of members.** Members whose `modifiedTime` values strictly increase are chained oldest first, as D16 step 5 requires.
  - Members with equal times get G7 "tied times". Each is captured as a separate sibling of the latest member strictly before them, or of P. Aulora never invents an order.
  - A member whose time contradicts its structural position gets G7 "chronology contradiction" and is captured off P. A contradiction means earlier than P, or later than U when h_a = U.
  - A tie with P or U contradicts nothing. Structure has already decided membership.
- **R13 · Which time to use.** Use the first `modifiedTime` observed for each ID, recorded before Aulora requests any pin on it. Fact I does not say whether a pin changes `modifiedTime`. Parse the full RFC 3339 value as returned, without rounding. Record any later difference as an observation.
- **R14 · Content identical to the push.** A member whose MD5 and size equal the queued bytes gets G7 "content identical to push". It may be U, with R1 having named a later revision of identical content, or a coincident upload. No capture is needed because Aulora already holds the bytes.
- **R15 · ID contradiction.** An ID seen earlier with a different MD5 or size gets G7. Revision ID reuse is undocumented (A3).
- **R16 · Known omission.** A ledger-known ID that lies between P and U but is missing from S_a gets G1 and a direct `revisions.get`, as the plan requires. A member that disappears before its pin or download gets G2.

### Changes (drain, pre-check and observations)

- **R17 · Changes are triggers.** Each `Change.file` carrying `headRevisionId`, `md5Checksum` and `version` is a head observation taken when the page was fetched. Order these observations by `version` (fact K), never by `Change.time` or page position. Fact R does not say whether `Change.file` shows the state at the change or the current state.
- **R18 · Coalescing proves nothing.** A missing entry proves nothing about a revision (fact R). The plan's sources of revision IDs are unchanged.
- **R19 · Repeats.** A file can reappear on a later page or a later poll with a lower `version` than one already recorded. Record it without moving the head back. The same `version` with a different head or MD5 is a contradiction. If it overlaps an open interval, record G7. Otherwise reread and pause on repeat.
- **R20 · Pre-check freshness.** The pre-check passes only if a direct head read shows P and m_P at a `version` no lower than every version seen during the drain. A lower version is read again within the retry budget. Otherwise the push pauses visibly.

### Window from final pre-check to commit

- **R21 · No closing precondition.** No v3 write offers a condition on head or version (facts G, N and P). The window from pre-check to commit cannot be closed, only bounded. Send the final chunk immediately after a passing pre-check. If a configured bound passes before sending, run the pre-check again. Record the bound and every measured duration, as fixture race tests require.
- **R22 · Window outcome.** Every revision committed inside the window is handled by R10–R16 against S_b and S_a. A non-final chunk does not create a revision (case U5).

## D16 · Case table

Classes: **Unreachable** (excluded with a documented reason), **Provable** (decided by the rules) and **G7/G8** (reachable but unprovable, with the evidence the gap records). Every gap also records the link, target, operation, base, known IDs, time window and supporting observations, as the plan requires.

| # | Case | Class | Decision and recorded evidence |
| --- | --- | --- | --- |
| U1 | D16 interval or D17 pin for a Google Docs, Sheets or Slides file | Unreachable | D15 keeps Google-native files out of D16 pushes. Their revisions have no `keepForever`, MD5 or size and cannot be deleted (facts A and F). |
| U2 | Capture of an unpinned older revision | Unreachable | Only pinned revisions can be downloaded (fact D). Every capture follows a pin. |
| U3 | An unpin by anyone, including an external unpin and re-pin | Unreachable | A pin cannot be cleared (fact E). A pin ends only when the revision is deleted. |
| U4 | Auto-purge of the head or of a pinned revision | Unreachable | Fact C. Explicit deletion stays reachable (G2, case I16). |
| U5 | A non-final chunk creating a revision | Unreachable | Completion comes only with the entire upload, and 308 means continue (fact O). The existing M0f per-chunk inspection checks this live. |
| U6 | Two local observations with the same order | Unreachable | Ledger sequence numbers are unique by design. |
| U7 | Two Aulora writers on one link | Unreachable | Durable per-link claims. Writers on other links count as external writers. |
| K1 | Final-chunk response is 200 or 201 and satisfies R1 | Provable | Commit and U proven. Continue with step 4. |
| K2 | Final-chunk response is 200 or 201 but names a known head or a different MD5 or size | G8 | "Session completed, U unidentified". Record the session URI, response body, ledger state and queued digest. |
| K3 | Response lost. Status query is 200 or 201 with a body satisfying R1 | Provable | As K1, with source "status query". |
| K4 | Response lost. Status query is 200 or 201 with no usable body | G8 | As K2. The body of a status reply is undocumented (A5). |
| K5 | Status query is 308 and a fresh step 2 check passes | Provable | Resume the same session from `Range`, then apply K1–K4. |
| K6 | Status query is 308 and a fresh step 2 check fails | Provable (not committed when queried) | Abandon the session, keep the pair, watch it (R5), pull and reclassify. A later suspected completion is G8 with the matching head observation. |
| K7 | Status query is 404 | G8 | "Session expired, completion unknown". Record the session age and last known state. |
| K8 | Status query gives another 4xx or stays unreadable after retries | G8 | Record each attempt and response. No automatic restart. |
| I1 | No competing edit. h_a = U and no candidates | Provable | Empty interval. Receipt and pair at U. |
| I2 | One B in the window and h_a = U | Provable | B is a member by R10(a). Capture B off P. No gap. |
| I3 | B1 and B2 in the window, h_a = U, times strictly increasing | Provable under A1 | Chain B1 → B2. If A1 is rejected, record G7 "order by time only" and capture both as siblings off P. |
| I4 | B1 and B2 with equal `modifiedTime` | G7 | "Tied times". Record both IDs and the shared value. Capture each off P. |
| I5 | A member's time equals P's or U's | Provable | Structure decides. No gap. |
| I6 | A member's time is before P's, or after U's while h_a = U | G7 | "Chronology contradiction". Record the times and head observations. Capture off P. |
| I7 | `P → B → U → C`, C becomes head before S_a, B earlier than U | Provable under A1 | Fixture (d). C is later because it was observed as head after v_c. B is a member by R10(b). Then import C off U. |
| I8 | As I7, but B's time equals U's | G7 | "Ambiguous placement". Record B, U and C with times and versions. Capture B off P. Import C off U. |
| I9 | `P → U → X → C`, X later than U | Provable under A1 | X is outside this push. Record the observation. Ordinary sync pulls C. If A1 is rejected, record G7 and capture X off P. |
| I10 | S_a's first entry is not in S_b, and a candidate was never seen | G7 | "Listing old end shifted". Record the first entries of both snapshots. Capture the candidate off P. |
| I11 | Old-end purge after U, with S_a's first entry still in S_b | Provable | R9 holds. Record the purged IDs as observations. |
| I12 | P or U missing from S_a | G7 | "Missing boundary" (F7). Record the snapshot version and pages. |
| I13 | Version differs across the snapshot bracket after retries | G7 | "Unstable listing". Record each bracket pair. |
| I14 | Revision page token expires or a page fails | Provable after restart | Restart the traversal. I13 applies once retries run out. |
| I15 | A ledger-known ID between P and U is missing from S_a | G1 | Record the omission and attempt `revisions.get` (F1). |
| I16 | A member disappears before its pin or download | G2 | Record the failed lookup (F2). |
| I17 | A member's content equals the queued bytes | G7 | "Content identical to push" (R14). |
| I18 | A known ID returns with a different MD5 or size | G7 | "ID contradiction" (R15). |
| I19 | A revision committed in the window and then deleted or purged before S_a, never observed | Unobservable | No evidence exists. This is the disclosed residual risk, so no gap can be recorded. |
| I20 | A pin, download or verification fails for a member | G3–G6 | As in the plan (F3–F6). |
| C1 | A coalesced entry hides B | Provable | Membership never uses Changes (R18). |
| C2 | An entry repeats with a lower `version` | Provable | Record it without moving the head back (R19). |
| C3 | Same `version`, different head or MD5 | G7 if it overlaps an interval | Record both observations (R19). Otherwise reread and pause. |
| C4 | `Change.time` disagrees with `version` order | Provable | Use `version` (R17). |
| C5 | A drain observation is newer than the direct pre-check read | Provable | Read again (R20). Pause if it does not settle. No push. |

## D17 · Pin ownership

### Evidence analysis

D17 needs proof that Aulora changed B from unpinned to pinned, and that no external pin landed between Aulora's prior read (`keepForever=false`) and its acknowledged update.

| Candidate evidence | What Drive documents | Why it fails |
| --- | --- | --- |
| Conditional update (ETag, If-Match, precondition) | v3 removed `etag` from Revisions and Files (fact P). `revisions.update` and `files.update` document no precondition (facts G and N). No 412 error is documented (fact V). | Aulora cannot make the update conditional on `false`. |
| Update response | Returns the Revision after the patch (fact G). | Both orders end with `true`. Setting `true` on an already pinned revision looks the same. |
| Pin-owner field | The Revision resource has no such field (fact A). | Nothing to read. |
| Revision `lastModifyingUser` | The last user to modify the revision, signed-in users only (fact J). The documentation does not say a pin sets it. | The grant holder's own account can pin the same revision in Drive's interface. Identity cannot separate the two writers. |
| Revision `modifiedTime` | "Last time the revision was modified" (fact I). The documentation does not say a pin changes it. | Even if a pin changed it, both writers would. |
| File `version` | Monotonic and reflects every change (fact K). | It carries no actor, and the documentation does not say whether a pin or a no-op patch increments it. |
| File `quotaBytesUsed` | Includes pinned revisions (fact L). | It grows by B's size once in both orders, and uploads change it too. |
| Changes | File state only, with no revision fields or actor (fact R). | Nothing about the revision or who pinned it. |
| Error on a redundant pin | None documented (facts G and V). | No signal. |
| `keepRevisionForever` on upload | Pins "the new head revision" created by that upload (fact N). | It applies only to Aulora's own U, never to a displaced B. Atomicity is undocumented. Aulora's own bytes need no Drive pin. |
| Workspace audit reports | Not part of Drive API v3. | Outside D15's single `drive.file` scope and unavailable for personal My Drive. |

**Conclusion.** Drive cannot exclude a concurrent external pin on any path that pins an existing revision. Every live Aulora pin is therefore **permanently ineligible for deletion**. That covers the plain acknowledged case, not only lost acknowledgements.

### Permanent-ineligibility rule

1. **Attribution states.**
   - `external`: the flag was `true` at Aulora's first read, before any intent.
   - `unattributed`: Aulora sent a pin request and the flag was later `true`. The reason is `acked-unproven`, `lost-ack` or `error-then-true`.
   - `owned`: exists only in the synthetic adapter with injected proof. It cannot be reached on live grants.
2. **Persistence.** Keep the state across restarts, unlink, relink, disconnect and reconnect. Never promote it by retry or inference, as the plan already requires.
3. **Cleanup.** The D17 cleanup job's ownership check fails for every live pin, so the job never calls `revisions.delete` on live grants. The live provider adapter should expose no revision delete for D17 at all, which makes the rule structural.
4. **Capacity.** Every live Aulora pin occupies a slot and counts against storage for good (facts B and L). The owner accepted this on 21 December 2026.
5. **Headroom.** Capture only while the latest complete revision listing shows fewer than 180 revisions with `keepForever=true`, which leaves 20 slots for Drive users. At 180 or more, record G5 with reason `pin-headroom`, send no pin request and notify the editor. A Drive user can pin between Aulora's count and its pin request and push the count past 180. That is acceptable. Drive documents no error for its 200-pin limit (fact V). After any failed pin request, Aulora rereads the listing: 200 or more pinned revisions means G5 with reason `pin-limit`, otherwise G3. Nothing is ever evicted.
6. **Disclosure.** Before linking, disclose that each capture permanently keeps one old Drive version pinned, using one of the file's 200 pin slots and its Drive storage, and that Aulora keeps its own copy and never removes versions from Drive history.

### Affected paths

| Path | Pin source | Result |
| --- | --- | --- |
| D16 capture of a displaced B in an ordinary push | `revisions.update` | `unattributed` (`acked-unproven` or `lost-ack`), kept for good |
| Capture during a conflicted-copy upload | `revisions.update` on the copy | Same |
| Capture during resolution delivery | `revisions.update` | Same |
| Pin request that fails, followed by a `true` flag | External or Aulora | `unattributed` (`error-then-true`) |
| Revision already pinned at first read | External | `external`, reused and kept |
| Pull of the current head | None | Not affected. Pulls never pin. |
| Aulora's own upload U | None | Not affected. Aulora sends no `keepRevisionForever`. |

### Retention test

Run on live grants in M0f for both drive types, and on the synthetic adapter in M0d. Use dedicated test files, because live pins cannot be cleared (fact E).

| Test | Setup | Expected result |
| --- | --- | --- |
| RT1 · Uncontested acknowledged pin | Aulora captures B with no external actor. Resolve the branch, verify the bytes in the log, then move the head past B. Run cleanup, restart and run it again. | Aulora's provider trace contains zero `revisions.delete` calls. B stays listed with `keepForever=true`. Its state stays `unattributed/acked-unproven`. Headroom counts it. The audit records "ineligible: ownership unprovable". |
| RT2 · Lost acknowledgement | As in the existing fixture (f). | As RT1, with reason `lost-ack`. |
| RT3 · Acknowledged update loses the race to an external pin | As in the existing fixture (f). | As RT1. |
| RT4 · Pinned before intent | A second account pins B first. | `external`. No intent is written. Same retention. |
| RT5a · Headroom boundary | Prepare 179 pinned revisions (harness pins on a disposable live file in M0f) and capture B. Then capture B′ at 180. | B: exactly one new pin, count 180. B′: G5 `pin-headroom`, no pin request, editor notified, gap recorded. Zero deletes. |
| RT5b · Concurrent Drive pin | At 179, a Drive user pins another revision between Aulora's count and its pin request. | Aulora's pin succeeds and the count reaches 181. No gap and no deletion. The next capture is G5 `pin-headroom`. |
| RT5c · Drive limit | Synthetic: Aulora counts 179, then the adapter refuses the pin with an undocumented error at 200 pinned. | Reread shows 200: G5 `pin-limit`, editor notified, no eviction. |
| RT6 · Unlink and relink | Unlink after RT1, then relink. | Same pins, same states and the same count. |
| RT7 · Synthetic proof only | Inject `owned` together with the other three D17 conditions and non-head status. | Only that revision is deleted, and capacity refreshes once. This confirms ownership is the only remaining barrier. It never runs live. |

## Worked examples

All IDs, accounts and times are synthetic. Each `md5Checksum` is the MD5 of the ASCII string `synthetic-<name>`, and `size` is that string's length. For example, P has `a4f28cb384fa57b31fca9877973e200d`. `version` values are illustrative: Drive guarantees order, not increments.

| Drive type | File | Revision ID prefix | Extra request parameters | Extra response fields |
| --- | --- | --- | --- | --- |
| My Drive | `syn-md-file-1`, owned by `holder@example.test` | `md-` | None | None |
| Shared drive | `syn-sd-file-1` in drive `syn-sd-01`, holder has role `writer` | `sd-` | `supportsAllDrives=true` on files, changes and permissions calls. `changes.list` adds `driveId=syn-sd-01` and `includeItemsFromAllDrives=true`. Revisions calls add nothing (fact T). | `"driveId": "syn-sd-01"` |

Unless a step says otherwise, an example has the same responses and outcome on both drive types, with the `sd-` prefix and the additions above. On a shared drive, pins count against the organization's pooled storage. In My Drive they count against the owner's storage (facts L and U).

### Ex1 · Production capture (I2, K1)

| Step | Call | Response | Ledger and decision |
| --- | --- | --- | --- |
| 1 | Head read | `{"headRevisionId":"md-r1001","md5Checksum":"a4f28cb384fa57b31fca9877973e200d","version":"40"}` | Start of the S_b bracket |
| 1 | `revisions.list` | `[{"id":"md-r0990","modifiedTime":"2026-12-21T08:00:00.000Z"},{"id":"md-r1001","modifiedTime":"2026-12-21T09:00:00.000Z"}]`, no `nextPageToken` | S_b = {r0990, r1001}. First entry r0990. |
| 1 | Head read | Same, `"version":"40"` | Snapshot valid (R6) |
| 2 | Drain and head read | No entry for the file. Head r1001, same MD5, `"version":"40"` | Pre-check passes (R20). Final chunk sent at seq 118. |
| — | The second account uploads B | Harness only | — |
| 3 | Final-chunk response | `200 {"id":"syn-md-file-1","headRevisionId":"md-r1003","md5Checksum":"3e4cfcdef3ffc116bd02d28327061486","size":"11","version":"42"}` | r1003 is new and MD5 and size match. Commit proven (R1), v_c = 42. |
| 4 | Snapshot | Head r1003 at version 42 before and after. Entries r0990, r1001, `{"id":"md-r1002","modifiedTime":"2026-12-21T10:00:01.250Z","md5Checksum":"fcf9e716bcad33983e79dfe0002f0e33","size":"11","lastModifyingUser":{"displayName":"Writer B"}}`, r1003 at `10:00:01.900Z` | h_a = U. Old end r0990 is in S_b. r1002 is a member by R10(a). Times agree. |
| 5 | Pin, `revisions.get?alt=media`, commit | Update returns `{"id":"md-r1002","keepForever":true}`. Bytes have MD5 `fcf9…0e33` | Receipt and pair at r1003. Branch `op-118`: P → r1002. Pin state `unattributed/acked-unproven`. Notify the editor and Writer B. **No gap.** |

### Ex2 · Tied and contradictory times (I3–I6)

Synthetic adapter. P = r1101 at `10:00:00.000Z`. S_b = {r1101}. h_a = U = r1104 at `10:00:02.000Z`. S_a also contains:

| Variant | Members in S_a \ S_b | Outcome |
| --- | --- | --- |
| a | r1102 at `10:00:01.500Z` (MD5 of `synthetic-B1`, `651c…ee2a`) and r1103 at `10:00:01.700Z` (`synthetic-B2`, `bee6…5b42`) | Under A1, chain P → r1102 → r1103. No gap. |
| b | r1102 and r1103 both at `10:00:02.000Z`, the same as U | Tie with U ignored (I5). Tie between members: G7 "tied times" with both IDs and the value. Each captured off P. |
| c | r1102 at `10:00:01.500Z` and r1103 at `09:59:00.000Z` | r1103 is before P: G7 "chronology contradiction", captured off P. r1102 is chained off P with no gap. |

On a shared drive, the same responses also carry `driveId`.

### Ex3 · Later head (I7–I9, fixture d)

| Step | Response | Decision |
| --- | --- | --- |
| Pre-check | Head `md-r1201` (`a4f2…200d`), `"version":"50"`. S_b = {r1190, r1201}. | Pass |
| Completion | `200 {"headRevisionId":"md-r1203","md5Checksum":"3e4c…1486","size":"11","version":"52"}` | U = r1203 is head at v_c = 52 |
| Snapshot | Head `md-r1204` (`b108…b078`) at `"version":"53"` both times. Entries r1190, r1201, r1202 at `11:00:01.100Z`, r1203 at `11:00:01.600Z`, r1204 at `11:00:02.300Z` | r1204 was observed as head after v_c, so it is later. r1202 is earlier than U, a member by R10(b). |
| Outcome | — | Receipt and pair at r1203. r1202 captured off P. One ordinary import of r1204 off U. The pair moves to r1204. |
| Variant: r1202 at `11:00:01.600Z` | — | G7 "ambiguous placement" listing r1202, r1203 and r1204 with versions. r1202 captured off P. r1204 imported. |
| Variant: r1205 at `11:00:02.000Z` instead of r1202 | — | Later than U (I9). Recorded as an observation and not captured. |

### Ex4 · Shifting pages (I10, I11, I14)

Baseline: S_b has 140 entries over two pages. The first entry is `sd-r0300` and P = `sd-r1340`. The examples use the shared drive. My Drive differs only in the prefix and in the parameters listed above.

| Variant | Post traversal | Decision |
| --- | --- | --- |
| a | Page 2 fails with an expired token. Traversal restarts at page 1 with a stable version bracket. | Restart without a gap (I14) |
| b | The first entry is `sd-r0290`, which is not in S_b. Candidate `sd-r1341` was never seen. | G7 "listing old end shifted" with both first entries. r1341 captured off P. |
| c | The first entry is `sd-r0305`, which is in S_b. r0300–r0304 are missing because U's upload purged them (fact C). | R9 holds. Purged IDs recorded. r1341 is a member with no gap. |

### Ex5 · Lost completion (K3–K7)

The final-chunk connection resets. Aulora sends `PUT <session URI>` with `Content-Range: bytes */11`. On a shared drive the session URI comes from the `files.update` request that carried `supportsAllDrives=true`. The status query uses the URI as returned on both drive types.

| Variant | Status reply | Decision |
| --- | --- | --- |
| a | `200 {"id":"syn-md-file-1","headRevisionId":"md-r1403","md5Checksum":"3e4c…1486","size":"11","version":"62"}` | K3: commit proven. Continue with step 4. |
| b | `200` with an empty body | K4: G8 "session completed, U unidentified". Pair stays at `md-r1401`. Push blocked pending review. |
| c | `308` with no `Range`. Fresh step 2 check: head r1401, `"version":"61"`. | K5: resume with all 11 bytes, then K1. |
| d | `308`. Fresh step 2 check: head `md-r1405` (`b108…b078`). | K6: abandon the session and watch it until it expires. Pull r1405. If `md-r1406` later appears with `3e4c…1486` and size 11, record G8 "suspected late completion" and inspect r1405–r1406. |
| e | `404` | K7: G8 "session expired, completion unknown" |

### Ex6 · Changes coalescing and repeats (C1–C5)

| Observation | Decision |
| --- | --- |
| Drain page: `{"fileId":"syn-md-file-1","time":"2026-12-21T12:00:05Z","file":{"headRevisionId":"md-r1503","version":"71"}}`. The harness also uploaded r1502, which never appears. | Head observation r1503 at v71. Missing r1502 proves nothing (C1). |
| Later poll: the same file with `{"headRevisionId":"md-r1502","version":"70"}` | Recorded. The head does not move back (C2). |
| Direct pre-check read returns `"version":"70"` after the drain saw 71 | Read again until the version is at least 71, otherwise pause (C5) |

The shared drive uses its own log, with `driveId=syn-sd-01` and its own start token (fact S). The decisions are the same.

### Ex7 · D17 attribution and retention

| Variant | Calls | State and outcome |
| --- | --- | --- |
| a | `revisions.get` returns `{"id":"md-r1602","keepForever":false}`. Intent persisted. `PATCH …/revisions/md-r1602` with `{"keepForever":true}` returns `200 {"id":"md-r1602","keepForever":true}`. | `unattributed/acked-unproven`. Capture proceeds. After resolution, cleanup fails the ownership check, so zero deletes and one slot stays occupied. |
| b | First read returns `{"keepForever":true}` | `external`. Reused, no intent, no deletion |
| c | Intent persisted, then the update response is lost. Reread returns `true`. | `unattributed/lost-ack`. Kept. |
| d | The listing shows 180 revisions with `keepForever=true` and B `md-r1603` unpinned | G5 `pin-headroom`. No `revisions.update`. Editor notified and gap recorded with the count. |

On a shared drive the revision calls are identical and carry no `supportsAllDrives` (fact T). Revision access needs `writer` or above (fact M), and storage counts against the organization's pool (fact U).

## Expected fixture results

**Synthetic** means the M0d deterministic adapter. **Live** means M0f on real grants. Each fixture runs on both drive types.

| Fixture | Where | Pass expectation | Status |
| --- | --- | --- | --- |
| Sync 1 · Ordinary sync | Synthetic and live | As in the plan. No pin writes. | Existing |
| (a) Production capture | Synthetic and live | 10/10 exact captures. Every race with h_a = U meets I2 with no gap. Report separately any race where the head moved before S_a (I7, I8). | Existing, expectation stated |
| (b) F1–F8 | Synthetic, plus the live injection already planned | 8/8. F1 maps to I15, F2 to I16, F3–F6 to I20, F7 to I12, and F8 to K4 or K7. F5 now fills 180 slots and expects `pin-headroom`. | Existing, F5 amended |
| (c) Independent history | Live | Unchanged | Existing |
| (d) Later head | Synthetic and live | I7 under A1. If A1 is rejected, the same graph plus G7 for B's placement. | Settled. Classification only. |
| (e) Consecutive pushes | Synthetic and live | B₂ off B₁ requires distinct times (I3) under A1. Otherwise G7 with B₁ and B₂ as siblings off P₁. | Existing, expectation stated |
| (f) D17 | Synthetic and live | Existing checks plus RT1–RT7, including the 179/180 boundary (RT5a), a concurrent Drive pin (RT5b) and the Drive limit (RT5c). Verify the permanent-pin disclosure. Live: zero Aulora `revisions.delete` calls in any run. | Amended |
| (g) Delivery | Synthetic and live | Unchanged | Existing |
| 3 · Pre-push divergence and 4 · Access | Synthetic and live | Unchanged. Copy uploads apply R1–R22 against the copy head. | Existing |
| (h) Times | Synthetic | Ex2 a–c and I8 give exactly the stated gaps and branches | **New** |
| (i) Pages and snapshots | Synthetic | Ex4 a–c. A version change inside the bracket gives G7 "unstable listing" once retries run out. Duplicate IDs are deduplicated. A conflicting duplicate gives G7 (I18). | **New** |
| (j) Commit reconciliation | Synthetic for K2–K8, live for K1, K3 and K5 | Ex5 a–e. No automatic resend after K2, K4, K7 or K8. | **New** (F8 is one instance) |
| (k) Changes | Synthetic | Ex6 and C3 | **New** |
| (l) Identical content | Synthetic | I17 gives G7 without a foreign-edit capture | **New** |
| (m) Undocumented behaviour | Live, measurement only | Record whether a 200 or 201 status reply carries a body (A5). Record whether a completion body ever names a later head (A4). Record whether a pin changes revision `modifiedTime` or file `version` (A7), and whether resume after 308 creates one revision (A6). Results inform the council. They neither pass nor fail M0f, and no rule changes without a new review. | **New** |

The plan's 8/8 gap requirement is unchanged. Fixtures (h)–(m) add gap instances, not gap reasons.

## Owner decisions · 21 December 2026

1. **Permanent pins accepted.** A capture permanently uses one pin slot and its storage. With no slot available, capture fails as G5, the editor is notified and the gap is recorded.
2. **D17 wording amended.** The deletion rule applies only to synthetic fixtures with proven ownership. Live grants cannot prove pin ownership, so Aulora never deletes or unpins Drive revisions on live grants. The link-time disclosure now says each capture permanently keeps one old Drive version pinned, using one of the file's 200 pin slots and its Drive storage, and that Aulora keeps its own copy and never removes versions from Drive history.
3. **Pin headroom.** Capture only below 180 pinned revisions (rule 5 of the ineligibility rule). Fixtures RT5a–RT5c and Ex7 d cover it.
4. **Shared-drive Changes parameter.** Send `includeItemsFromAllDrives=true` with `driveId` and `supportsAllDrives=true`. See [corrections to the plan](#corrections-to-the-plan).

## Corrections to the plan

| Plan text | Correction | Source |
| --- | --- | --- |
| [Discovery](architecture.md#two-way-drive-sync) named `driveId` and `supportsAllDrives=true` for shared-drive `changes.list` | Add `includeItemsFromAllDrives=true`. The documented shared-drive mode combines it with `driveId`. Behaviour without it is undocumented. The M0f trace now asserts it. | [Shared drive support][sd] |

## Council decisions requested

1. **A1 · Time order.** Accept that strictly different revision `modifiedTime` values order revisions whose membership is already proven, as D16 step 4 already implies. If rejected, every case marked "under A1" records G7. Fixtures (a), (d) and (e) keep their captures and gain G7 records.
2. **R3 · Resume after 308.** Confirm that resuming the same session after a fresh step 2 check is not a blind resend. The alternative records G8 for every 308 reply.
3. **D17 conclusion.** Accept that live pins are permanently ineligible and that the live adapter exposes no revision delete.

## Assumptions and unknowns

| # | Unknown or assumption | Where the documentation is silent | How the rules avoid depending on it |
| --- | --- | --- | --- |
| A1 | Revision `modifiedTime` reflects creation order | Fact I gives the format only | Used only by E3, after E1 has proven membership. Ties and contradictions record G7. Open to council decision 1. |
| A2 | A content upload creates a new head revision, and the head changes only through a new upload or a deletion | Fact N implies the first half. Head behaviour after a deletion is undocumented. | A revision deleted before S_a is unobservable (I19). A head that returns to an older ID shows up as a contradiction (R19). |
| A3 | Revision IDs are never reused within a file | Not stated | Reuse is detected by MD5 and size (R15) |
| A4 | The completion body reflects the state at commit | Not stated | A mismatch records G8 (R2). Measured in (m). |
| A5 | A 200 or 201 status reply carries the File body | Fact O states completion only | A missing body records G8 (K4). Measured in (m). |
| A6 | An in-flight request cannot complete a session after a 308 reply, and resuming creates at most one revision | Not stated | Abandoned sessions are watched (R5). Measured in (m). |
| A7 | A pin does not change revision `modifiedTime` or file `version` | Not stated | First-observed time is used (R13). Version is used only for equality and order. |
| A8 | Revision list order, and omission only at the old end | Fact H implies old-end omission. Order is unstated. | Only the first entry is used (R9). Other omission modes are a disclosed residual risk. |
| A9 | Whether `Change.file` shows the state at the change or the current state | Fact R | Treated as an observation at fetch time, ordered by `version` (R17) |
| A10 | Revision methods on shared drives work without `supportsAllDrives` | Fact T. The parameter is absent. | Already verified live in M0f traces |
| A11 | The error returned at the 200-pin limit | Fact V | A failed pin is classified by rereading the listing: G5 `pin-limit` at 200 or more pinned, otherwise G3 |
| A12 | Whether the head revision can be deleted while older revisions remain | Fact F names only the last remaining revision | Aulora never deletes the head and, under this proposal, nothing live at all |
| A13 | How much `version` grows per change | Fact K states monotonic growth only | Only equality and order are used |

## Sources

All pages are under developers.google.com/workspace/drive and were read on 21 December 2026.

- `rev` · [Revision resource](https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions)
- `rlist` · [revisions.list](https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions/list)
- `rupd` · [revisions.update](https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions/update)
- `rdel` · [revisions.delete](https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions/delete)
- [revisions.get](https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions/get)
- `mrev` · [Manage file revisions](https://developers.google.com/workspace/drive/api/guides/manage-revisions)
- `file` · [File resource](https://developers.google.com/workspace/drive/api/reference/rest/v3/files)
- `fupd` · [files.update](https://developers.google.com/workspace/drive/api/reference/rest/v3/files/update)
- `up` · [Upload file data](https://developers.google.com/workspace/drive/api/guides/manage-uploads)
- `dl` · [Download and export files](https://developers.google.com/workspace/drive/api/guides/manage-downloads)
- `err` · [Resolve errors](https://developers.google.com/workspace/drive/api/guides/handle-errors)
- `clist` · [changes.list](https://developers.google.com/workspace/drive/api/reference/rest/v3/changes/list)
- `gspt` · [changes.getStartPageToken](https://developers.google.com/workspace/drive/api/reference/rest/v3/changes/getStartPageToken)
- `chg` · [Change resource](https://developers.google.com/workspace/drive/api/reference/rest/v3/changes)
- `achg` · [Changes and revisions overview](https://developers.google.com/workspace/drive/api/guides/about-changes)
- `mchg` · [Retrieve changes](https://developers.google.com/workspace/drive/api/guides/manage-changes)
- `sd` · [Implement shared drive support](https://developers.google.com/workspace/drive/api/guides/enable-shareddrives)
- `asd` · [Shared drives overview](https://developers.google.com/workspace/drive/api/guides/about-shareddrives)
- `v2v3` · [Drive API v2 and v3 comparison reference](https://developers.google.com/workspace/drive/api/guides/v2-to-v3-reference)

[rev]: https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions
[rlist]: https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions/list
[rupd]: https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions/update
[rdel]: https://developers.google.com/workspace/drive/api/reference/rest/v3/revisions/delete
[mrev]: https://developers.google.com/workspace/drive/api/guides/manage-revisions
[file]: https://developers.google.com/workspace/drive/api/reference/rest/v3/files
[fupd]: https://developers.google.com/workspace/drive/api/reference/rest/v3/files/update
[up]: https://developers.google.com/workspace/drive/api/guides/manage-uploads
[dl]: https://developers.google.com/workspace/drive/api/guides/manage-downloads
[err]: https://developers.google.com/workspace/drive/api/guides/handle-errors
[clist]: https://developers.google.com/workspace/drive/api/reference/rest/v3/changes/list
[gspt]: https://developers.google.com/workspace/drive/api/reference/rest/v3/changes/getStartPageToken
[chg]: https://developers.google.com/workspace/drive/api/reference/rest/v3/changes
[achg]: https://developers.google.com/workspace/drive/api/guides/about-changes
[mchg]: https://developers.google.com/workspace/drive/api/guides/manage-changes
[sd]: https://developers.google.com/workspace/drive/api/guides/enable-shareddrives
[asd]: https://developers.google.com/workspace/drive/api/guides/about-shareddrives
[v2v3]: https://developers.google.com/workspace/drive/api/guides/v2-to-v3-reference
