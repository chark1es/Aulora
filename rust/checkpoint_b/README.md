# Checkpoint B latency session

This runs the M0b half of [owner checkpoint B][plan]: six directions between
the Mac, Windows and Linux desktops, three runs each, 18 runs in all. The third
desktop is the denied observer. You start one command per machine and then
leave the desks alone. The tool decides when each phase starts, collects the
files and checks each run.

It drives the [existing harness](../m0b/hardware.py) unchanged and replaces the
hand-timed steps in [the server runbook](../server/README.md#owner-runs-for-checkpoint-b).
It doesn't change any limit, and finishing it closes no checkpoint. You review
the evidence and decide.

**Don't follow the manual steps in the server runbook.** Two of them are wrong:
it [starts a debug server](../BACKLOG.md#checkpoint-b-runbook-debug-server) where
the plan requires a release build, and
[answering its Host prompt when told to](../BACKLOG.md#checkpoint-b-runbook-host-prompt)
spoils the run.

**Sessions have run on one Linux machine only,** with stand-in or Xvfb
desktops. Read
[what is unverified](#what-is-unverified) before the day.

## Do this before the day

On every machine:

- [ ] Check out the same commit, with no changes. Keep full Git history.
- [ ] Python 3.12 or newer, and **3.13 or newer on Windows**, in a virtual
      environment, then `python -m pip install -r m0b/requirements.txt` from
      `rust/`. Before 3.13, Windows' monotonic clock ticks every 15.6 ms. The
      harness's observer times its probes with it and can't meet 1 ms. The
      preflight checks the clock's resolution on every machine.
- [ ] Wired Ethernet on one switch. Wi-Fi off.

On the Host (Ubuntu 24.04 VM, 4 vCPU, 8 GiB, SSD):

- [ ] Rust from [rust-toolchain.toml](../rust-toolchain.toml), `openssl`,
      `psql`, and PostgreSQL 17.11 that may create databases.
- [ ] Export the admin URL **without** a password, and the password separately.

  ```sh
  export AULORA_CB_POSTGRES=postgresql://postgres@127.0.0.1:5432/postgres
  export PGPASSWORD=...   # or use ~/.pgpass
  ```

- [ ] Allow TCP 38443 and 38450 from the three desktops only.

On each desktop:

- [ ] Build the qualified release desktop with a retained manifest, as in
      [the qualification runbook](../README.md#reference-hardware-qualification-runbook)
      sections 1 to 3. The default paths are `target/qualification/aulora-desktop`
      and `evidence/m0a/<os>/build-<commit>.json`.
- [ ] One display at a fixed 60 Hz, scale 2 on the Mac and 100% on Windows and
      Linux, default text size. An external display if the panel can't do that.
- [ ] Turn off sleep, screen blanking, notifications, automatic updates and
      adaptive brightness or refresh.
- [ ] Linux: the GNOME Wayland session, not X11.
- [ ] Windows: PresentMon 2.4.1 and Windows Performance Toolkit, then
      `cargo build --locked -p aulora-ui-gpui --examples` for `etw.exe`.

## On the day

**1. Practise first.** A practice tour uses the real machines, preflight,
pairing, app launch, Windows capture, collection and reduction. Every desktop
sends once, receives once and observes once. Start it instead of the session,
then join the desktops as below:

```sh
python -B -m checkpoint_b host --bind 192.0.2.10 --practice
```

Practise until the instrumentation works, not until the latency looks good. A
tour is healthy when no run is `invalid`. A `failed` practice run tells you
something about the product: note it, and don't repeat tours hoping it goes
away. Results are kept and shown as they are. Nothing counts, there is no rerun
limit, and you can answer `yes` to run another tour or start the command again.
Practice lives in `~/aulora-checkpoint-b-practice`, one folder per tour. It is
never exported, and `run.py --reference` refuses it.

After a tour, the Host asks about desktops whose OS can't say whether the window
was in front (GNOME on Linux). Answer what you saw. The real session records
your answer as confirmed, not measured, and asks again for a new commit.

**2. Run the session.** On the Host, from `rust/`, with its own LAN address:

```sh
python -B -m checkpoint_b host --bind 192.0.2.10
```

It checks itself, builds the release server, asks you to confirm what it can't
read, and prints three pairing codes.

On each desktop, from `rust/`, in a terminal inside the normal graphical
session (an elevated Git Bash on Windows):

```sh
python -B -m checkpoint_b join --host 192.0.2.10
```

It checks the machine, asks you to confirm what it can't read, then asks for
that desktop's code. Type the 20 characters. Case, spaces and dashes don't
matter. Each code works once, for one desktop, for 15 minutes.

Then keep your hands off all three desktops until the Host says the schedule is
complete. Move the terminal out of the way if it could cover the Aulora window.
A window that is covered or in the background spoils the run.

## What you will see

The Host prints one block per run:

```text
Run mac-windows-r1, attempt 1: mac sends to windows, linux observes.
PHASE mac-windows-r1-a1 setup        fresh database, release server, ingress
PHASE mac-windows-r1-a1 desktops     both apps open
PHASE mac-windows-r1-a1 calibrate    both clocks checked
PHASE mac-windows-r1-a1 start        1,000 sends, about 100 seconds
PHASE mac-windows-r1-a1 during       observer denial while sending
PHASE mac-windows-r1-a1 after        observer denial once everything drained
PHASE mac-windows-r1-a1 stop         apps close
PHASE mac-windows-r1-a1 verify
PHASE mac-windows-r1-a1 reduce
RESULT mac-windows-r1-a1 passed (p95 ... ms, ...s)
```

On the desktops the Aulora window opens, scrolls as messages arrive and closes.

**The window.** It must be in front and uncovered. Windows and macOS report it:
the runner tries to bring it forward once, and reads it again just before
stopping the app. A window found behind, before the sends or at the stop, makes
the run `invalid`. Linux can't report it, so watch during practice. Where
Windows or macOS fails to say, the Host asks you about that run.

**Time.** A rehearsal run takes 117 seconds: 35 minutes for 18 runs, and 6 for a
practice tour. The runs where Windows sends or receives also wait for capture
processing. Allow **10 to 15 minutes per practice tour**, **45 to 60 minutes**
for the session, and at least an hour of setup on a first day, so about **two to
three hours** in all. These are estimates: no real session has run.

## Results

One function, [judge.py](judge.py), decides each attempt from the files it left,
in this order:

1. **A correctness fault is `failed`, whatever else happened:** data reaching the
   observer, a frame the proxy rejects, wrong, missing or duplicate rows,
   deliveries, inserts or acks, a wrong sequence number, a frame drawn but never
   presented, or an app or server crash, including one before the first send.
   Missing rows count only when the log was collected whole after the drain.
2. **An unusable measurement is `invalid`:** clocks, probes, no probe burst after
   the last frame, lost capture, refresh rate or window size, a window not in
   front, a lost or reconnected machine, a collection step or a fault in this
   tool. A server that can't start is one of these. A server that panics is a
   crash.
3. **Latency over 200 ms is `failed`** whenever the measurement is usable.
4. **The reducer accepts the untouched files: `passed`.** Anything it says that
   fits none of the above is `failed`.

The harness stops at its first failed check, so the judge also runs every check
on a copy and applies this order to all the complaints. A slow run on a
contended desktop is `invalid`, whichever the reducer noticed first.

A message that was inserted but never painted follows the plan's "one displayed
message per ID per subscriber": `failed` when the measurement is usable and
`invalid` when it isn't, for example on a contended desktop.
[The M0b notes](../m0b/README.md) treat the same thing under Xvfb as an invalid
environment. A real session does not.

| Result | What happens |
| --- | --- |
| `passed` | Next run. |
| `failed` | Final. Never rerun. The session continues with the other runs and exits with status 1. |
| `invalid` | The session stops. One rerun after you repair the cause. |

A checkpoint with any failed run has not passed. Repair the product and start a
new session on the new build. The p95 is recorded and printed for an `invalid`
attempt too, wherever the reducer can compute it, marked as not a result.

If stopping the app cuts off a frame that was submitted after all 1,000 messages
were already on screen, the run is `invalid` and says so. Such a frame excuses
nothing else: the runner reduces a temporary copy without it, and if that copy is
over the limit or shows a fault, the run is `failed`. The copy can never make a
run pass, and no collected log is ever edited. On Windows a cut frame may show up
as a failed capture join instead, which is also `invalid`.

The plan allows "one rerun after repair". The owner [confirmed][decision] that
this is per run, not one for the whole session, and the tool enforces that.

After the sends finish, collecting and checking can take a few minutes,
especially on Windows. The Host prints what it is waiting for.

## When something fails

**Preflight fails.** It names the check and the fix. Nothing has been recorded.

**A run is invalid.** Read the reason in the `RESULT` line, and any `also:` lines
under it. Fix it, then:

```sh
python -B -m checkpoint_b host --bind 192.0.2.10 --repaired "reseated the Mac's cable"
```

Your note is stored with the rerun. A second invalid attempt of the same run
stops the session for good: escalate to the owner, and don't judge product
performance from those attempts.

| Reason mentions | Likely repair |
| --- | --- |
| `RTT`, `combined clock error`, `probe` | Cable, switch port, or another program using the network or CPU. |
| `disconnect`, `lost the ... agent` | The connection to the Host dropped, or `join` was restarted. |
| `force-killed` | The app ignored the stop. See its `raw.log`. |
| `capture-error` | PresentMon or ETW on Windows, or the compositor elsewhere. See the attempt's `.presentmon.log`. |
| `not in front` | Keep the terminal and other windows off the Aulora window. On a Mac, allow the terminal to control System Events when asked. |
| `the runner stopped the app` | Nothing to repair on the machine. If it repeats, report it. |
| `the workload never started` | The sender never began. See its `raw.log`. |
| `window ..., not 1440x900` | Scale setting, or the window was moved or resized. |
| `60 Hz` | Refresh rate or adaptive refresh. |
| `contended` | Close other programs on the receiving Linux desktop. |

**A machine rebooted, or you stopped a command.** Run the same command again.
Finished runs are kept and skipped. Desktops reconnect by themselves without a
new code.

An attempt that was under way when the **Host** stopped is judged from what had
been collected. It can be `failed`, never `passed`. Otherwise it is `invalid`,
with the last phase and counters, and needs `--repaired`. Either way the summary
and the export (`OWNER_REVIEW.txt`) flag it for the owner: stopping the Host
during a stall must not quietly buy a rerun.

If the Host says a desktop is already paired but that desktop asks for a code,
restart the Host with `--new-code mac` (or `windows`, `linux`). If `join` says
the certificate is not the one it paired with, the Host started a new session:
delete the `credential.json` it names and pair again. It is never deleted for
you.

**A new commit.** Use a new `--session` directory. A session belongs to one build.

## Where things are, and what to check in

The Host keeps everything in `~/aulora-checkpoint-b` (`--session`), outside the
checkout: every attempt in `runs/<run>-a<n>/`. Each has its record, its events
and its verdict. Raw desktop logs are there when they were collected: an attempt
whose Host or desktop was killed may have none on the Host, so keep each
desktop's `~/aulora-checkpoint-b-agent` folders until the session has been
reviewed. Raw logs are not for Git.

```sh
python -B -m checkpoint_b export --out ~/checkpoint-b-export
```

The export holds only sanitized CSV, JSON and text for every attempt,
`state.json` with your repair notes, `SUBSTITUTIONS.txt` if any machine differed
from the reference, and `OWNER_REVIEW.txt` if an attempt was interrupted.
**Read every file for private data, then check in the export** under
`rust/evidence/`, together with each desktop's retained build manifest.

Check `record.json` in each attempt. It holds the OS, model, CPU, GPU, memory
and display of all four machines, the build hashes, and which checks were
measured and which you confirmed. The display is read on the Mac and Windows
only: on Linux it is what you confirmed, and the Host has none. A substitution is
allowed to run, is marked `"reference_evidence": false` and gets a
`SUBSTITUTION.txt` beside its report. [The plan][plan] requires you to record and
rebaseline it before testing.

Every session and attempt records its kind. Only a `real` one can be exported,
wherever its folder is moved, and `host.json`, which `run.py --reference` needs,
is never kept in any other.

## M0c

The other half of checkpoint B is separate: `python3 -B m0c/run.py --strict` on
the Linux desktop with `M0C_HOST` set, as in
[its runbook](../m0c/README.md). It also loads the Host, so run it before or
after this session, never during it.

## Security

The control channel can start programs on your desktops, so it is narrow.

- A desktop accepts a fixed set of actions with checked fields: prepare, start,
  the two observer prompts, snapshot, stop, abort and end. Nothing on the wire
  names a program, path or environment variable. The app path comes from your
  own command line.
- TLS uses a certificate made for the session. A pairing code carries 60 bits
  of its fingerprint and a 40-bit one-time secret. The desktop checks the
  certificate against the typed code before sending anything, so a machine in
  the middle can't pair.
- The Host listens on the one address you give it, never on all interfaces.
- Pairing takes one attempt a second and a code lives 15 minutes, so about 900
  guesses against a 40-bit secret are possible. There is no lockout: it would let
  anyone on the LAN block the session.
- Per-run bearer tokens travel over that TLS channel into the app's environment.
  They are never in arguments, logs or evidence. Keys and credentials are files
  only their owner can read. The Host removes its `secrets/` folder when the
  schedule completes, and a desktop removes `credential.json` when the Host ends
  the session. A stopped or abandoned session keeps both: delete them yourself.
- Upload names are fixed by the desktop's role. Uploads are capped at 64 MiB and
  stay inside the current attempt's folder.

Keep the test network isolated. The ingress and fixture sessions are not
production code.

## Testing this tool

All of this runs on one Linux machine, with Docker, `Xvfb`, `xkbcomp`, `xauth`,
`unshare`, `dbus-run-session`, `psql`, `openssl`, Mesa Vulkan and a debug desktop
(`cargo build --locked -p aulora-desktop`). Put a staged `Xvfb` and `xkbcomp` on
`PATH` and their libraries on `LD_LIBRARY_PATH`, as
[series.sh](../m0b/series.sh) does.

**Unit tests** run in CI on all three systems and take under a minute. They
judge a complete synthetic attempt with the harness's real reducer, and run the
real observer and proxy against faults:

```sh
python -B -m unittest discover -s checkpoint_b -t .
```

**The rehearsal** runs the coordinator and three agents as separate processes,
with real desktops under Xvfb. It kills the coordinator between runs and during
one, kills an agent, and injects one product failure. About 10 minutes, or 4 for
`--scenario pair`. Run it here, not in CI:

```sh
python -B -m checkpoint_b rehearse
```

**The stand-in scenarios** drive the real `host` and `join` commands through
`run.py --native`, with a [stand-in desktop](standin_app.py) instead of Aulora:
a practice tour, a pair with publication and export, and one run for each fault.
Each has its own network namespace, so four run at once. About 15 minutes, local
only. Their output is labelled `STANDIN` and is not evidence:

```sh
python -B -m checkpoint_b.standin drive              # all
python -B -m checkpoint_b.standin drive reconnect    # one
```

## What is unverified

No session has run on a Mac, on Windows, on native Wayland or across a LAN. The
unit tests do run on macOS and Windows in CI.

- **The real desktop app on the native path.** `run.py --native` has launched
  only the stand-in. Real presentation records, window size, clock probes and
  the app's behaviour when stopped are untested.
- **Reference reduction of real captures.** `run.reduce_run` and `run.py
  --reference` have accepted only stand-in and synthetic records.
- **The real preflight.** The stand-in replaces it. Its readers are tested with
  made-up tool output, and the Linux ones have run here.
- **Foreground.** Reading and activating the window on Windows and macOS have
  not run. macOS needs the terminal's permission to activate. Whether GNOME puts
  the new window in front is unknown.
- **Windows.** ETW and PresentMon capture, leftover cleanup, the lost-event
  check, stopping the app with `taskkill` and `icacls` permissions are tested
  with synthetic data only. The wording PresentMon uses for lost events is
  assumed. Record the margins the first Windows run prints.
- **Timing.** The estimates above are extrapolated from rehearsals.

[plan]: ../../docs/rust-redesign/architecture.md#m0-work-packages
[decision]: ../../docs/rust-redesign/architecture.md#m0d-early-start-23-december-2026
