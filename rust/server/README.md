# Private Design stream · M0b

Use only synthetic messages on an isolated test network. Keep per-run
bearer tokens, the database,
outbox, generated TLS key, raw logs and profiling data outside Git. The
installation, sessions and messages are disposable. There is no production
login, OIDC, second factor, message encryption or encrypted device store here.

Run commands from `rust/` with the [desktop prerequisites](../README.md),
Postgres 17.11, Python 3.12 in a virtual environment, OpenSSL and psql.
For Linux diagnostics install Xvfb, xauth, dbus-daemon and mesa-vulkan-drivers.

```sh
python -m pip install -r m0b/requirements.txt
python -B m0b/fixture.py
python -B -m unittest discover -s m0b
cargo build --workspace --all-targets --locked
createdb aulora_recovery
DATABASE_URL=postgres:///aulora_recovery python -B m0b/recovery.py
createdb aulora_m0b
export DATABASE_URL=postgres:///aulora_m0b
M0B_TEST_DATABASE_URL="$DATABASE_URL" cargo test --locked -p aulora-server
python -B m0b/run.py --diagnostic --sender mira
python -B m0b/provenance.py --verify --strict --local-capture mira
```

Use a new database name and URL for every run. Stop older server processes before
applying migration 0002, which retires their outstanding writes. Migration
0003 changes the session foreign key and installs a drain trigger. Migration
0004 skips the drain when `NEW.expires >= OLD.expires AND NEW.expires > now()`.
This includes extending an already-expired session into the future. No
existing lease loses time, and earlier writes remain capped by the original
expiry. Run session changes at PostgreSQL’s default READ COMMITTED isolation.
The recovery test quits a client offline, starts another with its outbox,
checks the single committed operation, then disconnects, revokes the session
and verifies denial and purge. Use `--sender theo` to reverse the diagnostic.
Use a clean, full Git checkout. Diagnostics run the locked Cargo build and
hash its reported executables before launch and again after capture. The
provenance check verifies both directions against the recorded Cargo build
manifest, build ancestor and evidence digests. On the capture host, run
`python -B m0b/provenance.py --verify` to hash both executables against
the committed digests. Missing binaries trigger a locked build unless
`--strict` is set, which fails immediately. Debug binaries depend on build
paths. On other hosts, including CI, `--local-capture mira` checks both
archives and compares the executable hashes to the fresh local capture at
HEAD. The latest local attempt must be complete. Its warnings and extra
retries remain visible and need separate review for retention. This check
does not establish binary identity with the capture host. Strict verification
requires full history even with a local capture.

The test uses a random schema
and removes it on success. The harness refuses a database containing messages.
It starts axum on loopback port 38124, generates a temporary certificate for
127.0.0.1, and runs the TLS proxy on port 38443. It starts two real desktops
on separate 1440 × 1800 Xvfb screens. For existing dedicated Xvfb servers set
`M0B_DISPLAYS=:121,:122`. The observer stays connected throughout. Linux CI
runs the same test against a Postgres container. After measurement a fresh
WSS connection resumes at 999 and validates delivery of row 1,000. The
harness temporarily removes Theo's grant to check live revocation and
replay denial, then restores it in the disposable database.

### Receiver CPU contention

Every 500 ms the Linux sampler reads cumulative runnable wait from field
two of `/proc/<pid>/task/<tid>/schedstat` for every receiver thread and,
in diagnostics, every thread of the dedicated Xvfb identified by the display
lock. Rows contain monotonic time, receiver and Xvfb lists of
`tid:start_ticks:wait_ns`, one-minute load and logical CPU count. Native
Linux uses `-` for Xvfb. Windows and macOS log unavailability explicitly.

Use a kernel with scheduler statistics enabled. Capture through the sample
after the last display. Missing coverage fails reduction, a gap over one
second indicates a starved sampler, and zero total wait across the active
window fails strict verification. Field 22 of each task’s `stat` brackets
the counter read. A new TID or changed start time contributes its full
lifetime wait. The shorter period reduces exposure to exits, but misses
wait after the final observation, workers born and gone between samples
and potentially reuse within one clock tick. Reads are sequential.

The screening budget uses a 60 Hz frame period (16.67 ms) as a unit.
Over the nominal 500 ms sample, one thread runnable but unscheduled
for one frame period warns (1/30 of elapsed time) and two periods flag
contention (2/30). Scale both to actual elapsed time. These are sensitivity
budgets, not measured latency breakpoints. Parallel waits across workers
can overlap, so the aggregate remains descriptive and has no cutoff.
No sampled thread is assumed to be on the critical path.

