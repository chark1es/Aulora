# Drive sync entry gate · closure proposal

**Status · Closed · 21 December 2026.** This document answers the two open items of the [Drive sync entry gate](architecture.md#drive-sync-entry-gate). The council accepted the complete D16/D17 plan unanimously at `c93f7335`, as [recorded below](#council-decisions-21-december-2026).

**Entry to M0d and M0f.** Both now require only Checkpoint B, apart from M0d’s server side under the [owner decision of 23 December 2026](architecture.md#m0d-early-start-23-december-2026). Live results are still due in M0f for Checkpoint C. M0f must verify these open assumptions live:
- A10, through the M0f shared-drive trace assertion;
- A14, whether a status query extends session expiry;
- A15, that only a holder of the session URI can continue an upload;
- every fixture (m) measurement.

The council reviewed three rounds and then final checks before accepting. The [owner decisions of 21 December 2026](#owner-decisions-21-december-2026) are applied here and in the plan.

**Corrected 24 December 2026.** The review of the first implementation ([#159](https://github.com/chark1es/Aulora/pull/159)) found that R12 as accepted could lose a Drive edit. [What changed and why](#correction-24-december-2026) lists every rule touched.

**Extended 28 December 2026.** With step 4 built, R12 says what a capture or a durable gap does to an owed revision. [What was added](#extension-28-december-2026) lists it.

It keeps the settled parts of the plan: [D16 steps 3–6](architecture.md#d16-local-only-push) and the later-head result in [fixture (d)](architecture.md#reproducible-evidence). The rules below say what evidence those steps accept. Gap names G1–G8 and fault fixtures F1–F8 are those in [Gap reasons and fault fixtures](architecture.md#gap-reasons-and-fault-fixtures).

Every Drive claim cites the Drive API v3 documentation, or the Drive Activity API reference where stated, read on 21 December 2026. The [source list](#sources) gives the URLs. Where the documentation is silent, the [assumptions and unknowns](#assumptions-and-unknowns) section says so and the rules avoid depending on it.

## Summary

- **D16 commit.** Completion is proven only by a 2xx response from the push's own upload session whose body names the target and a new head with matching MD5 and size. That head is accepted as U only if the post-commit listings show it and no other unseen revision has the same content. Any ambiguity about U is G8. This includes a later upload of identical bytes, a named head missing from the listings, a completed session without a body, an expired session and an unresolved status query. A final chunk that fails or is interrupted always goes to a status query and is never restarted.
- **D16 interval.** A listing can omit any revision and has no stated order. Presence in a listing proves that a revision exists. Absence proves nothing.
  - Only head observations ordered by file `version` (E2) can place a revision after P, exclude it as later than U, or order two members.
  - A head of U after the commit proves that every listed candidate came before U.
  - Revision `modifiedTime` is corroboration only. It never proves membership or order and never excludes a candidate.
  - Every candidate that cannot be excluded is captured off P. A capture that lacks E2 proof records G7, so a typical race capture records G7 "baseline omission not excluded".
  - Every revision ever seen is accounted for or owed by name (R12). The order in which observations were recorded never says that a revision is older.
  - The [case table](#d16-case-table) classifies 54 cases.
- **D17.** Drive offers no evidence that excludes a concurrent external pin. **Every live pin Aulora makes is permanently ineligible for deletion**, as the council accepted. New pins are requested only while the pinned count, a lower bound, is below 180. The [retention test](#retention-test) checks that live Aulora never deletes or unpins a revision.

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
| H | `revisions.list` may be incomplete for large histories. Older revisions may be omitted, so "the first revision returned may not be the oldest existing revision". No sort order is stated. Nothing limits omissions to the old end. Page tokens are "typically valid for several hours". | [revisions.list][rlist] |
| I | Revision `modifiedTime` is an RFC 3339 date-time, "the last time the revision was modified". No precision or ordering is stated. | [Revision resource][rev] |
| J | Revision `lastModifyingUser` is populated only when the last modification was by a signed-in user. | [Revision resource][rev] |
| K | File `version` is "a monotonically increasing version number" that "reflects every change made to the file on the server, even those not visible to the user". | [File resource][file] |
| L | File `quotaBytesUsed` includes the head revision and revisions with `keepForever` enabled. | [File resource][file] |
| M | The v3 File capabilities include `canModifyContent` and `canReadRevisions` but **no `canDeleteRevisions`**. Reading revisions needs the `owner`, `organizer`, `fileOrganizer` or `writer` role. File `lastModifyingUser` is the last user to modify the file. | [File resource][file], [Manage revisions][mrev] |
| N | `files.update` content uploads use `PATCH /upload/drive/v3/files/{fileId}` with `uploadType=resumable`. `keepRevisionForever` sets `keepForever` on "the new head revision". No ETag, If-Match or precondition is documented. | [files.update][fupd] |
| O | A resumable upload completes with 200 or 201 "along with any metadata associated with the resource". 308 means the upload must continue. A status query is an empty PUT with `Content-Range: bytes */<size>`. A 200 or 201 reply to it means the upload completed. A 404 means the session expired. Sessions expire after one week, or one week of inactivity. The guide advises restarting after 4xx errors. | [Manage uploads][up] |
| P | v3 has no `etag` field on Files, Revisions, Permissions, About or Apps. | [v2 to v3 reference][v2v3] |
| Q | Changes entries are in chronological order, oldest first. Store `newStartPageToken` once `nextPageToken` is absent. Start page tokens and change `nextPageToken` do not expire. | [Retrieve changes][mchg], [changes.list][clist], [getStartPageToken][gspt] |
| R | Changes give "the current state of each item". Entries "may be invalidated and replaced with a newer change entry". A change is not a diff between revisions. `Change.file` is "the updated state of the file", a File resource. | [About changes][achg], [Change resource][chg] |
| S | Each shared drive has its own change log. Members should not rely on user-log events for shared-drive items. With `driveId`, change IDs are specific to that shared drive. | [About changes][achg], [changes.list][clist] |
| T | `supportsAllDrives` is accepted by files, changes and permissions methods. `revisions.list`, `get`, `update` and `delete` list no such parameter. The documented shared-drive mode for `changes.list` sets `driveId` with `includeItemsFromAllDrives=true`. `changes.getStartPageToken` accepts `driveId` and `supportsAllDrives` but not `includeItemsFromAllDrives`. | [Shared drive support][sd], [getStartPageToken][gspt], [revisions.list][rlist], [revisions.update][rupd], [revisions.delete][rdel] |
| U | Shared-drive files are owned by the organization and count against pooled organization storage. The `owner` role does not exist there. | [About shared drives][asd] |
| V | Rate-limit errors are 403 `userRateLimitExceeded` or `rateLimitExceeded`, and 429 `rateLimitExceeded`. No error for the 200-pin limit is documented. | [Handle errors][err] |
| W | File `modifiedTime` is writable, not output-only. Setting it also updates `modifiedByMeTime`. v3 sets the modified date automatically when the request body omits it. Whether a client-set value reaches the new revision's `modifiedTime` is not stated. | [File resource][file], [v2 to v3 reference][v2v3] |
| X | The Drive Activity API `activity.query` requires `drive.activity` or `drive.activity.readonly`. `drive.file` is not accepted. | [Drive Activity query][act] |

## Terms

- **Observation.** A row in the link's revision ledger. Each row has a unique local sequence number, a source and the fields returned. The source is a pre-check, snapshot page, head read, in-window head read, upload response, status query or Changes page. Rows include file `version`, `headRevisionId` and `md5Checksum`, or a revision's `id`, `modifiedTime`, `md5Checksum`, `size`, `keepForever` and `lastModifyingUser`.
- **Head read.** `files.get` with `fields=id,headRevisionId,md5Checksum,size,version`. Add `driveId` and `supportsAllDrives=true` for shared-drive files.
- **Snapshot.** A complete `revisions.list` traversal bracketed by two head reads with equal `version` (R9). A snapshot is stable, not complete.
- **P, m_P, U, H.**
  - P is the expected Drive base and m_P its MD5. Both are recorded at the final pre-check.
  - H is the head a completion body names.
  - U is the revision the push's session created. U is H once R2 confirms it.
- **v_pc, v_c.** The `version` at the final pre-check and in the completion body.
- **S_b, S_a.** S_b is the baseline snapshot from step 1. S_a is the post-commit snapshot from step 4. h_a is S_a's head.
- **Accounted for.** A revision that R12 explains without inspecting it: imported, one of our own pushes', the original, history at linking, or older by E2. So is one that step 4 has captured. Any other revision is **unexplained**.
- **Candidate.** An unexplained revision, neither P nor U, that is known when a push commits and was not already owed when its final chunk was recorded (R12).
- **Owed item.** A durable record that names one unexplained revision, kept until something accounts for it (R12).
- **Evidence.**
  - **E1** · presence. An ID seen in a listing or read existed at that time. Absence from a listing is never evidence (fact H).
  - **E2** · head observations ordered by file `version` (fact K).
  - **E3** · revision `modifiedTime`. Corroboration only (council decision 1, fact W).

## D16 · Evidence rules

The [provisional defaults](#provisional-budgets-and-bounds) below give every retry budget and bound.

### Commit (D16 step 3)

- **R0 · Session states and fenced sends (owner decisions 7A and 9).** Every upload session is in exactly one durable state.

  | State | Meaning | Requests allowed |
  | --- | --- | --- |
  | `active` | Owned by the current push job | Payload and status |
  | `outstanding` | Abandoned, unconfirmed or held by a G8, still being reconciled | Fenced status queries only, and none once completion is known |
  | `inert` | A 308 lacking some bytes, once no request can be in flight | None. Watched passively. |
  | `reconciled` | Proven by R1–R2, a qualifying 404 (R6) or a reviewed G8 | None. Watched passively until retirement. |

  - **Transitions.**
    - `active` → `reconciled`: R1–R2 prove U from the final-chunk reply (K1).
    - `active` → `outstanding`:
      - a lost or failed final-chunk reply;
      - a 308 whose fresh check fails;
      - a full-bytes 308;
      - push-deadline expiry after the final chunk;
      - worker takeover;
      - abandoning the push before the final chunk, because the step 2 check failed or R10 paused.
    - `active` or `outstanding` → `outstanding` with a G8 hold: a 2xx body that R2 or R3 cannot attribute. Completion is known, so the session gets no further queries.
    - `outstanding` → `active`: only by an R5 resume.
    - `outstanding` → `reconciled`:
      - R1–R2 prove U from a status reply (K3);
      - a qualifying 404 (R6);
      - review of its G8.
    - `outstanding` → `inert`: by R7.
  - **The fence.** Before every request on a session the worker rereads the durable session row. It sends only if:
    - its claim generation is current;
    - its remaining lease covers the request deadline plus the margin;
    - the state allows the request, as in the table.
  - **Lease renewal.** If the remaining lease is too short, the worker renews first. Renewal is fenced by generation, and a failed renewal stops the worker.
  - **Payload sends.** Before a payload-bearing send, R0 durably records the send's start time and byte range under the fence.
  - **Enforcement.** The provider adapter refuses sends from a stale generation. Request deadlines are enforced by closing the connection, not only by abandoning the wait. Aulora never resumes an `inert` session. The residual is a scheduler pause between the check and the send. That is the same lease limit accepted for the [M0b delivery lease](architecture.md#m0b-delivery-lease-assumption), and it is disclosed with I19.
- **R1 · Session completion.** Completion is proven by a 200 or 201 response bound to the push's own session URI, either from the final chunk or from a status query. Its File body must contain:
  - `id` equal to the target;
  - a `headRevisionId` H absent from the ledger when the last final chunk was recorded, meaning no row at or below the newest one then, read under the link's lock. A revision seen before the chunk left existed before it, so it is not U. A sighting of H after that, in an in-window read (R13), a drain page (R21) or an earlier reply, is allowed only if its MD5 and size match the body;
  - `md5Checksum` and `size` equal to the queued bytes.

  Request `id,headRevisionId,md5Checksum,size,version` and record `version` as v_c. H is then the candidate for U. Observations made by the current operation are reconciled through R1–R2 before any of them is treated as a possible late completion (R7). The order in which the reply and an in-window sighting arrive does not matter.
- **R2 · Identity of U.** Only **complete** traversals count as evidence here: every page read until `nextPageToken` is absent, with or without a stable bracket. A partial or errored traversal is retried and is not evidence. H is accepted as U only if both of these hold:
  - every complete post-commit traversal (R11) lists H with the queued MD5 and size;
  - no other revision unseen when the final chunk was first recorded has the queued MD5 and size.

  Both are judged, with R1 and R3, in the transaction that moves the pair and under the link's lock, over the reply, the traversals and the ledger as they are then. A complete traversal is stored with its last page, before the head read that closes its bracket, by whichever worker took it.

  The second condition counts every observation: an R13 read, any listing (complete or not) or a `Change.file`. A conflicting positive observation from any source is enough for G8.

  Otherwise record G8 "U identity ambiguous", keep the last committed pair and never resend automatically. This covers a status reply that names a later upload C of identical bytes, and H listed in some complete traversals but missing from another (K12). If no traversal completes within the push deadline, identity is unconfirmed and G8 takes precedence over the G7 of I14.

  The documentation does not say a completion body reflects the state at commit (A4). One residual case stays undetectable: U is absent from every observation while an identical later C is named and listed. It is disclosed with I19.
- **R3 · Completed but unidentified.** Record G8 "session completed, U unidentified" for a 2xx with no body, or with a body whose `id` differs from the target, whose head was in the ledger when the last final chunk was recorded, or whose MD5 or size differs. The same applies when H was sighted at any time with a different MD5 or size. Never pick U by matching content.
- **R4 · Failed final chunk.** A non-2xx reply (including 4xx such as a 403 rate limit, and 5xx) or an interrupted request never leads to a restart or resend. Aulora sends a status query on the same session and applies K3–K8 or K14. A 308 on the final chunk itself follows R5.
- **R5 · Resume after 308.** A 308 means the session had not completed (fact O). Aulora resumes only a 308 that lacks some bytes: no `Range`, or a `Range` ending before byte size − 1. A full-bytes 308 is never resumed in any phase (K14). The council accepted resuming on these conditions:
  1. A fresh D16 step 2 check must read the **same P and m_P** as the original pre-check. Passing against a new base is not enough. Otherwise abandon the session and mark it outstanding (R7).
  2. The R24 window bound and its timing restart from the new pre-check. Record both pre-checks.
  3. Resume from the `Range` offset and apply R1–R3. The session stays watched under R7 until the watch retires. Reconciliation by R1–R2, R6 or review does not end the watch.

  A resume returns the session from `outstanding` to `active`. After two resumes, abandon the session. R0 applies to every resume.
- **R6 · Status queries.** These failures are retried within the shared provider-retry budget:
  - 403 `userRateLimitExceeded` or `rateLimitExceeded`;
  - 429;
  - 5xx;
  - transport failures and timeouts.

  **404.** A 404 reconciles an `outstanding` session with no gap only when both of these hold:
  - its last durable 308 `Range` showed bytes still missing, and was obtained after the last payload-bearing request's deadline plus 30 s and after any previous worker's lease, which is the same timing test as `inert`;
  - R0 records no payload request after that 308.

  A session cannot commit without every byte. Any other 404 is G8 "completion unknown" (K7), unless R1 evidence proves completion. The exception is the scheduler-pause residual (L5, I19): a send that R0 never recorded. Digest matching catches it.

  **Other failures.** Record G8 at once for any other non-retryable 4xx. Also record G8 once retries are exhausted or the reply stays unreadable. Post-commit reconciliation reserves 2 of the push job's 5 provider-error retries: K0 and R4 status queries and R11 traversals draw from those 2. Fact O's advice to restart would be a blind resend. Aulora restarts only after visible review.
- **R7 · Outstanding sessions.** The documentation does not say whether a request still in flight can complete a session after a 308 or a lost reply (A6). Aulora handles that uncertainty as follows.
  - **Durable digests.** Keep every session's ID, byte MD5, size and **session boundary** in the ledger permanently, through unlink and relink. The session boundary is the last committed common pair, stored when the session leaves `active` (owner decision 11). Retirement never discards it, because retired-digest inspections run from it later. Also keep, until the watch retires:
    - its state, URI and operation;
    - the previous observed head, as evidence only;
    - the start times of its last payload-bearing request and its last status query;
    - its last durable 308 `Range`.
  - **Matching.** Match every new revision in any observation against the digests: head reads, listings (including an ordinary pull's) and `Change.file`. Exclude the one revision that R1–R2 attribute to the current push's own session, including after a successful watched resume. A second matching revision is still G8 under R2 and R18.
  - **On a match during the watch.** Record G8 "suspected late completion" and never downgrade it to G7.
    - Keep the **last committed common pair** unchanged: the last pair Aulora verified and imported, not merely the last observed head.
    - Start a durable step 4 inspection job from the stored session boundary to the matching revision, whatever the current pair is. The boundary was imported when it was stored, so excluding both endpoints as architecture step 4 does loses nothing. The previous observed head is kept as evidence only.
    - Every unimported revision in that range, including the previous observed head, is captured or recorded as a durable gap before reconciliation or retirement. The job survives restarts.
    - No ordinary import advances the pair until reconciliation.
  - **Before another push to the file.** Run a reconciliation job with its own 5-retry budget. It sends fenced status queries (R0) to every `outstanding` session. `inert` sessions get no queries.
    - 200 or 201 is a late completion, handled as above.
    - 404 follows R6.
    - 308 while a request could still be in flight means the push waits. A request could be in flight while the session's last **payload-bearing** request is younger than its deadline plus the R8 margin, or while a previous worker's lease is unexpired. Status queries never extend this. When neither holds, query again.
    - 308 lacking some bytes, once no request can be in flight, makes the session `inert`. Record it in the audit, keep the passive watch and let the push proceed without review.
    - 308 whose `Range` covers every byte means the server holds the whole upload and might still commit (K14). The push job ends there and is never resumed. The session stays `outstanding` with its own persisted 15-minute reconciliation deadline, outside the push deadline. Status queries continue within it, and the next push to the file waits. At the deadline, record G8 "complete bytes, uncommitted" with review. This block is bounded to one rare, unexplained anomaly. It is not the open-ended wait that owner decision 6 removed (owner decisions 8 and 9).

    A session completes only when someone sends its remaining bytes, and only Aulora holds the session URI (A15). Aulora keeps the URI encrypted in the journal and redacts it from logs, like a token.
  - **Retiring the watch.** Status queries may extend a session's life (A14), so "last use" includes them. The watch retires seven days after the later of the session's last payload-bearing request and its last status query. Retirement is its own reconciliation job with a 5-retry budget.
    1. After a restart, wait until ordinary sync has caught up, meaning the Changes drain has reached `newStartPageToken`. Imports need not be finished, so a G8 hold cannot stall retirement.
    2. Run one reconciliation traversal and match it against the digests. A match is still G8, because the watch has not retired yet.
    3. Whatever the traversal shows and nothing accounts for is owed by an item of its own from the moment it is recorded (R12). Step 4 captures it off the boundary with G7 "ambiguous placement". If pin headroom (rule 5 of the ineligibility rule) or Drive's 200 limit prevents a capture, record a durable G5 with reason `pin-headroom` or `pin-limit` instead. The pin cost is bounded, and nothing is lost without a record.
    4. Then retire the watch. Owed items outlive it: what is first seen later is owed in the same way.

    After retirement, an observation that matches a retired digest and is unseen in the ledger is a non-blocking **record**, “possible late completion (retired session)”.
    - The record is an annotation on that revision's ledger entry, and on its import if one happens. Matching content cannot identify the writer (architecture step 3), so the observed author is kept. The revision is attributed to Aulora's stale session only with independent session evidence of R1–R2 grade.
    - It starts a durable step 4 inspection job from the stored session boundary, and any competing revisions go through the normal capture rules.
    - It neither blocks pushes nor holds the pair. Blocking at this point recovers nothing the inspection does not (owner decisions 8 and 9).
- **R8 · Worker takeover.** A durable claim lease must exceed the longest provider request deadline plus a margin. Takeover moves the previous operation's `active` session to `outstanding`. Before step 1, a new worker on the link reconciles that operation's journaled sessions through R7, with fenced status queries only. A stale worker is refused by R0. One that gets through after a scheduler pause is caught by R7 matching as G8.

### Snapshots and interval placement (D16 step 4)

- **R9 · Snapshot.** Run a head read, follow `revisions.list` until `nextPageToken` is absent, then run a second head read. The traversal counts as a snapshot only if both reads return the same `version`.
  - Restart from the first page after a page error or token expiry (fact H). Each restart counts against the budget.
  - Deduplicate IDs. A repeated ID with a different MD5 or size is an ID contradiction (R20). A different `modifiedTime` is only an observation (R17).
  - A snapshot proves the listing was stable while it was read. It never proves that the listing is complete.
- **R10 · Baseline before the final chunk.** S_b is the step 1 snapshot, with head P and MD5 m_P. The final pre-check must read the same head and MD5.
  - An unexplained revision in S_b, stable or not, stops the push (R12). A listing can run ahead of both head reads around it.
  - If no stable S_b is reached within the budget, pause visibly before sending the final chunk and keep the last committed pair, as D16 step 2 requires. No gap is recorded and nothing commits.
  - After a restart the push begins again at step 1.
- **R11 · Post-commit traversal.** S_a is taken immediately after R1 succeeds. Its head h_a is at version v_a ≥ v_c. The separate convergence read in D16 step 6 is unchanged.
  - If no stable S_a is reached within the budget, record G7 "unstable listing" for the interval. Keep the verified captures.
  - R2 uses every complete traversal taken, stable or not.
- **R12 · Every revision is accounted for** (corrected 24 December 2026). Every revision a link has ever seen, in any observation, is at each commit one of:
  1. imported, attributed to one of our pushes by R1–R2, or the original;
  2. proven older by E2: seen as head, only at versions below the one that confirmed the pair, and at none inside the window of a push of ours. That window runs from the version that confirmed the push's base to its v_c. It has no upper end while the push may have written and no reply proved at which version. A head inside it may have been displaced by us, whatever the pair is by now;
  3. listed in the complete traversal taken when the file was linked, with a `modifiedTime` not after the original's, and not seen as head on the way. Linking may take several attempts. What every one of them saw goes into the ledger with the link;
  4. recorded: a candidate of a push interval, or an owed item of its own;
  5. **captured** (added 28 December 2026): its bytes are in the log, verified against the MD5 and size that Drive gave for it. A revision that matches a retired session's digest is held in the same way, by the save that session carried. That takes a listing, a head read or `revisions.get` that states those bytes (corrected 29 December 2026). The reply to an upload is no such reading: if it names the revision that the upload displaced, it states the upload's bytes for somebody else's version. Such a version is captured like any other, and so is one whose bytes retention has taken from the log.

  Anything else is unexplained, and the transaction that records its first sighting opens an owed item that names it. The item closes when 1, 2, 4 or 5 comes to hold, or when a durable G2–G6 names the revision and it cannot be newer than the pair. Never exclude a revision because a listing omits it, because of its time, or because its row came before another.
  - **Pushes.** A push does not send while a revision is unexplained and no pull has run since. It checks before opening a session, after S_b, at the pre-check and in the transaction that records each payload send, under the link's lock. It queues a pull instead.
  - **Pulls.** A pull that ends leaves the item open, in the transaction that moves the pair or in one of its own. The item then blocks pushes only while the revision may be newer than the pair: its `modifiedTime` is not known to be before the pair's, and it was never seen as head at a version below that of a head that is another revision. A head read says nothing about a revision that was only listed. A listing has no `version` to compare with, and the read may be stale at any `version`, for example when a rename came just before the edit.
  - **Candidates.** Every unexplained revision that is known when a push commits, is not excluded as later than U (R14) and was not owed before the send is a candidate of that push. First seen later, whether or not a watch is open, it is owed by its own item.
  - **Time** only raises a doubt, except in rule 3. It never excludes or orders a candidate (R15, R17).
  - **Captures and gaps** (added 28 December 2026). A revision that may be newer than the pair stops blocking pushes once it is captured, because nothing is lost by going over it. So does G2: Drive never deletes a head (fact C), so a revision that is gone was displaced already. A failed pin, download or verification (G3–G6) ends neither the doubt nor the block. An interval stops blocking once an inspection has listed the file again and each of its candidates is captured, imported or named by a gap.
  - **It ends.** A pull settles every revision seen by then. So a push that a pull follows can be stopped again only by a revision never seen before, or by a block, and a blocked link sends nothing. The push deadline bounds the attempts.
  - **What remains.** Two cases go unrecorded:
    - a displaced revision that Drive never shows us in any reply (I19);
    - an edit made while the file is being linked, if the linking traversal lists it, every head read up to the first push is stale, and its client set a `modifiedTime` no later than the original's (fact W). Rule 3 then takes it for history. This is the one place where a time explains a revision, because nothing else separates a file's past from an edit that Drive has listed and not yet shown as head.
- **R13 · In-window head reads.** While the final chunk is in flight, read the head about once a second. These reads are best-effort and never overlap. They are skipped while the project or user is rate-limited, and they draw nothing from the retry budget. A new head observed at a version above v_pc is E2 evidence that it came after P. Below v_c, it also came before U. These reads only add evidence. They never delay the final chunk.
- **R14 · Placement.** Each candidate X is decided by these rules:
  - **Before U.** Proven when h_a = U, because a later revision would be head (A2). Also proven when E2 shows X as head at a version below v_c.
  - **After P.** Proven only by E2 showing X as head at a version above v_pc. A stable S_b without X is not proof, because a revision that existed before P can be omitted from S_b (fact H).
  - **Later than U.** Excluded only by E2: X is h_a, or the ledger saw X as head at a version above v_c.

  | Before U | After P | Decision |
  | --- | --- | --- |
  | Proven | Proven | Member. Capture off P with no gap. |
  | Proven | Unproven | Capture off P with G7 "baseline omission not excluded" |
  | Unproven, not excluded | Either | Capture off P with G7 "ambiguous placement" |
  | Excluded as later | — | Not captured by this push. Recorded. |
- **R15 · Order.** Chain members in the order E2 head observations show. Capture members without E2 order as siblings off P, with G7 "order unproven". Aulora never orders by time.
- **R16 · Boundaries.** If P is missing from S_a, record G7 "missing boundary" (F7). P can be purged under fact C once it is no longer head. A named U missing from the traversals is G8 under R2.
- **R17 · Times.** Record the first `modifiedTime` observed for each ID, before Aulora requests any pin on it, at full RFC 3339 precision.
  - Times appear in every capture and gap record as corroboration.
  - A tie, a contradiction or a later different value is recorded as an observation. None of them changes a decision.
  - A client can set the file `modifiedTime` on upload (fact W). Fixture (m) measures what the revision then reports.
- **R18 · Content identical to the push.** A candidate other than U with the queued MD5 and size makes U's identity ambiguous. Record G8 under R2, never G7.
- **R19 · Known omission.** Keep the union of candidates seen across every recovery attempt and restart for the operation. A candidate seen before but missing on replay gets G1 and a direct `revisions.get`. This includes a ledger-known ID that E2 placed between P and U. G7 applies separately if its placement is still uncertain. A member that disappears before its pin or download gets G2.
- **R20 · ID contradiction.** An ID seen earlier with a different MD5 or size gets G7. Revision ID reuse is undocumented (A3).

### Changes (drain, pre-check and observations)

- **R21 · Changes are triggers.** Each `Change.file` carrying `headRevisionId`, `md5Checksum` and `version` is a head observation taken when the page was fetched. Order these observations by `version`, never by `Change.time` or page position. Fact R does not say whether `Change.file` shows the state at the change or the current state.
- **R22 · Coalescing proves nothing.** A missing entry proves nothing about a revision (fact R).
- **R23 · Repeats and freshness.** A file can reappear with a lower `version` than one already recorded. Record it without moving the head back.
  - The same `version` with a different head or MD5 is a contradiction. If it overlaps an open interval, record G7. Otherwise reread and pause on repeat.
  - The pre-check passes only if a direct head read shows P and m_P at a `version` no lower than every version the ledger holds. A lower version is read again within the budget. Otherwise the push pauses visibly.
  - A pass proves only that P was head at that `version`. Drive may answer several reads in a row from a stale copy, and a listing carries no `version` to compare. So a pass proves nothing about a revision that a listing showed, whenever it did: that one has to be accounted for (R12) before anything is sent (corrected 24 December 2026).
  - Both are checked once more under the link's lock in the transaction that records the send.

### Window from final pre-check to commit

- **R24 · No closing precondition.** No v3 write offers a condition on head or version (facts G, N and P). The window from pre-check to commit can be bounded but not closed.
  - Send the final chunk within the window bound after a passing pre-check. Otherwise run the pre-check again.
  - The bound holds for the bytes, not for the call (corrected 29 December 2026). The adapter waits for a place in the quota, a token and a connection, and all of that counts. It hands the bytes over only once it has a connection, and refuses if it is too late by then. Such a chunk is certainly unsent, so the pre-check runs again. This also holds for the last chunk of a resumed upload.
  - Record the bound, each pre-check and every measured duration, as the fixture race tests require.
  - R10–R20 handle every revision committed inside the window. A non-final chunk does not create a revision (case U5).

### Provisional budgets and bounds

These defaults are provisional. Fixture (m) measures the rate of `version` change on active files to tune them, because a busy file can starve snapshots.

| Budget or bound | Default | Reason |
| --- | --- | --- |
| Push deadline | 10 min from the final pre-check through step 4, persisted across restarts. Before that, the push job has 10 min of its own from when a worker first takes it, checked before every payload send. Time of a minute or more in which it was due and no worker had it doesn't count. **Changed on 28 December 2026:** it was “from when it was queued”, so a server that was off for a quarter of an hour, or many saves in front of it, left the link standing until somebody pressed “Try again”. The grant, the holder, the readers and Drive's head are read when the job begins, however long it waited. A 100 MiB file, the largest the log takes, needs under 3 min of payload at 1 MiB/s. | Bounds every wait and retry for one push. On expiry: before the final chunk, pause visibly. After it, follow R6. After proven completion, apply I14 or R2. Exception: a K14 session continues under its own 15 min deadline after the push job ends. |
| Whose job is next | In turn by the holder of the Google account, and by time among one person's jobs. Who may see a conflicted copy comes first. | **Added on 28 December 2026.** By time alone, one person with hundreds of linked files kept the saves of everybody else waiting. |
| A linked file that moved to or from a shared drive | The link stands. Only the holder of the Google account may let it follow. Any editor may go on with a file that was in the trash, unshared or read-only and is where it was. | **Changed on 28 December 2026:** any editor could. Others may read the file at its new place, and it is sent there in the holder's name, so it is the same as for new readers in Aulora. Aulora doesn't record who could read it before, so nobody can tell that they are the same. |
| Per-request deadline (R0) | 30 s for metadata, listing and status requests. Final chunk: capped at the upload chunk size, at most 64 MiB, with a deadline of 30 s plus its size at 1 MiB/s (at most 94 s). Enforced by closing the connection. | Keeps the final chunk well inside the push deadline and the lease margin meaningful |
| Provider-error retries | 5 per push job, shared by every request in it, with backoff of 1–16 s and full jitter | The plan's limit of five retries per job for rate limits, transient failures and timeouts. Status queries, snapshot pages and pre-check reads draw from this one budget. 2 are reserved for post-commit reconciliation (K0 and R4 status queries, R11 traversals). |
| Snapshot stability attempts (R9–R11) | 5 per snapshot, within the push deadline | A moved `version` is not a provider error, so it has its own count |
| Pre-check freshness rereads (R23) | 3 at 250 ms, 500 ms and 1 s, within the push deadline | Replica lag should settle within seconds, and the push is still unsent. |
| Window bound (R24) | 2 s from the pre-check's response until the final chunk leaves the adapter | Sending is meant to be immediate, so longer means a stalled scheduler. |
| Resumes after 308 (R5) | 2 per session | Bounds repeated pre-checks on one session |
| In-window head reads (R13) | About 1 per second, never overlapping and skipped under rate limits | Best-effort evidence at bounded quota cost |
| Claim lease margin (R0, R8) | Lease ≥ longest request deadline + 30 s, renewed under the fence before any send that would fail it | Same scheduler assumption as the M0b delivery lease. A failed renewal stops the worker. |
| Reconciliation jobs (R7) | Three job types, each with its own 5-retry budget:<br>• pre-push status queries;<br>• the full-bytes reconciliation job for K14, sending a status query every 60 s with jitter within its 15 min deadline;<br>• the retirement traversal. | The plan's per-job limit |
| Inert determination (R7) | 308 lacking some bytes, after the last payload-bearing request's deadline + 30 s and after any previous worker's lease | Nothing can then be in flight. Status probes cannot postpone it. |
| Full-bytes 308 reconciliation (R7, K14) | Its own persisted 15 min deadline, outside the push deadline, then G8 "complete bytes, uncommitted" with review | The server holds every byte and may still commit |
| Step 4 attempts | 3 for each revision and each listing, the second after 1 min and the third after 10 min more, each a job with its own 5 retries. Then the gap. | A missing or refused revision may only be unknown to the copy that answered, so one 404 is no proof of G2. |
| Grace before a pin | 60 s for a revision that was only listed | Drive may only be slow to show it as head. A pull then brings it and no pin is spent. |
| Watch retirement (R7) | 7 days after the later of the last payload-bearing request and the last status query. After ordinary sync catches up, one reconciliation traversal and capture of unresolved candidates. Digests are kept permanently. | Session lifetime (fact O), possibly extended by queries (A14) |

## D16, case table

Classes: **Unreachable** (excluded with a documented reason), **Provable** (decided by the rules) and **G7/G8** (reachable but unprovable, with the evidence the gap records) and **Record** (a non-blocking ledger and audit entry that still runs the step 4 inspection, with no gap, no push block and no pair hold). Every gap also records the link, target, operation, base, known IDs, time window, the times of the affected revisions and the supporting observations.

**Notices (owner decision 5).** Each push branch sends one conflict notice per recipient, listing every captured revision. A gap recorded with those captures appears as a line inside it, for example “Aulora couldn’t prove where this version falls in the file’s history”. A gap without a capture sends its own notice. Every gap keeps its own ledger and audit entry.

| # | Case | Class | Decision and recorded evidence |
| --- | --- | --- | --- |
| U1 | D16 interval or D17 pin for a Google Docs, Sheets or Slides file | Unreachable | D15 keeps Google-native files out of D16 pushes. Their revisions have no `keepForever`, MD5 or size and cannot be deleted (facts A and F). |
| U2 | Capture of an unpinned older revision | Unreachable | Only pinned revisions can be downloaded (fact D). Every capture follows a pin. |
| U3 | An unpin by anyone, including an external unpin and re-pin | Unreachable | A pin cannot be cleared (fact E). A pin ends only when the revision is deleted. |
| U4 | Auto-purge of the head or of a pinned revision | Unreachable | Fact C. Explicit deletion stays reachable (G2, case I16). |
| U5 | A non-final chunk creating a revision | Unreachable | Completion comes only with the entire upload, and 308 means continue (fact O). The existing M0f per-chunk inspection checks this live. |
| U6 | Two local observations with the same order | Unreachable | Ledger sequence numbers are unique by design. |
| U7 | Two Aulora workers sending new requests for one link at once | Unreachable except the disclosed pause residual (L5, I19) | Fenced sends (R0) and claims that outlive request deadlines (R8). A send after a scheduler pause is caught by R7 (L5). |
| K0 | Final chunk returns a non-2xx, including a 403 rate limit, or is interrupted | Provable route | Status query, then K3–K8 or K14. Never restart or resend (R4). |
| K1 | Final chunk returns 2xx satisfying R1 and R2 | Provable | Commit and U proven. Continue with step 4. |
| K2 | Final chunk returns 2xx with no body, a different `id`, a head known before the final chunk was recorded, or a different MD5 or size | G8 | "Session completed, U unidentified" (R3). Record the session URI, body, ledger state and queued digest. |
| K3 | Status query returns 2xx satisfying R1 and R2 | Provable | As K1, with source "status query". |
| K4 | Status query returns 2xx without a usable body | G8 | As K2. The body of a status reply is undocumented (A5). |
| K5 | 308 lacking some bytes, from the final chunk or a status query, and a fresh check reads the same P and m_P | Provable | Resume under R5. Record both pre-checks. Then apply K1–K4. |
| K6 | 308 lacking some bytes, and a fresh check reads another head or MD5 | Provable (not committed when queried) | Abandon the session and mark it outstanding (R7). Pull and reclassify. |
| K7 | Status query returns 404 | Provable or G8 | Reconciled with no gap only when the last durable 308 showed bytes missing, was obtained after the last payload-bearing request's deadline plus 30 s and after any previous worker's lease, and was followed by no recorded payload send (R6). Otherwise G8 "completion unknown", unless R1 proves completion. Record the session age, last `Range`, its timing and send records. |
| K8 | Status query gives a non-retryable 4xx, exhausts retries or stays unreadable. Rate limits, 5xx and transport failures are retried first (R6). | G8 | Record each attempt and response. No automatic restart. |
| K9 | The named H is missing from every post-commit traversal | G8 | "U identity ambiguous" (R2). Record H, the body and the traversals. |
| K10 | Two unseen revisions carry the queued MD5 and size | G8 | "U identity ambiguous" (R2, R18). Record both IDs. |
| K11 | U commits, its reply is lost, another writer uploads identical bytes as C, and the status reply names C | G8 if U is observed anywhere | Any positive observation of U, whether an R13 read, a listing or a `Change.file`, is enough (R2). Undetectable only when U is absent from every observation (I19). |
| K12 | H is listed in some complete traversals and missing from another, or no traversal completes | G8 | "U identity ambiguous" (R2). G8 takes precedence over I14. |
| K13 | An in-window read or drain sights H before or after the completion reply | Provable | Reconciled through R1–R2. No late-completion match (R7). |
| K14 | 308 whose `Range` covers every byte, in any phase | G8 after its bound | Never resumed. The push job ends, and the session stays `outstanding` under the full-bytes reconciliation job with its own 15 min deadline. The next push waits. A 2xx within the deadline is a late completion (L1, G8). At the deadline, G8 "complete bytes, uncommitted" with review. |
| L1 | During the watch, a session's MD5 and size match a new revision in any observation, excluding the current push's own U | G8 | "Suspected late completion" (R7). The last committed common pair stays unchanged. A durable inspection job runs from the stored session boundary to the revision, whatever the current pair is, and captures or gaps every unimported revision in between. The previous observed head is evidence only. |
| L2 | Another push is about to start while a session is `outstanding` | Provable or G8 | A reconciliation job sends fenced status queries. `inert` sessions get none.<br>• 2xx leads to L1.<br>• 404 follows K7.<br>• On 308, the push waits only while a request could be in flight. After that, a 308 lacking some bytes makes the session `inert` and the push proceeds.<br>• A full-bytes 308 is K14. |
| L3 | Abandoned session, then a late U, then C supersedes U with coalesced Changes, then a worker restart | G8 | The persisted watch matches U in a listing although the head is C. Then as L1. C is not imported until reconciliation. |
| L4 | A later observation matches an `inert` session during its watch, or a retired session's digest | G8 during the watch. Record after retirement. | During the watch: as L1. After retirement: an annotation, “possible late completion (retired session)”, on the revision and its import. The observed author is kept, unless R1–R2-grade session evidence attributes it. A durable inspection job runs, and normal capture rules apply. No push block and no pair hold. |
| L5 | A suspended worker wakes after its session became `inert` | Provable, with the disclosed residual | R0 refuses the send. If the send gets through after a scheduler pause, R7 catches the resulting revision as L4. |
| I1 | No candidates | Provable | No observed candidates. Receipt and pair at U. Omission of a window revision from S_a is covered by I19. |
| I2 | One window B, h_a = U, no in-window observation | G7 | "Baseline omission not excluded". Before U is proven, after P is not. Capture B off P. Record S_b, S_a and times. |
| I3 | Window B seen by an in-window head read between v_pc and v_c | Provable | Member by E2. Capture B off P with no gap. |
| I4 | Two members with no E2 order | G7 | "Order unproven". Siblings off P. Record times. |
| I5 | Two members ordered by in-window head reads | Provable | Chain in E2 order. No gap. |
| I6 | Member times tied, contradictory or client-set, for example B later than U while h_a = U | No effect | Recorded as observations (R17). The decision follows I2–I5. |
| I7 | `P → B → U → C` with C = h_a | G7 for B | Fixture (d). C is excluded by E2. B is captured off P with "ambiguous placement" unless E2 places it. C is imported off U. |
| I8 | X later than U by time but not excluded by E2 | G7 | "Ambiguous placement". Capture off P. Record times. |
| I9 | Baseline `[A, P]`, then a post listing `[A, X, P, U]` with X never seen | G7 | As I2. The same evidence fits an X omitted from S_b. |
| I10 | A ledger-known revision missing from S_b reappears in S_a | Provable | Already accounted for (R12). No capture and no gap. |
| I11 | Oldest entries purged after U | Provable | Record the purged IDs. They are not candidates. |
| I12 | P missing from S_a | G7 | "Missing boundary" (F7). Record the snapshot version and pages. |
| I13 | No stable S_b before the final chunk | Provable (no upload) | Pause visibly and keep the last committed pair, with no gap (R10). Restart from step 1 after a restart. |
| I14 | No stable S_a after proven completion | G7 | "Unstable listing" (R11). Keep verified captures and record each bracket pair. |
| I15 | A revision page token expires or a page fails | Provable after restart | Restart the traversal within budget, then I13 or I14. |
| I16 | A candidate seen in an earlier attempt or restart, or placed between P and U by E2, is missing on replay | G1 | Record the omission and attempt `revisions.get` (F1). Add G7 separately if placement is uncertain (R19). |
| I17 | A member disappears before its pin or download | G2 | Record the failed lookup (F2). |
| I18 | A known ID returns with a different MD5 or size | G7 | "ID contradiction" (R20). |
| I19 | A window revision that is never observed: deleted, purged or omitted from every traversal, or U absent from every observation while an identical C is listed, or a stale worker completing an `inert` session after a scheduler pause and the result never observed | Unobservable | No evidence exists. This is the disclosed residual risk, and no gap can be recorded. |
| I20 | A pin, download or verification fails for a member | G3–G6 | As in the plan (F3–F6). Pin headroom also leads to G5. |
| I21 | A listing shows X while the head reads around and after it still show P (Ex9) | Provable (no upload) | X is unexplained. No final chunk is sent, X is owed and a pull is queued (R12, R23). |
| I22 | X, displaced by U, is first seen after the commit, even after the watch retired | Record, then as I2–I8 | Owed by an item of its own (R12), then captured. Without E2 proof it hangs off the last push sent before X was first seen, with G7 "ambiguous placement". It blocks pushes only while it may be newer than the pair and is not captured. |
| C1 | A coalesced entry hides B | Provable | Placement never relies on missing Changes entries (R22). |
| C2 | An entry repeats with a lower `version` | Provable | Recorded without moving the head back (R23). |
| C3 | Same `version`, different head or MD5 | G7 if it overlaps an interval | Record both observations. Otherwise reread and pause. |
| C4 | `Change.time` disagrees with `version` order | Provable | Use `version` (R21). |
| C5 | A drain observation is newer than the direct pre-check read | Provable | Read again within budget. Pause if it does not settle. No push. |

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
| Changes | `Change.file` is the File resource, including the file-level `lastModifyingUser` (facts M and R). | It describes file state, not a revision. Nothing identifies a pin action. A file-level user cannot separate a pin from the grant holder's other actions on the file. |
| Drive Activity API | `activity.query` requires `drive.activity` or `drive.activity.readonly` (fact X). | D15 allows only `drive.file`. |
| Error on a redundant pin | None documented (facts G and V). | No signal. |
| `keepRevisionForever` on upload | Pins "the new head revision" created by that upload (fact N). | It applies only to Aulora's own U, never to a displaced B. Atomicity is undocumented. Aulora's own bytes need no Drive pin. |
| Workspace audit reports | Not part of Drive API v3. | Outside D15's single `drive.file` scope and unavailable for personal My Drive. |

**Conclusion, accepted by the council.** Drive cannot exclude a concurrent external pin on any path that pins an existing revision. Every live Aulora pin is therefore **permanently ineligible for deletion**. That covers the plain acknowledged case, not only lost acknowledgements.

### Permanent-ineligibility rule

1. **Attribution states.**
   - `external`: the flag was `true` at Aulora's first read, before any intent.
   - `unattributed`: Aulora sent a pin request and the flag was later `true`. The reason is `acked-unproven`, `lost-ack` or `error-then-true`.
   - `owned`: exists only in the synthetic adapter with injected proof. It cannot be reached on live grants.
2. **Persistence.** Keep the state across restarts, unlink, relink, disconnect and reconnect. Never promote it by retry or inference, as the plan already requires.
3. **Cleanup.** The D17 cleanup job's ownership check fails for every live pin, so the job never calls `revisions.delete` on live grants. The live provider adapter exposes no revision delete for D17 at all, which makes the rule structural.
4. **Capacity.** Every live Aulora pin occupies a slot and counts against storage for good (facts B and L). The owner accepted this on 21 December 2026.
5. **Headroom.** This applies only to a capture that needs a new pin.
   - **Reuse.** An already-pinned B needs no slot and is captured at any count, with no G5.
   - **Count.** Count `keepForever=true` revisions in an R9 snapshot. The count is a lower bound, because completeness cannot be proven (fact H).
   - **New pin.** Request a new pin only while the lower bound is below 180. At 180 or more, record G5 with reason `pin-headroom`, send no pin request and notify the editor.
   - **Concurrent Drive pin.** A Drive user can pin between Aulora's count and its pin request and push the count past 180. That is acceptable.
   - **Backstop.** Drive's 200 limit backs this up, but Drive documents no error for it (fact V). After any failed pin request, Aulora rereads. A lower bound of 200 or more means G5 with reason `pin-limit`. Otherwise it is G3, because the reread may also undercount.
   - **Residual risk.** Undercounting can leave Drive users fewer than 20 free slots. Nothing is ever evicted.
6. **Disclosure.** Before linking, disclose that each capture permanently keeps one old Drive version pinned, using one of the file's 200 pin slots and its Drive storage, and that Aulora keeps its own copy and never removes versions from Drive history.

### Affected paths

| Path | Pin source | Result |
| --- | --- | --- |
| D16 capture of a displaced B in an ordinary push | `revisions.update` | `unattributed` (`acked-unproven` or `lost-ack`), kept for good |
| Capture during a conflicted-copy upload | `revisions.update` on the copy | Same |
| Capture during resolution delivery | `revisions.update` | Same |
| Capture after a suspected late completion (L1) | `revisions.update` | Same |
| Pin request that fails, followed by a `true` flag | External or Aulora | `unattributed` (`error-then-true`) |
| Revision already pinned at first read | External | `external`, reused at any count and kept |
| Pull of the current head | None | Not affected. Pulls never pin. |
| Aulora's own upload U | None | Not affected. Aulora sends no `keepRevisionForever`. |

### Retention test

Run on live grants in M0f for both drive types, and on the synthetic adapter in M0d. Use dedicated test files, because live pins cannot be cleared (fact E).

| Test | Setup | Expected result |
| --- | --- | --- |
| RT1 · Uncontested acknowledged pin | Aulora captures B with no external actor. Resolve the branch, verify the bytes in the log, then move the head past B. Run cleanup, restart and run it again. | Aulora's provider trace contains zero `revisions.delete` calls and no `keepForever=false` requests. B stays listed with `keepForever=true`. Its state stays `unattributed/acked-unproven`. Headroom counts it. The audit records "ineligible: ownership unprovable". |
| RT2 · Lost acknowledgement | As in the existing fixture (f). | As RT1, with reason `lost-ack`. |
| RT3 · Acknowledged update loses the race to an external pin | As in the existing fixture (f). | As RT1. |
| RT4 · Pinned before intent | A second account pins B first. | `external`. No intent is written. Same retention. |
| RT5a · Headroom boundary | Prepare a lower bound of 179 pins, using harness pins on a disposable live file in M0f, and capture an unpinned B. Then capture an unpinned B′ at 180. | B: exactly one new pin, count 180. B′: G5 `pin-headroom`, no pin request, editor notified, gap recorded. Zero deletes. |
| RT5b · Concurrent Drive pin | At 179, a Drive user pins another revision between Aulora's count and its pin request. | Aulora's pin succeeds and the count reaches 181. No gap and no deletion. The next new-pin capture is G5 `pin-headroom`. |
| RT5c · Drive limit | Synthetic: Aulora counts 179, then the adapter refuses the pin with an undocumented error. The reread shows 200. | G5 `pin-limit`, editor notified, no eviction. |
| RT5d · Reuse at the limit | At 180 pins, B is already pinned by a second account. | B captured with no pin request and no G5. State `external`. |
| RT5e · Undercounted refusal | Synthetic: the listing omits pinned revisions. The pin is refused and the reread lower bound is 195. | G3, with both counts recorded. No eviction. |
| RT6 · Unlink and relink | Unlink after RT1, then relink. | Same pins, same states and the same count. |
| RT7 · Synthetic proof only | Inject `owned` together with the other three D17 conditions and non-head status. | Only that revision is deleted, and capacity refreshes once. This confirms ownership is the only remaining barrier. It never runs live. |

## Worked examples

All IDs, accounts and times are synthetic. Each `md5Checksum` is the MD5 of the ASCII string `synthetic-<name>`, and `size` is that string's length. For example, P has `a4f28cb384fa57b31fca9877973e200d` and U has `3e4cfcdef3ffc116bd02d28327061486`. `version` values are illustrative: Drive guarantees order, not increments.

| Drive type | File | Revision ID prefix | Extra request parameters | Extra response fields |
| --- | --- | --- | --- | --- |
| My Drive | `syn-md-file-1`, owned by `holder@example.test` | `md-` | None | None |
| Shared drive | `syn-sd-file-1` in drive `syn-sd-01`, holder has role `writer` | `sd-` | `supportsAllDrives=true` on files, changes and permissions calls. `getStartPageToken` takes `driveId=syn-sd-01` and `supportsAllDrives=true`. `changes.list` adds `driveId=syn-sd-01` and `includeItemsFromAllDrives=true`. Revisions calls add nothing (fact T). | `"driveId": "syn-sd-01"` |

Unless a step says otherwise, an example has the same responses and outcome on both drive types, with the `sd-` prefix and the additions above. On a shared drive, pins count against the organization's pooled storage. In My Drive they count against the owner's storage (facts L and U).

### Ex1 · Production capture (I2, I3, K1)

| Step | Call | Response | Ledger and decision |
| --- | --- | --- | --- |
| 1 | Head read | `{"headRevisionId":"md-r1001","md5Checksum":"a4f28cb384fa57b31fca9877973e200d","version":"40"}` | Start of the S_b bracket |
| 1 | `revisions.list` | `[{"id":"md-r0990","modifiedTime":"2026-12-21T08:00:00.000Z"},{"id":"md-r1001","modifiedTime":"2026-12-21T09:00:00.000Z"}]`, no `nextPageToken` | S_b = {r0990, r1001} |
| 1 | Head read | Same, `"version":"40"` | Stable snapshot (R9) |
| 2 | Drain and head read | No entry for the file. Head r1001, same MD5, `"version":"40"` | Pre-check passes. Final chunk sent 40 ms later, at seq 118. |
| — | The second account uploads B | Harness only | — |
| 3 | In-window head read | Head r1001, `"version":"40"` | No new head seen |
| 3 | Final-chunk response | `200 {"id":"syn-md-file-1","headRevisionId":"md-r1003","md5Checksum":"3e4cfcdef3ffc116bd02d28327061486","size":"11","version":"42"}` | Completion proven (R1), H = r1003, v_c = 42 |
| 4 | Snapshot | Head r1003 at version 42 before and after. Entries r0990, r1001, `{"id":"md-r1002","modifiedTime":"2026-12-21T10:00:01.250Z","md5Checksum":"fcf9e716bcad33983e79dfe0002f0e33","size":"11","lastModifyingUser":{"displayName":"Writer B"}}`, r1003 | R2: H listed, no other match, so U = r1003. h_a = U: r1002 precedes U. After P is unproven. |
| 5 | Pin, `revisions.get?alt=media`, commit | Update returns `{"id":"md-r1002","keepForever":true}`. Bytes have MD5 `fcf9…0e33` | Receipt and pair at r1003. Branch `op-118`: P → r1002. G7 "baseline omission not excluded", with times. Pin state `unattributed/acked-unproven`. One conflict notice for branch `op-118` each to the editor and Writer B, listing r1002, with the line “Aulora couldn’t prove where this version falls in the file’s history”. The G7 has its own ledger and audit entry. |
| Variant | The in-window read at step 3 returns head r1002 at `"version":"41"` | — | E2 places r1002 after P and before U. Same capture, **no gap** (I3). |

### Ex2 · Times are corroboration only (I4–I6)

Synthetic adapter. P = r1101 at `10:00:00.000Z`. S_b = {r1101}. h_a = U = r1104 at `10:00:02.000Z`. There are no in-window observations.

| Variant | Members in S_a \ S_b | Outcome |
| --- | --- | --- |
| a | r1102 at `10:00:01.500Z` (`synthetic-B1`, `651c…ee2a`) and r1103 at `10:00:01.700Z` (`synthetic-B2`, `bee6…5b42`) | Both captured as siblings off P. G7 "baseline omission not excluded" and "order unproven". Times recorded. |
| b | r1102 and r1103 both at `10:00:02.000Z`, the same as U | Same as a. The tie is recorded. |
| c | r1103 at `10:00:05.000Z`, later than U, because a client set the time (fact W) | Still captured off P, because h_a = U proves it precedes U. The time disagreement is recorded. |
| d | As a, with in-window head reads r1102 at v61 and r1103 at v62, and v_c = 63 | Chain P → r1102 → r1103 with no gap (I5) |

On a shared drive, the same responses also carry `driveId`.

### Ex3 · Later head (I7, I8, fixture d)

| Step | Response | Decision |
| --- | --- | --- |
| Pre-check | Head `md-r1201` (`a4f2…200d`), `"version":"50"`. S_b = {r1190, r1201}. | Pass |
| Completion | `200 {"id":"syn-md-file-1","headRevisionId":"md-r1203","md5Checksum":"3e4c…1486","size":"11","version":"52"}` | H = r1203, v_c = 52 |
| Snapshot | Head `md-r1204` (`b108…b078`) at `"version":"53"` both times. Entries r1190, r1201, r1202 at `11:00:01.100Z`, r1203, r1204 | R2 confirms U = r1203. r1204 = h_a, excluded by E2. r1202 is not excluded. |
| Outcome | — | Receipt and pair at r1203. r1202 captured off P with G7 "ambiguous placement" and its time. One ordinary import of r1204 off U. The pair moves to r1204. |
| Variant: r1205 at `11:00:02.000Z` instead of r1202 | — | Not excluded by E2, so captured off P with G7 "ambiguous placement" (I8). Its later time is recorded only. |

### Ex4 · Listings and snapshots (I9–I15)

The examples use the shared drive. My Drive differs only in the prefix and in the parameters listed above.

| Variant | Listings | Decision |
| --- | --- | --- |
| a | Page 2 of S_a fails with an expired token. Traversal restarts at page 1 with a stable bracket. | Restart without a gap (I15) |
| b | S_b = `[sd-r1300, sd-r1340]` (P = r1340). S_a = `[sd-r1300, sd-r1339, sd-r1340, sd-r1342]` (U = r1342, h_a = U). r1339 was never seen. | G7 "baseline omission not excluded" (I9). r1339 captured off P. The same evidence fits an omitted older revision. |
| c | r1335 was imported in an earlier sync, is missing from S_b and is listed in S_a | Accounted for. No capture and no gap (I10). Had it been seen and never imported, its owed item would still be open. |
| d | S_b brackets read versions 70/71, 71/72, 72/73, 73/74 and 74/75. The budget is exhausted before the final chunk. | Pause visibly. Pair kept, no gap, no upload completion. After a worker restart the push begins at step 1 (I13). |
| e | S_a brackets keep differing after proven completion | G7 "unstable listing" with each bracket pair. Verified captures kept (I14). The state survives a restart. |

### Ex5 · Commit reconciliation (K0–K14)

The final-chunk request fails. Aulora sends `PUT <session URI>` with `Content-Range: bytes */11`. On a shared drive the session URI comes from the `files.update` request that carried `supportsAllDrives=true`. The status query uses the URI as returned on both drive types.

| Variant | Final chunk and status reply | Decision |
| --- | --- | --- |
| a | Final chunk returns 403 `userRateLimitExceeded`. Status `200 {"id":"syn-md-file-1","headRevisionId":"md-r1403","md5Checksum":"3e4c…1486","size":"11","version":"62"}`, and S_a lists r1403 alone with that MD5. | K0 then K3: U = r1403. No restart was sent. |
| b | Connection reset. Status `200` with an empty body. | K4: G8 "session completed, U unidentified". Pair stays at `md-r1401`. Push blocked pending review. |
| c | Status `308` with no `Range`. Fresh check reads r1401 and `a4f2…200d`, the same P and m_P. | K5: both pre-checks recorded, window timing restarts, all 11 bytes resent on the same session, then K1. |
| d | `308`. Fresh check reads head `md-r1405` (`b108…b078`). | K6: session marked outstanding. Pull r1405. |
| e | `404`. The last durable 308 was `Range: bytes=0-4`, obtained 45 s after the last payload request's 10 s deadline, with no lease outstanding. R0 records no payload request since. | K7: reconciled with no gap |
| e′ | `404` after a lost final-chunk reply with no earlier 308, or after a `0-4` 308 obtained while the final chunk could still be in flight | K7: G8 "completion unknown" |
| f | Status `200` naming `md-r1404` with `3e4c…1486`. S_a lists r1403 and r1404, both unseen with that MD5. | K10/K11: G8 "U identity ambiguous". Both IDs recorded, no resend. |
| g | Status `200` naming `md-r1403`, but no traversal lists r1403 | K9: G8 "U identity ambiguous" |
| h | Final chunk returns `200` with `"id":"syn-md-file-9"` | K2: G8 |
| i | Response first: the reply names r1403, then an in-window read shows head r1403 with `3e4c…1486` | K13 then K1. The sighting is reconciled under R1, with no L1 match. |
| j | Read first: an in-window read shows head r1403 with `3e4c…1486`, then the reply names r1403 | K13 then K1. The same outcome as i. |
| k | Status query returns 429 twice, then `200` satisfying R1 | Retried within the shared budget (R6), then K3 |
| l | Complete traversal 1 lists r1403. Complete traversal 2 omits it. | K12: G8 "U identity ambiguous" |
| m | Final chunk returns `308` with `Range: bytes=0-10`, which covers all 11 bytes | K14: no resume. The push job ends, and the session stays `outstanding` with its own 15 min deadline. The next push waits. A 2xx within the deadline is a late completion (L1, G8). At the deadline, G8 with review. |

### Ex6 · Changes coalescing and repeats (C1–C5)

| Observation | Decision |
| --- | --- |
| Drain page: `{"fileId":"syn-md-file-1","time":"2026-12-21T12:00:05Z","file":{"headRevisionId":"md-r1503","version":"71"}}`. The harness also uploaded r1502, which never appears. | Head observation r1503 at v71. Missing r1502 proves nothing (C1). |
| Later poll: the same file with `{"headRevisionId":"md-r1502","version":"70"}` | Recorded. The head does not move back (C2). |
| Direct pre-check read returns `"version":"70"` after the drain saw 71 | Read again until the version is at least 71, otherwise pause (C5) |

The shared drive uses its own log. `getStartPageToken` takes `driveId=syn-sd-01` and `supportsAllDrives=true`. `changes.list` takes both plus `includeItemsFromAllDrives=true` (facts S and T). The decisions are the same.

### Ex7 · D17 attribution and retention

| Variant | Calls | State and outcome |
| --- | --- | --- |
| a | `revisions.get` returns `{"id":"md-r1602","keepForever":false}`. Intent persisted. `PATCH …/revisions/md-r1602` with `{"keepForever":true}` returns `200 {"id":"md-r1602","keepForever":true}`. | `unattributed/acked-unproven`. Capture proceeds. After resolution, cleanup fails the ownership check, so zero deletes and one slot stays occupied. |
| b | First read returns `{"keepForever":true}` | `external`. Reused, no intent, no deletion |
| c | Intent persisted, then the update response is lost. Reread returns `true`. | `unattributed/lost-ack`. Kept. |
| d | The snapshot shows 180 revisions with `keepForever=true` and B `md-r1603` unpinned | G5 `pin-headroom`. No `revisions.update`. Editor notified and gap recorded with the count. |
| e | The snapshot shows 180 pinned revisions, and B `md-r1604` is among them | Captured with no pin request and no G5 (RT5d) |
| f | The count is 179. The pin request returns an undocumented 403. The reread counts 195. | G3 with both counts (RT5e) |

On a shared drive the revision calls are identical and carry no `supportsAllDrives` (fact T). Revision access needs `writer` or above (fact M), and storage counts against the organization's pool (fact U).

### Ex8 · Late completion and inert sessions (L1–L5)

The last committed common pair before the push is P = `md-r1701`.

| Step | Observation | Decision |
| --- | --- | --- |
| 1 | Final chunk of session `S-77` (`3e4c…1486`, size 11) returns `308` with `Range: bytes=0-4`. The fresh check reads `md-r1705`. | K6: `S-77` becomes `outstanding`, with the previous observed head r1705 and the `Range` stored. A pull of r1705 is queued. The digest is permanent. |
| 2 | Worker restarts. The new worker loads `S-77` from the journal. | Watch continues. Only fenced status queries are allowed (R0, R8). |
| 3 | Drain shows only `{"headRevisionId":"md-r1707","version":"90"}`. Coalescing hides r1706. | No match yet |
| 4 | Ordinary pull snapshot lists `md-r1706` with `3e4c…1486`, size 11, and head r1707. r1705 is B, a second account's edit. | L3: G8 "suspected late completion". The pair stays at r1701. A durable job inspects r1701–r1706 and captures r1705 off r1701, because it was never imported. r1707 is not imported until reconciliation. |
| 5 | Variant without step 4. The editor starts another push 10 s after the restart. The previous worker's lease runs 60 s longer. | L2: the push waits. |
| 6 | After the lease expires, a fenced status query returns `308` with `Range: bytes=0-4` | Bytes are missing, so `S-77` becomes `inert` and gets no more queries. The push proceeds without review. |
| 6′ | Variant: the 308 carries `Range: bytes=0-10`, which covers every byte | K14: no resume. `S-77` stays `outstanding` with its own 15 min deadline, and the push waits. At the deadline, G8 with review. |
| 6″ | Variant: in step 1 the push's R4 status query, 45 s after the final chunk's deadline and with no other lease outstanding, returned `308` with `Range: bytes=0-4`. The fresh check failed, so `S-77` stayed `outstanding` (K6). A later pre-push fenced status query returns 404. | That earlier 308 passed the inert timing test, and R0 records no payload request after it, so `S-77` is reconciled with no gap. Had that 308 come while the final chunk could still be in flight, or had a send been recorded, it would be G8 "completion unknown". |
| 7 | The suspended previous worker wakes and tries to send the last bytes | L5: R0 rereads the row, sees `inert` and a stale generation, and refuses |
| 7′ | Variant: the send gets through after a scheduler pause. Two days later a listing shows a new revision with `3e4c…1486`, size 11. | L4: G8 "suspected late completion" during the watch, with the inspection job |
| 8 | Variant: `P → B → late U → C`, then Aulora is down for nine days. | After the restart, ordinary sync catches up first. The retirement traversal then lists B and U (`3e4c…1486`). The watch has not retired, so the match is G8. The inspection job captures B under the normal rules. B is owed by name since the first listing that showed it, and stays so after the watch retires until it is captured or has a durable gap. |
| 9 | Variant: the retirement traversal misses U. A month later an ordinary pull lists U, unseen in the ledger. | L4: retired digest. Annotate U, and any import of it, with “possible late completion (retired session)”. The observed author is kept, and a durable inspection job runs. Competing revisions go through the normal capture rules. Pushes continue and the pair is not held. |

### Ex9 · A listing ahead of the head (I21, I22)

P = `md-r1801` at version 100, modified at 09:00:00. Before the correction, R12 called r1802 “observed before the pre-check, so older”, and U went over it with no record.

| Step | Call | Response | Ledger and decision |
| --- | --- | --- | --- |
| 1 | Head read | r1801, `"version":"100"` | Start of the S_b bracket |
| — | The second account saves r1802 | Harness only. The file is at version 102. | — |
| 1 | `revisions.list` | `[r1801 09:00:00, {"id":"md-r1802","modifiedTime":"2026-12-24T10:00:01.250Z","md5Checksum":"fcf9e716bcad33983e79dfe0002f0e33"}]` | r1802 is unexplained: no `version`, not imported, not there at linking. The page's transaction opens an owed item for it. |
| 1 | Head read | r1801, `"version":"100"`, from a stale copy | The bracket holds. The push stops all the same: nothing accounts for r1802. No final chunk. A pull is queued. |
| 2 | Pull: head read | r1801, `"version":"100"`, stale again | r1802 is left behind. Its time is after the pair's, so pushes are blocked, visibly. The pull reads again within its attempts. |
| 3 | Next pull: head read | r1802, `"version":"102"` | Imported. The item closes and the block is lifted. |
| Variant a | Step 3 reads r1801 at `"version":"101"`, from a rename just before the edit | — | Higher than any version known, and still stale. The block stays until r1802 or something later is imported. |
| Variant b | The listing gives r1802 the time 08:59:00 | — | The pull leaves r1802 owed and blocks nothing. The next push sends. |
| Variant c | The listing omits r1802 and every read is stale until U commits. It is first listed ten days later, after the watch retired. | — | I22: owed by name from that listing on, then captured off r1801's Aulora revision with G7 "ambiguous placement". |
| Variant d | As a, and every read stays stale | — | After the pull's grace r1802 is pinned and captured. The block ends, because its bytes are safe. |

## Expected fixture results

**Synthetic** means the M0d deterministic adapter. **Live** means M0f on real grants. Each fixture runs on both drive types.

| Fixture | Where | Pass expectation | Status |
| --- | --- | --- | --- |
| Sync 1 · Ordinary sync | Synthetic and live | As in the plan. No pin writes. | Existing |
| M0f shared-drive traces | Live | A10 assertion: every shared-drive `revisions.list`, `get` and `update` call records its method, bound file ID and live outcome, carries no `supportsAllDrives`, and succeeds for the authorized file | Existing, A10 named |
| (a) Production capture | Synthetic and live | 10/10 exact captures. Each records G7 "baseline omission not excluded" unless an in-window read gives E2 proof (I2, I3). Each mapped recipient gets exactly one conflict notice per push branch, listing every captured revision and every gap line. Report separately any race where the head moved before S_a (I7). | Existing, expectation stated |
| (b) F1–F8 | Synthetic, plus the live injection already planned | 8/8. F1 maps to I16 and scores on its G1 record, with any G7 separate. F2 maps to I17, F3–F6 to I20, F7 to I12, and F8 to K4 or K7. F5 fills 180 slots and expects `pin-headroom`. | Existing, F5 amended |
| (c) Independent history | Live | Unchanged | Existing |
| (d) Later head | Synthetic and live | I7: receipt and pair at U. B off P with G7 "ambiguous placement" unless E2 places B. C is excluded as h_a and imported off U. | Settled graph. G7 per council decision 1. |
| (e) Consecutive pushes | Synthetic and live | B₂ off B₁ only where E2 proves the order. Otherwise B₁ and B₂ are siblings off P₁ with G7. B₃ is separate, off P₂. | Amended per council decision 1 |
| (f) D17 | Synthetic and live | Existing checks plus RT1–RT7, including RT5a–RT5e. Verify the permanent-pin disclosure. Live: zero Aulora `revisions.delete` or unpin calls in any run. | Amended |
| (g) Delivery | Synthetic and live | As in the plan. Exactly one notice per push branch per recipient, listing every capture and gap line, even after replay. | Existing, expectation stated |
| 3 · Pre-push divergence and 4 · Access | Synthetic and live | Unchanged. Copy uploads apply R1–R24 against the copy head. | Existing |
| (h) Times | Synthetic | Ex2 a–d. Times never change a decision. A client-set later time on B (fact W) still gives a capture off P. | **New** |
| (i) Listings and snapshots | Synthetic | Ex4 a–e. A candidate seen in one attempt and missing after a restart gives G1 and direct retrieval (I16). Includes an omission with an unchanged first entry (I9) and a revision that reappears (I10). The baseline (I13) and recovery (I14) instability cases each run across a restart. A conflicting duplicate gives G7 (I18). | **New** |
| (j) Commit reconciliation | Synthetic for K0–K14, live for K0, K1, K3 and K5 | Ex5 a–m. Includes U withheld from the listing (K9), both IDs returned (K10), response-first and read-first orderings (K13), rate-limited status queries (R6), inconsistent complete traversals (K12), the qualifying and non-qualifying 404s (K7) and a full-bytes 308 with a late 2xx (K14). No restart or automatic resend after K0, K2, K4 or K6–K14. Both pre-checks are recorded on a resume. | **New** (F8 is one instance) |
| (k) Changes | Synthetic | Ex6 and C3 | **New** |
| (l) Identical content | Synthetic | An unseen revision with the queued MD5 and size gives G8, never G7 (R18) | **New** |
| (m) Undocumented behaviour | Live, measurement only | Measure on both drive types:<br>• whether a 2xx status reply carries a body (A5);<br>• whether a completion body names a later head (A4);<br>• whether a pin changes revision `modifiedTime` or file `version` (A7);<br>• whether a resume after 308 creates exactly one revision (A6);<br>• the revision `modifiedTime` after uploads with an explicit past and an explicit future file `modifiedTime` (fact W);<br>• the rate of `version` change on an active shared-drive file, to tune the budgets;<br>• how often in-window reads catch a competing head.<br>Also measure whether a resume PUT without an `Authorization` header succeeds (A15), and whether any session marked `inert` later completes within its seven days.<br>Results inform the council. They neither pass nor fail M0f, and no rule changes without a new review. | **New** |
| (n) Late completion | Synthetic | Ex8 steps 1–9:<br>• Session states follow R0. Payload is sent only on `active` sessions, and `inert` sessions get no queries.<br>• A late U behind C gives G8 with the last committed pair unchanged and a durable inspection job (L3).<br>• The push waits only while a request could be in flight, then the session becomes `inert` and the push proceeds (L2).<br>• A 404 reconciles the session only after a 308 lacking bytes that passed the inert timing test, with no recorded send since. Otherwise G8.<br>• With r1705 = B, r1706 = late U and r1707 = C, the inspection starts at the stored boundary r1701 and captures B (Ex8 step 4).<br>• Opus's case: S1 becomes `inert`, S2 succeeds, then B, then a stale U1 displaces B, then C. After downtime a pull imports C, and retirement follows. B is owed by name and captured off S1's stored boundary with G7, and U1 is G8.<br>• An observed but unimported revision is owed by name, before and after retirement, and captured off the boundary. If pin headroom or the limit prevents that, it gets a durable G5.<br>• The session boundary survives retirement, and Ex8 step 9's inspection runs from it.<br>• The watch continues after reconciliation until retirement.<br>• A retired-digest match keeps the observed author.<br>• A full-bytes 308 is never resumed, waits out its own deadline, then gives G8 (K14).<br>• A suspended worker is refused by the fence. If its send gets through, R7 gives G8 (L5).<br>• Astra's `P → B → late U → C` with downtime: catch-up first, then the retirement traversal gives G8, and B is owed by name before the watch retires.<br>• A retired-digest match is a record attached to the revision, with a durable inspection and no block.<br>• The push's own U, including after a resume, never matches. | **New** |
| (o) Accounting | Synthetic | Ex9 and its variants, with one worker and with two. The Changes log lags, several head reads in a row are stale, and listings run ahead of the head or omit a revision, even past the watch. No displaced revision that any reply showed is without a record that names it. | **New**, 24 December 2026 |

The plan's 8/8 gap requirement is unchanged. Fixtures (h)–(o) add gap instances, not gap reasons.

## Council decisions, 21 December 2026

The council is Astra 6.3 high, Opus 5.5 high and DeepSeek v4.1 flash.

- **Round 1** reviewed `547ad9ec..bd0ab7f5` and asked for revisions. Decisions 1–3 below come from it.
- **Round 2** reviewed `bd0ab7f5..eb6d738a`, and all three said no. Most round 1 findings closed: Opus 13 of 14, DeepSeek 14 of 14 with a caveat on finding 5, Astra 12 of 14.
- **Round 3** reviewed `eb6d738a..df90303a`. Opus would accept once the R0/R7 contradiction was fixed. Astra and DeepSeek said no. Every remaining blocker was a rule contradiction, and all other round 2 findings closed.
- **Final checks** reviewed `df90303a..61fabfd6` and `61fabfd6..5dd5251d`, then confirmed owner decision 11 through `c93f7335`. They led to owner decisions 10 and 11.
- **Stall rule.** The second round ended without acceptance, so the [stall rule](architecture.md#m0-work-packages) required an owner escalation. Owner decisions 7–11 are that escalation. The owner authorised the later rounds.
- **Accepted · 21 December 2026.** The council accepted the complete D16/D17 plan unanimously at `c93f7335`, after rounds 1–3 and the final checks:
  - Astra 6.3 high: yes.
  - Opus 5.5 high: yes, with one non-blocking item, the Candidate cross-reference, since added.
  - DeepSeek v4.1 flash: yes. Its four earlier non-blocking items were confirmed resolved.

  The gate is closed.

Decisions from round 1:

1. **A1 rejected as proof, 2–1.** Astra and Opus voted no. DeepSeek voted yes with scope limits. Revision `modifiedTime` is corroborating evidence only. It never proves interval membership or creation order, and it never excludes a candidate (R14, R15, R17).
2. **Resume after 308 accepted, 3–0**, on Opus's conditions:
   - the fresh check reads the same P and m_P;
   - the window bound and timing restart, and both pre-checks are recorded;
   - the R7 watch stays active (R5).
3. **D17 accepted, 3–0.** Live pins are permanently ineligible for deletion.

### Review history

Each round's re-check list is retired now that review is complete. Across rounds 1–3 and the final checks, the council verified:
- the G7 consequence of omission-anywhere listings;
- the in-window reads and provisional budgets;
- fenced sends and `inert` sessions;
- permanent digests and watch retirement;
- the session states, the 404 rule and K14;
- the last committed pair under G8;
- the stored session boundary with conservative capture at retirement;
- the residuals disclosed with I19.

## Owner decisions, 21 December 2026

1. **Permanent pins accepted.** A capture permanently uses one pin slot and its storage. With no slot available, capture fails as G5, the editor is notified and the gap is recorded.
2. **D17 wording amended.** The deletion rule applies only to synthetic fixtures with proven ownership. Live grants cannot prove pin ownership, so Aulora never deletes or unpins Drive revisions on live grants. The link-time disclosure now says each capture permanently keeps one old Drive version pinned, using one of the file's 200 pin slots and its Drive storage, and that Aulora keeps its own copy and never removes versions from Drive history.
3. **Pin headroom.** A new pin is requested only while the pinned count from an R9 snapshot, a lower bound, is below 180. Reusing an already pinned revision needs no slot. Drive's 200-limit refusal is the backstop: G5 `pin-limit`, or G3 if the reread also undercounts. Drive users may end up with fewer than 20 free slots. Failing closed was rejected, because completeness can never be proven and captures would never run. Rule 5 of the ineligibility rule, RT5a–RT5e and Ex7 d–f cover this.
4. **Shared-drive Changes parameters.** `changes.getStartPageToken` takes `driveId` and `supportsAllDrives=true`. `changes.list` takes `driveId`, `supportsAllDrives=true` and `includeItemsFromAllDrives=true`. See [corrections to the plan](#corrections-to-the-plan).
5. **One notice per push branch.** Each push branch sends one conflict notice per recipient, listing every captured revision, with each gap as a line inside it, such as “Aulora couldn’t prove where this version falls in the file’s history”. A gap without a capture sends its own notice. Every gap keeps its own ledger and audit entry.
6. **No open-ended push block.** A session that still answers 308 lacking some bytes once no request can be in flight is `inert` (R7, L2). Pushes continue, and the watch keeps running for its seven days. A full-bytes 308 follows K14 under decisions 8 and 9.

7. **Fenced sends and durable digests.**
   - **A.** Every chunk and status request is fenced by generation, session state and remaining lease (R0). The adapter refuses stale generations. Deadlines close the connection. Aulora never resumes an `inert` session, and `inert` requires a 308 lacking some bytes. The scheduler-pause residual is the one accepted for the M0b delivery lease and is disclosed with I19 and at link time.
   - **B.** Session digests are permanent. The watch retires seven days after the later of the last payload-bearing request and the last status query, after one reconciliation traversal. A later unseen match on a retired digest was G8. Owner decision 8 makes it a non-blocking record.

8. **Retired digests and full-bytes sessions.**
   - During a session's active R7 watch, a digest match is G8 and blocks as before. After retirement, a match is a non-blocking record, “possible late completion (retired session)”. It still runs the step 4 inspection and the normal capture rules, but it neither blocks pushes nor holds the pair. Digests stay in the ledger permanently.
   - A full-bytes 308 that is still unresolved after 15 minutes stays G8 with review. The block is bounded to this one rare anomaly.

9. **Session states and reconciliation.** This decision, with decisions 7 and 8, is the owner escalation under the plan's stall rule. The owner authorised council rounds 3 and 4.
   - Sessions are `active`, `outstanding`, `inert` or `reconciled` (R0). Payload goes only to `active` sessions. `outstanding` sessions get fenced status queries. `inert` sessions get none. R0 records each send's start under the fence.
   - A 404 reconciles a session with no gap only after a 308 lacking bytes with no recorded send since. Otherwise it is G8 unless R1 proves completion (R6).
   - A full-bytes 308 is never resumed. It gets its own 15-minute reconciliation deadline, the next push waits, and then it is G8 with review (K14).
   - G8 keeps the last committed common pair. The inspection boundary is stored separately (R7).
   - Retirement runs after ordinary sync catches up and captures unresolved candidates first. A retired-digest match starts a durable inspection job and is recorded on the revision (R7).
   - Lease renewal is fenced. The final chunk is at most 64 MiB. Post-commit reconciliation reserves 2 retries. Each reconciliation job has its own 5 retries.
   - Any positive observation of U conflicting with H is enough for G8. The K11 residual needs U to be absent from every observation.

10. **Watch, 404 timing, inspection boundary and attribution.**
   - The R7 watch lasts until retirement, whatever reconciles the session. `reconciled` sessions are watched passively, and the R0 transition list is complete.
   - A no-gap 404 needs a qualifying 308: bytes missing, obtained after the inert timing test, and no payload sent since.
   - Step 4 inspection for a G8 or late-completion match starts at the last committed common pair. Every unimported revision in range is captured or gapped before reconciliation or retirement.
   - A retired-digest match keeps the observed author and adds a non-blocking annotation. Only R1–R2-grade session evidence attributes the revision to Aulora's stale session.

11. **Stored session boundary.** When a session leaves `active`, R7 stores the last committed common pair as the session boundary. R7 inspections and retirement step 3 run from that boundary, whatever the current pair is. At retirement every unseen or unimported revision is captured off the boundary with G7, unless the ledger proves it older or already handled. Pin headroom or the limit turns a capture into a durable G5. The boundary is kept permanently with the digest. *Corrected 24 December 2026: no observation counts as older for being recorded earlier. R12 says what does.*

## Correction, 24 December 2026

**What was wrong.** R12 excluded as older any revision “observed at or before” the final pre-check, or at or before the observation that confirmed a stored boundary, because it “existed while the boundary was head”. That inference needs the pre-check's answer to be current. It need not be: Drive documents no freshness for `files.get`, R23 itself allows for a lagging replica, and a listing carries no `version` that would show the lag. A listing can therefore show an edit that every head read before the send still misses. The edit was then called older, and U displaced it with no gap and nothing owed. One worker is enough. The same rule left unrecorded a displaced revision that Drive first listed after the watch retired.

**What replaces it.** One invariant instead of cutoffs: every revision ever seen is accounted for, or recorded as owed (R12). Record order is used only where it proves something: what was seen before a chunk left is not what that chunk made (R1, R2).

| Rule | Change |
| --- | --- |
| R1, R2, R3 | “Known before” means known when the final chunk was recorded. All three are judged under the link's lock as the pair moves. A complete traversal is evidence from its last page on. |
| R7, owner decision 11 | Retirement has no cutoff. What it finds is owed like anything else, and stays owed after the watch. |
| R10, R23 | A stable bracket or a passing pre-check proves nothing about a revision that a listing showed. The push also needs every revision accounted for. |
| R12 | Rewritten. |
| Push deadline | States that the time before the final pre-check is bounded too. |
| I10, I21, I22, K2, Ex4 c, Ex8 step 8, Ex9, fixtures (n) and (o) | Follow from these. |

R14 to R18, the council's decisions and every other rule stand. Time still never excludes or orders a candidate. Rule 3 of R12 uses it once, at linking.

**What it costs.** A push that meets an unexplained revision waits for one pull. A link stays blocked, visibly, while Drive lists a revision whose time is not before the pair's. That ends when the revision is imported, or a later one is. If neither comes, it ends with the capture that step 4 owes.

**What remains.** A displaced revision that no reply ever names (I19), and an edit made during linking whose client gave it an old time, while every head read is stale (R12).

## Extension, 28 December 2026

R12 left open what ends an owed item once step 4 exists. Building step 4 settled it:

| Rule | Addition |
| --- | --- |
| R12 | A fifth way to be accounted for: captured. A durable G2–G6 closes the item, except that G3–G6 leave the block while the revision may be newer than the pair. |
| R7, L1 | One G8 for each push under review. A second match, such as the listing that follows a late 2xx, is noted on the revision and starts the inspection, without a second G8 for the same doubt. |
| R0, R7 | After a person has reviewed every G8 of a push, the first revision that matches its session is a record, as after retirement (L4): the review was about that very write. It still runs the inspection from the stored boundary. A second matching revision is G8 again, because a session makes one revision (A6). |
| R12, D17 | A link that has never sent a final chunk pins nothing, unless the revision may be newer than the pair and so holds up the first push. No write of Aulora's can have displaced it, and it stays owed by name. This is exact: the send is noted under the link's lock before the chunk leaves. An open divergence counts as a write to come, because the resolution is delivered over whatever Drive has and may take longer than Drive's 30 days. So everything owed is captured then too. |
| D16, D17 rule 6 | The disclosure before linking also says that somebody who loses the original can go on seeing the conflicted copy for up to 90 minutes: 60 to learn of it, 30 to act. It takes longer if Drive does not answer or refuses, or no worker runs. Nothing is added to the copy in between once Aulora knows. An end set on the original beforehand has no such window. |
| R14, R16 | A revision seen as head only below the pair is owed because a push of ours may have displaced it at an unproven version. It hangs off that push's base, with G7 "ambiguous placement". |
| I17 | G2 needs three "not found" answers over at least 11 minutes, with the file in reach each time. |
| D17 rule 5 | **The last 60 places** (lead decision, 28 December 2026). From a lower bound of 120 on, a new pin is requested only for a revision that a write of Aulora's may have displaced or that holds up pushes: a candidate of a push, one that may be newer than the pair, any while an open divergence waits, and one whose `modifiedTime` lies within two minutes of a push that may have written, or can't be read. The time only ever adds a revision. Any other gets G5 with reason `pin-reserve` and no pin request. It stays in Drive's history as without Aulora. The grant holder is told once for each link, not for each gap. Nothing is deleted or unpinned. |
| I20 | G3 covers an unreadable pin state. G4 covers a file too large for the log, and G6 bytes that the log refuses. |

**One accepted inference.** "Before U" in R14 rests on the head read that closes a bracket. If that read is stale, U may already be displaced. It decides only which G7 a capture carries, never whether the revision is captured.

**What it costs.** Any revision that only a listing ever showed is pinned, even if the next save of the same Drive user displaced it and no write of Aulora's did. Nothing Drive returns tells the two apart. [The sync README](../../rust/files/sync/README.md#what-a-busy-file-costs-in-pins) has the measured number, and rule 5 above keeps the last 60 places from it.

## Corrections to the plan

| Plan text | Correction | Source |
| --- | --- | --- |
| [D16 step 3](architecture.md#d16-local-only-push) requested `id,headRevisionId,md5Checksum,size` | Add `version` (R1) | [File resource][file] |
| [D16 step 4](architecture.md#d16-local-only-push) checked chronology against observed heads and revision times | Take chronology from E2 head and `version` observations. Revision times are corroboration only. | Council decision 1, [File resource][file] |
| [Discovery](architecture.md#two-way-drive-sync) named `driveId` and `supportsAllDrives=true` for shared-drive Changes calls | `changes.list` adds `includeItemsFromAllDrives=true`, the documented shared-drive mode. `getStartPageToken` does not accept that parameter and keeps `driveId` and `supportsAllDrives=true`. The M0f trace asserts both. | [Shared drive support][sd], [getStartPageToken][gspt] |

## Assumptions and unknowns

| # | Unknown or assumption | Where the documentation is silent | How the rules avoid depending on it |
| --- | --- | --- | --- |
| A1 | Revision `modifiedTime` reflects creation order | Fact I gives the format only, and fact W makes the file time client-settable | Rejected as proof by the council. Times are corroboration only (R17). |
| A2 | A content upload creates a new head revision, and the head changes only through a new upload or a deletion | Fact N implies the first half. Head behaviour after a deletion is undocumented. | A revision deleted before S_a is unobservable (I19). A head that returns to an older ID shows up as a contradiction (R23). |
| A3 | Revision IDs are never reused within a file | Not stated | Reuse is detected by MD5 and size (R20) |
| A4 | The completion body reflects the state at commit | Not stated | R2 confirms identity against the listings. Ambiguity records G8. Measured in (m). |
| A5 | A 200 or 201 status reply carries the File body | Fact O states completion only | A missing body records G8 (K4). Measured in (m). |
| A6 | An in-flight request cannot complete a session after a 308 or a lost reply, and resuming creates at most one revision | Not stated | Outstanding sessions are persisted and watched (R7). Measured in (m). |
| A7 | A pin does not change revision `modifiedTime` or file `version` | Not stated | First-observed time is recorded (R17). Version is used only for equality and order. |
| A8 | Revision list order and completeness | Fact H. Omissions can be anywhere and order is unstated. | Absence is never evidence (E1). Only E2 places candidates (R14). |
| A9 | Whether `Change.file` shows the state at the change or the current state | Fact R | Treated as an observation at fetch time, ordered by `version` (R21) |
| A10 | Revision methods on shared drives work without `supportsAllDrives` | Fact T. The parameter is absent. | Requires live verification by the M0f shared-drive trace assertion |
| A11 | The error returned at the 200-pin limit | Fact V | A failed pin is classified by rereading: G5 `pin-limit` at a lower bound of 200 or more, otherwise G3 |
| A12 | Whether the head revision can be deleted while older revisions remain | Fact F names only the last remaining revision | Aulora never deletes the head and, under this proposal, nothing live at all |
| A13 | How much `version` grows per change | Fact K states monotonic growth only | Only equality and order are used |
| A14 | Whether a status query extends session expiry | Fact O states inactivity expiry only | Aulora assumes it may, so "last use" includes status queries. Retirement is measured from the later of the last payload request and the last query, and digests stay permanent (R7). |
| A15 | Only a holder of the session URI can continue an upload | Fact O says to save the URI to upload and to query status. Its examples send `Authorization` only on the initiating request. It does not call the URI a credential. | Aulora never discloses the URI. Fixture (m) measures resume without `Authorization` and any late completion of `inert` sessions. A late match is G8 during the watch and a non-blocking record after retirement (L4). |

## Sources

All pages were read on 21 December 2026.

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
- `act` · [Drive Activity API activity.query](https://developers.google.com/workspace/drive/activity/v2/reference/rest/v2/activity/query)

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
[act]: https://developers.google.com/workspace/drive/activity/v2/reference/rest/v2/activity/query
