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

**It has been rehearsed on one Linux machine only.** Read
[what is unverified](#what-is-unverified) before the day.

## Do this before the day

On every machine:

- [ ] Check out the same commit, with no changes. Keep full Git history.
- [ ] Python 3.12 (3.12.4 or newer on Windows) in a virtual environment, then
      `python -m pip install -r m0b/requirements.txt` from `rust/`.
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

**The window.** It must be in front and uncovered. Windows and macOS report it,
and the runner tries to bring it forward once. A window found behind before
sending starts makes the run `invalid`. Linux can't report it, so watch during
practice.

**Time.** A rehearsal run takes 117 seconds: 35 minutes for 18 runs, and 6 for a
practice tour. The runs where Windows sends or receives also wait for capture
processing. Allow **10 to 15 minutes per practice tour**, **45 to 60 minutes**
for the session, and at least an hour of setup on a first day, so about **two to
three hours** in all. These are estimates: no real session has run.

## Results

| Result | Meaning | What happens |
| --- | --- | --- |
| `passed` | The reducer accepted it: p95 ≤200 ms including error. | Next run. |
| `failed` | The product did not pass: p95 over 200 ms, a missing or duplicate message or frame, a leak, a server or app crash, or messages that stopped flowing. | Final. Never rerun. The session continues with the other runs and exits with status 1. |
| `invalid` | No measurement: clocks, a probe, a disconnect, a lost machine, a window behind another, a setup or collection step, or a fault in this tool. | The session stops. One rerun after you repair the cause. |

When the reducer says something this tool doesn't recognise, the run is
`failed`, so an unknown judgement can't buy a rerun. A fault in the tool's own
code, or in collecting and processing files after the messages drained, is
`invalid`. [The test table](test_verdict.py) lists every case. A checkpoint with
any failed run has not passed. Repair the product and start a new session on the
new build.

If stopping the app cuts off a frame that was submitted after all 1,000 messages
were already on screen, the run is `invalid` and says so. A frame missing before
that point is `failed`. The log is never edited.

**An interpretation to confirm.** The plan allows "one rerun after repair". This
tool reads that as one per run. It could also mean one for the whole session.
The owner should confirm which before the session counts.

After the sends finish, collecting and checking can take a few minutes,
especially on Windows. The Host prints what it is waiting for.

Both directions of a repeat are published with `run.py --reference` once both
have passed.

## When something fails

**Preflight fails.** It names the check and the fix. Nothing has been recorded.

**A run is invalid.** Read the reason in the `RESULT` line. Fix it, then:

```sh
python -B -m checkpoint_b host --bind 192.0.2.10 --repaired "reseated the Mac's cable"
```

Your note is stored with the rerun. A second invalid attempt of the same run
stops the session for good: escalate to the owner, and don't judge product
performance from those attempts.

| Reason mentions | Likely repair |
| --- | --- |
| `RTT`, `combined clock error`, `probe` | Cable, switch port, or another program using the network or CPU. |
| `trace interrupted` | The connection to the Host dropped, or the app reported a capture error. See the desktop's `raw.log`. |
| `not in front` | Keep the terminal and other windows off the Aulora window. On a Mac, allow the terminal to control System Events when asked. |
| `the runner stopped the app` | Nothing to repair on the machine. If it repeats, report it. |
| `the workload never started` | The sender never began. See its `raw.log`. |
| `window is ... logical pixels` | Scale setting, or the window was moved or resized. |
| `60 Hz` | Refresh rate or adaptive refresh. |
| `contended` | Close other programs on the receiving Linux desktop. |
| `capture-error` on Windows | PresentMon or ETW. See `capture.pm.log` in that attempt's agent folder. |

**A machine rebooted, or you stopped a command.** Run the same command again.
Finished runs are kept and skipped. An attempt that was under way counts as
invalid, so the Host asks for `--repaired`. Desktops reconnect by themselves
without a new code. If the Host says a desktop is already paired but that
desktop asks for a code, restart the Host with `--new-code mac` (or `windows`,
`linux`).

**A new commit.** Use a new `--session` directory. A session belongs to one build.

## Where things are, and what to check in

The Host keeps everything in `~/aulora-checkpoint-b` (`--session`), outside the
checkout: every attempt in `runs/<run>-a<n>/`, including failed and invalid
ones, with raw logs. Practice tours are kept apart. Each desktop keeps its own copies in
`~/aulora-checkpoint-b-agent`. Raw logs are not for Git. If the Host or a
desktop was killed mid-run, the Host may not have that attempt's logs: keep the
desktop folders until the session has been reviewed.

```sh
python -B -m checkpoint_b export --out ~/checkpoint-b-export
```

The export holds only sanitized CSV and JSON for every attempt, `state.json`
with your repair notes, and `SUBSTITUTIONS.txt` if any machine differed from the
reference. **Read every file for private data, then check in the export** under
`rust/evidence/`, together with each desktop's retained build manifest.

Check `record.json` in each attempt. It holds the OS, model, CPU, GPU, memory
and display of all four machines, the build hashes, and which checks were
measured and which you confirmed. A substitution is allowed to run and is
marked `"reference_evidence": false`. [The plan][plan] requires you to record
and rebaseline it before testing.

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
  the middle can't pair. Five wrong secrets lock pairing until the Host restarts.
- The Host listens on the one address you give it, never on all interfaces.
- Per-run bearer tokens travel over that TLS channel into the app's environment.
  They are never in arguments, logs or evidence. Keys and credentials are files
  only their owner can read. They are removed when the schedule completes. If you
  abandon a session, delete its `secrets/` folder and each desktop's
  `credential.json`.
- Upload names are fixed by the desktop's role. Uploads are capped at 64 MiB and
  stay inside the current attempt's folder.

Keep the test network isolated. The ingress and fixture sessions are not
production code.

## Rehearsal

One Linux machine, no desktops needed. It needs Docker, `Xvfb`, `xkbcomp`,
`xauth`, `unshare`, `dbus-run-session`, `psql`, `openssl`, Mesa Vulkan and a
debug desktop (`cargo build --locked -p aulora-desktop`). Put a staged `Xvfb`
and `xkbcomp` on `PATH` and their libraries on `LD_LIBRARY_PATH`, as
[series.sh](../m0b/series.sh) does.

```sh
python -B -m checkpoint_b rehearse            # about 10 minutes
python -B -m checkpoint_b rehearse --scenario pair   # about 4 minutes
```

It runs the coordinator and three agents as separate processes over loopback,
with the desktops under Xvfb. The full scenario kills the coordinator between
runs and again during one, kills an agent during a run, checks that a rerun without a repair note is
refused, and injects one product failure into the database. Output goes to
`target/checkpoint_b-rehearsal/`, is labelled `REHEARSAL.txt`, and can't be
exported or reduced as reference evidence. Its latencies mean nothing about real
desktops.

A second test drives the real `host` and `join` commands through `run.py
--native`, with a [stand-in desktop](standin_app.py) instead of Aulora. It runs a
practice tour with a trailing unshown frame, a missing one and a slow log, then
a pair with publication and export. Its output is labelled `STANDIN.txt` and is
not evidence. It takes about 13 minutes:

```sh
python -B -m checkpoint_b.standin drive
```

Neither runs in CI because they take longer than the three minutes allowed.
The unit tests do, on all three systems:

```sh
python -B -m unittest discover -s checkpoint_b -t .
```

## What is unverified

Nothing here has run on a Mac, on Windows, on native Wayland or across a LAN.

- **The real desktop app on the native path.** `run.py --native` has launched
  only the stand-in. Real presentation records, window size, clock probes and
  the app's behaviour when stopped are untested.
- **Reference reduction of real captures.** `run.reduce_run` and `run.py
  --reference` have accepted only stand-in and fabricated records.
- **The real preflight.** The stand-in replaces it. Its parts have run one by
  one on Linux only.
- **Foreground.** Reading and activating the window on Windows and macOS have
  not run. macOS needs the terminal's permission to activate. Whether GNOME puts
  the new window in front is unknown.
- **Windows.** ETW and PresentMon capture, the append step, stopping the app
  with `taskkill` and `icacls` permissions are tested with synthetic data only.
  Record the margins the first Windows run prints.
- **Preflight readers** for macOS and Windows: hardware, network interface and
  Wi-Fi state. An unreadable value becomes a question to you. A wrong reading
  would not.
- **The unit tests on macOS and Windows.** They have run on Linux only.
- **Timing.** The estimates above are extrapolated from rehearsals.

[plan]: ../../docs/rust-redesign/architecture.md#m0-work-packages