Local diagnostics, including CI executable checks, record both severities.
Strict verification of the committed pair and reference reduction reject
contention. Same-checkout GPUI tests and captures use a 180-second lock.

### Trial registration and backend traces

Run at least three trials in each direction on the final build, continuing
until each has a complete capture with working instrumentation and no
warnings or flags. Identical retries beyond the workload's 1,100 attempts
count toward completion and p95 but flag the run for exclusion.
Retain the **first** such capture regardless of latency.
Count every failed or interrupted attempt. Report completion counts and
every completed p95 in attempt order. The harness creates a numbered
directory under `target/m0b/<commit>/<sender>` before each build and prints
the running selection. Keep sanitized CSV files from failures. Never copy
raw stderr, database logs, profiles or tokens into the archive.

For the registered best-case, quiet-host diagnostics add `--quiet-host`.
Use Linux with user and mount namespaces, overlayfs, taskset and xkbcomp
on PATH. Leave displays 267 and 268 free. Each Xvfb uses a private mount
namespace and socket directory. Docker and psql run on CPUs 0 and 1 with
GOMAXPROCS=1 for Docker. The [gate](../m0b/quiet.py) requires at most 1.2
busy CPUs across a five-second sample within 160 seconds after building.
The same sample must pass the [whole-host load check](../m0b/README.md),
which accounts for affinity and cgroup v2 CPU limits. Busy samples allow
the build load to decay until the deadline. For CPUs 0 and 1 sum the
busy fraction on each CPU using its own busy and total tick deltas from
`/proc/stat`. Monotonic time schedules samples and limits admission.
The gate cannot establish isolation of the desktops, server or Docker VM.
Use a dedicated or quiet runner for meaningful results. Keep checking
receiver and display contention throughout each run.
Record gate timeouts as failures. Report the median completed p95 alongside
the retained first clean result. The contention gate and first-clean
selection rule changed together in `10b4e6c8`. Commit `92449f9e` added
the extra-retry exclusion. The external quiet-host gate began at trial 7.
For this repeat, archive each gate sample and the Cargo manifest even
on timeout. If all three trials in a direction time out at the gate,
stop and report no completed median or retained value for that direction.
Keep historical captures separate from the current series. Strict
provenance checks the build, gate records and archives even if no pair
qualified. Add `--require-retained` to `m0b/provenance.py --verify --strict`
when the job must fail unless this build has a qualifying pair.
A gate timeout records at least 160 seconds with only busy samples.
A failure after admission needs a qualifying final sample and archived,
digest-checked traces including the backend clock. A timeout supplies
no latency measurement.

For the backend investigation use a dedicated Docker postgres:17.11
container with `-c log_min_duration_statement=10 -c log_checkpoints=on
-c log_lock_waits=on` and set M0B_PG_CONTAINER to its ID. The diagnostic
records server stderr arrival and commit times, database slow statements,
checkpoint and lock events, pg_stat_activity and sampled CPU and runnable
wait counters for server threads and Postgres processes. The backend clock
rows pair Host monotonic and Unix nanoseconds. The server timestamps mark
log receipt. Short-lived tasks and sub-sample waits can escape sampling.

The report includes peak path and per-process thread percentages, interval
counts by severity, maximum thread wait, total wait, sampled duration,
peak load and CPU count. Each `stages.csv` row contains ID, delivery-to-paint
and paint-to-screen durations, interval start and duration, receiver maximum
and total, Xvfb maximum and total (times in nanoseconds), ending load, CPU
count, aggregate percentage and 0/1 warning and contention flags. Several
deliveries can share an interval.

## Manual composer

Start `target/debug/aulora-server` with a fresh DATABASE_URL. In a second
shell with the same database, set M0B_STATE to a new directory outside Git
and run `python -B m0b/seed.py`. This waits for /health, populates the fixture
and puts a separate random bearer token in each member file. Give each client
only its own token via M0B_TOKEN, using a private transfer and no shell tracing.
For example, locally use `export M0B_TOKEN="$(cat "$M0B_STATE/mira")"`.
Use separate private client directories with owner-only access (0700 on Unix,
owner-only ACL on Windows). For the
[test proxy](../m0b/proxy.py) set M0B_BIND to 127.0.0.1, M0B_CERT and
M0B_KEY to the paths of a temporary certificate and key. Use an IP SAN
matching the address and a leaf certificate signed by the test CA.
Run `python -B m0b/hardware.py manual target/manual`. This mode forwards
commands unchanged and leaves all acknowledgements intact.

