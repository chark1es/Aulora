# Private Design stream · M0b

Use only synthetic messages on an isolated test network. These public fixture
sessions let anyone with access impersonate a member. Keep the database,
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
cargo build --workspace --locked
createdb aulora_m0b
export DATABASE_URL=postgres:///aulora_m0b
M0B_TEST_DATABASE_URL="$DATABASE_URL" cargo test --locked -p aulora-server
python -B m0b/run.py
```

Use a new database name and URL for every run. The test uses a random schema
and removes it on success. The harness refuses a database containing messages.
It starts axum on loopback port 38124, generates a temporary certificate for
127.0.0.1, and runs the TLS proxy on port 38443. It starts two real desktops
on separate 1440 × 900 Xvfb screens. For existing dedicated Xvfb servers set
`M0B_DISPLAYS=:121,:122`. The observer stays connected throughout. Linux CI
runs the same test against a Postgres container. After measurement a fresh
WSS connection resumes at 999 and validates delivery of row 1,000. The
harness temporarily removes Theo's grant to check live revocation and
replay denial, then restores it in the disposable database.

## Manual composer

Start `target/debug/aulora-server` with a fresh DATABASE_URL. For the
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
The worker saves up to 32 pending operations per account before optimistic
insertion, restores them for the same origin and retries with the original
epoch, body and ID. Cursor and projection live in memory. A process restart
loads a fresh tail. A transport reconnect resumes at the last applied sequence.
The surrounding server switcher, channels and account UI remain fixtures.
Your own messages show Waiting to send while there is no session and
Sending… until the server echoes them. A rejected operation shows Not sent
with Try again, which resends the text under a new operation ID. The line
above the composer shows Connecting…, Offline or a denial, and the composer
stops sending after a denial.

## Protocol and persistence

- SQLx migrates before the listener binds. One workspace has three members
  and one private stream. Only Mira and Theo have grants. The synthetic
  session adapter accepts Bearer `fixture-<member>`. It checks sessions
  at upgrade and rechecks expiry, membership and grant during use.
- [Protocol](../crates/protocol/src/lib.rs) and [client](../crates/sync/src/network.rs)
  require the v2 well-known document and config on one HTTPS origin.
  Redirects are disabled. TLS terminates at ingress. WSS /v2/sync exchanges
  tagged JSON with a Welcome, Subscribe or Replay, Snapshot or Event, Ready,
  Send and Ack. Retry epoch is the server-issued session deadline, at most
  14 days. Commands are limited to 32 KiB, IDs to 64 ASCII letters, digits
  or hyphens and nonblank text to 4,000 characters.
- [Writes](src/store.rs) claim the author and ID receipt, lock session,
  membership, channel and grant, then increment the stream head. State,
  event, receipt and wake commit together. Deadlocks and serialization errors
  restart the transaction with bounded jitter. Receipts remain indefinitely.
  A retry reauthorizes and compares the full payload before returning the
  original sequence. Reusing an ID with changed content fails.
- A shared LISTEN connection feeds a coalescing watch channel. Notifications
  carry no content. Sockets drain indexed events after the cursor and check
  once per second for missed wakes and revocations. Initial and gap snapshots
  read 100 messages and the head together under read-only REPEATABLE READ.
  Each outbound delivery rechecks access under policy locks with a two-second
  write deadline. The client clears its timeline on denial.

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

Review `target/m0b/` before copying sanitized files to evidence. All times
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
   Run `python -B m0b/hardware.py host RUN`. Use only test certificates,
   keep the private key on Host and provision its public CA to the desktops.
3. On each desktop set M0B_ORIGIN to the same HTTPS Host origin including
   port 38443 and M0B_CA to the CA file. Run
   `python -B m0b/hardware.py observer RUN` on the third machine. It probes
   Host and holds the denied WSS connection open. Wait for its calibration
   prompt. On the two GPUI desktops set M0B_STATE, M0B_MEASURE=1 and
   M0B_MEMBER to `mira` for sender and `theo` for receiver. Leave M0B_XVFB
   unset. Set M0B_START on the sender to a file that does not exist yet.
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
   and Host output. Run `python -B m0b/hardware.py reduce RUN`. Review only
   the sanitized CSVs and JSON for check-in. Native frame IDs start at zero.
   Each conversion brackets the M0a platform clock with the probe clock.
   Reject missing and ambiguous joins. A discarded frame never counts.
6. For eight probes per second require a minimum RTT ≤1 ms in each burst.
   Use Host minus the local midpoint, interpolate between bracketing minima
   and add the larger half-RTT plus absolute offset change for each clock.
   Include the conversion bracket uncertainty. Reject combined error over
   5 ms. Missing probes or invalid instrumentation allow one rerun after
   repair, then escalate to the owner. Require p95 including error ≤200 ms
   independently per reference run. Xvfb cannot qualify a reference pair.
