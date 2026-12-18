# Local M0b diagnostics

Use the [runbook](../server/README.md#trial-registration-and-backend-traces)
for fresh databases and synthetic fixtures. Run commands from `rust/`.

## Quiet-host admission

With `--quiet-host`, after the locked build, sample busy tick fractions on
CPUs 0 and 1 over five seconds. Their sum must be at most 1.2 within
160 seconds. At the end of **each** sample check the whole host's one-minute
load average. Above 0.5 per logical CPU (7 on a 14-CPU host), abort the
attempt immediately as `HostBusy`, even if the pinned pair is idle. The
load check reserves headroom for the desktops and database. A pinned-CPU
timeout still takes the full 160 seconds. Record both series and the CPU
count in `gate.json`. Neither rejection produces a latency observation.
Keep all attempts and the existing in-run scheduler and latency limits.

The historical whole-host tick estimator could finish a sample early.
Provenance pins its original trees, checks the recorded timeout window
and rejects unexpected traces. The subsequent pinned-only series uses
its original gate. Record the current build revision followed by the
output of `git ls-tree HEAD -- .cargo Cargo.toml Cargo.lock rust-toolchain.toml apps crates licenses m0b server`
in the evidence directory's `inputs.txt`. Shallow checkouts compare these
trees directly. Full clones additionally check ancestry and the build diff.

## Xvfb completion

Delivery and Ack run independently of GPUI painting and the four-millisecond
Xvfb sampler. After all deliveries and acknowledgements, allow up to eight
seconds for both windows to join every fixture ID to a sampled screen
through its visible row callback. Keep sampling clocks afterward so the
last frame has an upper bracket. On timeout the log identifies the client,
missing IDs and last painted frame, or indicates missing insertion or paint.
A permanently missed frame still fails the run. The reducer independently
checks both complete joins, uniqueness, delivery order and clock bounds.