Launch `target/debug/aulora-desktop` twice with M0B_ORIGIN set to
`https://127.0.0.1:38443`, M0B_CA set to the PEM CA file, M0B_STATE set
to a private directory and M0B_MEMBER set to `mira` or `theo`. Leave
M0B_MEASURE unset. Use Enter or Send in Design. A third session with
`observer` must get access denied. Use a fresh state directory per run.
Submit hands the operation to a bounded background writer and shows Saving…
until storage completes. The writer persists up to 32 operations per account
in an exclusive profile before optimistic insertion. It syncs the file, atomically renames it and
syncs the directory on Unix. Errors before rename leave the draft intact.
If directory sync fails, the composer retains the draft, blocks duplicate
submission and shows a storage retry notice. The writer retries independently
of the connection, backing off from 100 ms to five seconds. Only a confirmed
save clears the unchanged draft and releases the original ID for sending.
If you quit while storage is uncertain, check the timeline after restart
before resending. A normal quit usually preserves the renamed journal, so
the client restores and sends the original operation.
Offline operations bind the server epoch durably before their first send.
Restart restores the same origin, body, state, ID and any bound epoch. Cursor and projection live in memory. A process restart
loads a fresh tail. A transport reconnect resumes at the last applied sequence.
The [sync journal](../crates/sync/README.md) preserves enqueue order for
one author on one profile. It pipelines current-epoch sends on the ordered
connection. Old epochs and Checking block successors until resolved.
Conflict is terminal. Try again moves the resend to the tail on both clients.
While reading earlier rows, incoming messages preserve the scroll position.
The New divider marks the first arrival. Use the count above the composer
to jump to the latest message or scroll to the bottom to clear it. Incoming
messages share one polite announcement per one-second batch.
Each write starts its own 600–800 ms retry timer, including across reconnect.
Welcome, session inactivity and each outstanding Send or Check have
eight-second limits. During catch-up only cursor advances extend the
wait for Ready. After Ready only a cursor advance, a matching reply or
an idle Pong extends the session deadline. Pong counts only when no reply
is awaited. Retries never extend the original operation deadline. Run `python -B m0b/faults.py` on a fresh database to
exercise all three stalls, an interrupted batch and epoch recovery.

M2 should add a durable per-author, per-device sequence to detect gaps
across overlapping connections. This requires a server policy for device
resets, abandoned operations and multiple devices. M0b keeps Send unchanged
and orders retries from one journal. It cannot impose a global author order.
The surrounding server switcher, channels and account UI remain fixtures.
Your own messages show Waiting to send while there is no session and
Sending… until an Ack or echo confirms them. If saving a server response
fails, the client keeps receiving and retries storage with backoff before
sending again. A Conflict shows Not sent
with Try again under a new ID. Expired shows Checking history and issues
Check by author and operation ID across the full history. Absent automatically retries
with the **same** ID and body in place under the current epoch. Saved failure and
checking states survive restart and snapshot replacement. The line
above the composer shows Connecting…, Offline or a denial, and the composer
stops sending after a denial. Offline devices cannot observe immediate
revocation. A Denied frame or a sync handshake with the explicit
`x-aulora-auth-reason: revoked` header clears the Design timeline, drafts in
every tab and the in-memory outbox. Under the exclusive profile lock the client replaces
the journal with a synced tombstone, then writes a separate denial marker.
If replacement fails, it also attempts to truncate the old file. Restart blocks
restoration on any marker, interrupted purge or malformed journal. When
the client remembers a denial or detects it on disk, the next authorized
Ready installs an empty journal and clears the markers.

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
With no writable storage it cannot persist that warning.

Session expiry or invalid credentials request sign-in and preserve operations.
Restart with a fresh session for the same member and origin to resume with
the same IDs. Unclassified HTTP failures, including ingress and discovery
errors, follow the normal reconnect path.

## Protocol and persistence

- SQLx migrates before the listener binds. One workspace has three members
  and one private stream. Only Mira and Theo have grants. The synthetic
  session adapter hashes the bearer with SHA-256. Only that digest lives in
  the database. The adapter checks sessions
  at upgrade and rechecks expiry, membership and grant during use.
- [Protocol](../crates/protocol/src/lib.rs) and [client](../crates/sync/src/network.rs)
  require the v2 well-known document and config on one HTTPS origin.
  Redirects are disabled. TLS terminates at ingress. WSS /v2/sync exchanges
  tagged JSON with a Welcome, Subscribe or Replay, Snapshot or Event, Ready,
  Send, Check, Absent and Ack. Retry epoch is the server-issued session deadline, at most
  14 days. Commands are limited to 32 KiB, IDs to 64 ASCII letters, digits
  or hyphens and nonblank text to 4,000 characters.
- [Writes](src/store.rs) claim the author and ID receipt, lock session,
  membership, channel and grant, then increment the stream head. State,
  event, receipt and wake commit together. Deadlocks and serialization errors
  restart the transaction with bounded jitter. Receipts remain indefinitely.
  A retry reauthorizes and compares the full payload before returning the
  original sequence even after epoch rollover. Reusing an ID with changed content fails.
- A shared LISTEN connection feeds a coalescing watch channel. Notifications
  carry no content. Sockets drain indexed events after the cursor and check
  once per second for missed wakes and revocations. Initial and gap snapshots
  read 100 messages and the head together under read-only REPEATABLE READ.
  The explicitly sized 32-connection pool includes the listener.
## Delivery and revocation ordering

Use a top-level `CALL revoke_access('theo','grant')`, or pass `'member'` for
membership and `'session'` with a third bytea token digest for a single session.
Keep the soft-revoked rows. Treat revocation as complete and allow regrant
only when the call returns successfully.

**Completion guarantee.** No content frame is written after `revoke_access`
returns successfully, subject to the scheduler assumption below. The first
commit sets `revoked_at` and closes admission. No new delivery is admitted
after that commit. Previously admitted deliveries may still finish within
their original write deadline (at most two seconds). The procedure drains
them before returning.

1. The guarantee covers Snapshot, Event and Ready. Ack, Conflict, Expired
   and Absent carry no message content and may be sent after revocation.
   Each content delivery locks session, member and grant for sharing, checks
   expiry and revocation and commits a five-second lease. The two-second
   write budget starts just before lease insertion, after pool acquisition
   and policy locks. It is capped by remaining session lifetime. No database
   connection stays open for a stalled write. Each socket poll checks the
   deadline immediately after serialization or on resumption.
2. Updating the revocation marker conflicts with the shared locks. Earlier
   transactions publish leases or roll back. During admission closure,
   `lock_timeout` limits each lock wait to two seconds. A timeout permits
   up to two retries after 50 and 100 ms. Multiple waits can occur in one
   attempt, so there is no two-second bound on total elapsed time.
   Shortening a session, setting its expiry at or before `now()`, or deleting
   it holds the row lock through the drain and takes effect at commit. The
   trigger removes expired leases left by interrupted writers. Expire sessions
   individually or in small batches. Each row has its own eight-second drain
   and one timeout can abort the whole statement.
3. Revocation completes only after live leases drain and expired rows are
   removed. On an admission failure or eight-second drain timeout retry
   the call. Delivery means handing bytes to the socket. Previously handed-off
   bytes can arrive later.
4. A drop guard retries failed or cancelled cleanup. The server locks a
   writable sibling file named `aulora-server.instance` for its lifetime.
   Startup retires the previous random ID from that exclusive slot and only
   expired leases from other instances. Crash recovery also works without a
   restart because the revoker itself reclaims expired leases.

**Accepted scheduler risk.** The five-second lease and two-second deadline
leave a three-second margin. Multi-instance deployments assume stable clocks
and no process pause longer than that margin. Suspension between the final
check and socket write can otherwise allow a late write after lease expiry.
At M2 revisit recipient-side fencing, such as epoch-tagged frames.

## Evidence and later benchmarks

`python -B m0b/fixture.py --write` regenerates the frozen LF fixture.
The proxy compares the complete retry command, drops only the first
post-commit Ack for every tenth ID and forwards all subscription events.
The sender records command entry before queuing. Both desktops record
the first insertion, each delivery and the visible IDs for each frame.
A binary marker on the Xvfb root screen identifies the presented frame.
The diagnostic includes the screen sampling delay. For Xvfb only, desktop
probe packets go to a separate Host process on loopback UDP port 38444.
The fixed eight-byte request returns Host monotonic nanoseconds. This keeps
scheduling of proxy work out of clock measurements. Observer and reference
desktop probes use the WSS clock endpoint in the same Host timebase. The native reducer uses
compositor feedback and excludes discarded frames.

Review `target/m0b/mira/` and `target/m0b/theo/` before copying sanitized files to evidence. All times
are nanoseconds except the reported milliseconds. The proxy trace gives
event, ID, attempt or sequence and Host time. The commit log records ID
and sequence after SQL commit. Database rows give ID, body and sequence.
Each subscriber log includes probe burst, sample, local send, Host and
local receive. Display rows give ID, first presentation time, conversion
error, window, generation and frame. Latency rows give ID, window,
generation, frame, corrected duration, combined error and their sum.
The report uses the 950th sorted sum. Missing joins, duplicate insertions,
wrong IDs, bad retries and unauthorized deliveries fail the run.

This single-stream NOTIFY-per-write run supplies the replay, retry, fan-out
and latency baseline for [M2 and M5](../../docs/rust-redesign/architecture.md#backend-benchmark).
At M2 measure end-to-end revocation latency under sustained `FOR SHARE`
admission load, including lock waits, retries and drain time.
Those benchmarks still need coalescing and polling variants, hot and many-stream
loads, slow listeners, reconnect storms and backlog drain checks. Record the
host, data, rates, heartbeats, clients, bytes, queues, lock waits, CPU, memory
and p95/p99 commit and delivery times for each variant. Stop on unrelated
stream stalls or a backlog that cannot drain.

## Owner runs for Checkpoint B

Reference runs remain deferred. Use the [specified desktops and Host](../../docs/rust-redesign/architecture.md#m0-work-packages)
on wired Ethernet with Wi-Fi disabled. Repeat Mac → Windows, Windows → Mac,
Mac → Linux, Linux → Mac, Windows → Linux and Linux → Windows three times
each. Use the remaining desktop as observer. Keep both GPUI windows
foreground, unobscured and pinned to the visible tail. Archive a separate
reviewed evidence directory per run and record build, OS, hardware and clock
details. Keep unsanitized input outside the checkout.

1. Follow the [M0a build and calibration procedure](../README.md#reference-hardware-qualification-runbook)
   on each desktop. Use the resulting instrumented release executable
   directly for M0b, without the M0a animation flags. Verify the fixture on
   all machines. Create an empty run directory `RUN` and fresh database,
   client state directories and start flag path for every run.
2. On Host set DATABASE_URL and M0B_MEASURE=1. Run
   `target/debug/aulora-server 2>RUN/server.log`. Set M0B_BIND to the
   isolated LAN interface and configure M0B_CERT and M0B_KEY as above.
   Provision the database with `m0b/seed.py` as in Manual composer. Set
   M0B_TOKEN on each of the three desktops for its individual member.
   Run `python -B m0b/hardware.py host RUN`. Use only test certificates,
   keep the private key on Host and provision its public CA to the desktops.
3. On each desktop set M0B_ORIGIN to the same HTTPS Host origin including
   port 38443 and M0B_CA to the CA file. Run
   `python -B m0b/hardware.py observer RUN` on the third machine. It probes
   Host and holds the denied WSS connection open. Wait for its calibration
   prompt. On the two GPUI desktops set M0B_STATE, M0B_MEASURE=1 and
   M0B_MEMBER to `mira` on one and `theo` on the other. Set M0B_START
   on the sender to a file that does not exist yet. Launch both with
   `python -B m0b/run.py --native "$app" --sender mira` using the qualified
   executable. For the reverse run use `--sender theo` on both and at reduction.
   Capture stderr as `mira` or `theo`. On Windows start M0a ETW capture first.
4. Once each has five complete probe bursts and `ready,0`, copy both logs
   into a temporary directory and run `python -B m0b/hardware.py calibrate DIR`.
   After success create the sender's M0B_START file. Confirm the observer
   prompt midway, then its second prompt and the Host prompt only after
   1,000 deliveries each and 1,000 sender acks. Keep all clocks running
   through a final complete burst after the last display. Stop captures
   between bursts. On Windows use the [PresentMon procedure](../README.md#windows)
   and append only resulting present and discard lines to the raw app log.
5. Gather both full logs as `RUN/mira` and `RUN/theo`, the observer CSVs
   and Host output. Repeat for the opposite direction in a fresh directory.
   Run `python -B m0b/run.py --reference FORWARD REVERSE --sender mira`
   with the first run’s sender. Both must pass before either report is
   published. Each run requires 999 intervals of 100 ±20 ms between entries
   and a first-to-last duration of 99.9 ±0.1 s. Review only
   the sanitized CSVs and JSON for check-in. Native frame IDs start at zero.
   Each conversion brackets the M0a platform clock with the probe clock.
   Observer request and reply timestamps must be bracketed by uninterrupted
   probes and fit before, during and after the sends including uncertainty.
   Both final denials must follow the last retry. Reject missing and ambiguous joins. A discarded frame never counts.
6. For eight probes per second require a minimum RTT ≤1 ms in each burst.
   Use Host minus the local midpoint, interpolate between bracketing minima
   and add the larger half-RTT plus absolute offset change for each clock.
   Include the conversion bracket uncertainty. Reject combined error over
   5 ms. Missing probes or invalid instrumentation allow one rerun after
   repair, then escalate to the owner. Require p95 including error ≤200 ms
   independently per reference run. Xvfb cannot qualify a reference pair.
