# Dedicated-runner substitution · vps3 · 21 December 2026

This is a **recorded substitution** under the
[M0 work packages](../../../../docs/rust-redesign/architecture.md#m0-work-packages)
rule. The owner asked for M0b numbers from a dedicated machine instead of the
shared 14-core WSL host that produced every [registered series](../../m0b/README.md).
**It is not Checkpoint B evidence and cannot qualify Checkpoint B.**
Checkpoint B still needs six directed pairs across real Mac, Windows and
Linux desktops, each within 1 ms of a wired-LAN Host.

## Machine against the reference specs

| | vps3 | [Host](../../../../docs/rust-redesign/architecture.md#m0-work-packages) | Linux desktop |
| --- | --- | --- | --- |
| Platform | KVM guest (a VPS). The hypervisor and any other guests are not visible | Dedicated VM | Framework Laptop 13 |
| CPU | 4 vCPU, Xeon Platinum 8160 at 2.10 GHz, 1 thread per core | 4 vCPU | Ryzen 5 7640U |
| Memory | 7.7 GiB (8,099,712 kB), 2 GiB swap | 8 GiB | 16 GiB |
| Storage | 100 GB virtio disk, media type not exposed (reported rotational) | SSD | — |
| OS and kernel | Debian 13 (trixie), Linux 6.12.116+deb13-amd64, `PREEMPT_DYNAMIC`, kvm-clock | Ubuntu 24.04 | Ubuntu 24.04, native Wayland on Mutter |
| Display | Two private Xvfb 21.1.16 screens, 1440 × 1800, Mesa 25.0.7 lavapipe (software Vulkan) | — | Hardware Vulkan, `wp_presentation` |
| Network | Loopback only. All roles ran on vps3 | Wired LAN, ≤5 ms round trip | Wired Ethernet, ≤1 ms to Host |

Everything ran on one machine under Xvfb: both desktops, the TLS proxy,
the observer, axum and PostgreSQL 17.11 in Docker 29.9.3. This is the same
topology as the WSL diagnostics, so it measures the harness on a smaller
host, not the reference deployment. vps3 matches the Host's vCPU count and
roughly its memory, but here those four vCPUs also carry two
software-rendered desktops and their displays, which on the reference
setup run on separate desktop machines. Neither the Linux desktop
platform (Wayland, Mutter, GPU) nor the LAN is represented.

## Build and procedure

The checkout was cloned from a full-history `git bundle` of this branch,
including tags. Its only remote is the bundle file, and no credentials,
keys or `.env` files were copied to vps3. The
series ran at build `17d219bcec1ca33fe9fb234f73dde50ab642b7de`, the build
named in [`current.txt`](../../m0b/current.txt), detached and clean.
Rust 1.100.0 (`rustc -Vv` identical to the WSL capture, LLVM 23.1.5) built
it once with the path-remapped locked build from
[`provenance.py`](../../../m0b/provenance.py). Each attempt's own locked build
was a no-op. Python was 3.12.16 in a virtual environment with
[`m0b/requirements.txt`](../../../m0b/requirements.txt), as the
[runbook](../../../server/README.md) requires. Debian's 3.13 was not used.
The 89 M0b unit tests passed on vps3 before the series.

The executables differ from the WSL capture, as the
[M0b README](../../../m0b/README.md#reproducing-the-executables) expects on
another host:

| Executable | vps3 SHA-256 | WSL `17d219bc` SHA-256 |
| --- | --- | --- |
| `aulora-desktop` | `39ee6792c7bb548e543e421ba9d8d6ccd95262eeef518c488592fd5afde6d4a9` | `99adab51dca1e156abdb2d9e5a1c5f0a859e5d98a54b293af4710678fcec5e89` |
| `aulora-server` | `df165c1e610ced6587437006db5c8d4b95187f988d5b272befd1bcc4e7d26a6c` | `8f61e99f0cef8cd74c8e16142a6dad09db6d2301bf3885f2eb23d8342455ad6a` |

The operator ran [`m0b/series.sh`](../../../m0b/series.sh) unchanged, with
`--quiet-host`, the plan fixed at its top and the system Xvfb and xkbcomp.
Before fixing the plan the operator created `/tmp/.X11-unix` (mode 1777),
which a headless host lacks and [`xvfb.sh`](../../../m0b/xvfb.sh) bind-mounts
over, and checked `xvfb.sh` once for five seconds on display 269. That
check was not an attempt. No launch failed, no container setup failed
and no start waited. The [operator log](m0b/xvfb/17d219bc/operator.log)
is committed unchanged and records every attempt with exit 0 in the
capture phase and its capture digest. The series ran from 17:17 to 17:52 UTC.

## Why this is recorded outside the M0b ledger

The registered `17d219bc` series cannot take these attempts without harness
changes. Its operator log already ends with `series finished`, and
provenance allows nothing after the final count. The series plan stops
each direction once it has a clean capture, which both WSL directions
have. All trials of a series must also share one Cargo manifest, and the
vps3 executables differ. Making a new build current from vps3 would
supersede the WSL series and its retained pair rather than sit beside it.

This directory therefore mirrors the layout of `evidence/m0b`: a
[ledger](m0b/attempts.json), the attempts archived like superseded trials
under `m0b/supplemental/17d219bc`, and the operator log under
`m0b/xvfb/17d219bc`. It is outside the M0b inputs and the `evidence/m0b`
tree, so `m0b/provenance.py --verify --strict`, `--require-retained` and
the retained `17d219bc` pair are unaffected. Raw server stderr and the
PostgreSQL log stayed on vps3. The sanitized CSVs are in each `traces.zip`.

The same provenance checks used for a current series verify it, read-only,
from `rust/`. They bind every trial to its build, Cargo manifest, gate
record, quiet-host procedure and archived digests, rebuild the ledger
from the trials and match the operator log both ways, including each
capture digest:

```sh
python -B -c "
import json, sys; sys.path.insert(0, 'm0b'); from pathlib import Path; import provenance as p
root = Path('evidence/substitutions/vps3/m0b'); ledger = json.loads((root / 'attempts.json').read_text())
cargo = [p.verify_series(root, rev, s, ledger[rev][s], True) for rev in ledger for s in ('mira', 'theo')]
assert cargo[0] == cargo[1]; p.verify_setup_logs(root, ledger); print('vps3 series verified')"
```

It cannot check that the executables match a build, because the vps3
build is not kept in Git.

## Quiet-host gate on four CPUs

The gate behaved as written, but its load rule binds differently on
four CPUs:

- **Load limit.** Capacity is affinity (4) and no cgroup quota, so the
  limit is 0.5 × 4 = 2.0 instead of 7 on the WSL host.
- **Admission.** Mira 1 was admitted on its first sample at load 0.57.
  Each later attempt started while the previous trial's load (3.94–5.61)
  was still decaying and was admitted after 8–12 samples (40–60 s), at
  loads 1.84–1.99. Busy time on CPUs 0 and 1 was 0.000–0.018 CPUs at every
  admission, so the busy rule never decided; the load rule did. No gate
  timed out and no trial was rejected.
- **Pre-start wait.** `series.sh` waits for a load of 6.5 before each
  start. That threshold is absolute, not per CPU, so on four CPUs it never
  triggered, as on WSL. The gate alone decided admission.
- **Pinning.** Docker's client and psql run on CPUs 0 and 1. These are half
  of vps3 rather than 2 of 14 CPUs. The gate samples them only before the
  clients start. The desktops, Xvfb, axum and the PostgreSQL container are
  not pinned and share all four CPUs during capture.

## Results

Both directions ran six attempts, the planned maximum without a clean
capture. All 12 were admitted and completed. Every trial joined 1,000
distinct messages on both clients to painted rows and sampled screens, with
1,100 attempts for 1,000 operations, 100 deliberately dropped
acknowledgements, no extra retries, six observer denials, zero duplicate
displays, zero unauthorized deliveries and working instrumentation.
**Every trial was contended** in 196–198 of its 197–198 sampling intervals,
so neither direction has a clean capture or a retained value.

- **Mira** completed 6 of 6, median p95 541.1702115 ms. No clean capture.
- **Theo** completed 6 of 6, median p95 541.656324 ms. No clean capture.

Every completed p95 exceeds the 200 ms limit, by a factor of 2.6–3.0.

| Sender | Trial | Gate samples | Gate elapsed (s) | Admitted load | CPUs 0–1 busy | Remote p95 (ms) | Warning / contended intervals | Extra retries | Peak load | Outcome |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Mira | [1](m0b/supplemental/17d219bc/mira/1/report.json) | 1 | 5.00 | 0.57 | 0.016 | 601.004455 | 0 / 197 of 197 | 0 | 6.49 | Contended |
| Theo | [1](m0b/supplemental/17d219bc/theo/1/report.json) | 10 | 50.03 | 1.95 | 0.004 | 532.309305 | 0 / 198 of 198 | 0 | 5.30 | Contended |
| Mira | [2](m0b/supplemental/17d219bc/mira/2/report.json) | 9 | 45.03 | 1.89 | 0.004 | 544.805609 | 1 / 197 of 198 | 0 | 4.96 | Contended |
| Theo | [2](m0b/supplemental/17d219bc/theo/2/report.json) | 10 | 50.04 | 1.89 | 0.000 | 551.003343 | 0 / 198 of 198 | 0 | 5.76 | Contended |
| Mira | [3](m0b/supplemental/17d219bc/mira/3/report.json) | 11 | 55.03 | 1.94 | 0.006 | 562.216358 | 0 / 198 of 198 | 0 | 6.81 | Contended |
| Theo | [3](m0b/supplemental/17d219bc/theo/3/report.json) | 12 | 60.03 | 1.92 | 0.006 | 521.067523 | 1 / 197 of 198 | 0 | 5.14 | Contended |
| Mira | [4](m0b/supplemental/17d219bc/mira/4/report.json) | 10 | 50.03 | 1.96 | 0.018 | 531.592084 | 1 / 197 of 198 | 0 | 4.67 | Contended |
| Theo | [4](m0b/supplemental/17d219bc/theo/4/report.json) | 10 | 50.03 | 1.84 | 0.002 | 555.097185 | 1 / 197 of 198 | 0 | 5.76 | Contended |
| Mira | [5](m0b/supplemental/17d219bc/mira/5/report.json) | 9 | 45.03 | 1.92 | 0.002 | 537.534814 | 1 / 196 of 197 | 0 | 6.57 | Contended |
| Theo | [5](m0b/supplemental/17d219bc/theo/5/report.json) | 11 | 55.03 | 1.99 | 0.008 | 529.525512 | 1 / 197 of 198 | 0 | 5.75 | Contended |
| Mira | [6](m0b/supplemental/17d219bc/mira/6/report.json) | 10 | 50.03 | 1.87 | 0.008 | 526.128655 | 1 / 197 of 198 | 0 | 5.00 | Contended |
| Theo | [6](m0b/supplemental/17d219bc/theo/6/report.json) | 8 | 40.02 | 1.90 | 0.002 | 578.680393 | 0 / 197 of 197 | 0 | 5.66 | Contended |

Delivery-to-paint p95 was 359.33–386.00 ms and paint-to-screen p95 was
133.43–153.83 ms, against 54.22–98.21 ms and 36.77–42.77 ms in the WSL
`17d219bc` series. Peak load during capture was 4.67–6.81, which is
1.2–1.7 per CPU.

The contention comes from the workload itself. No other workload was
visible: the load was 0.47 when the plan was fixed and CPUs 0 and 1 were
idle at every admission. Two
lavapipe-rendered GPUI desktops (`LP_NUM_THREADS=2` each), their Xvfb
screens, axum, PostgreSQL and the Python proxy, observer and samplers
need more than four CPUs. So on a 4-vCPU machine this all-in-one topology
measures CPU starvation, not delivery latency. The figures are consistent
with the [open M0b rendering risk](../../../../docs/rust-redesign/architecture.md#open-m0b-product-risk-from-rendering-under-cpu-load)
under CPU load. They say nothing about a 4-vCPU Host serving desktops
over a LAN. A meaningful dedicated-runner series on one machine needs
substantially more cores than the Host spec. The reference run needs
separate desktops.

## M0c diagnostic

After the M0b series, the [Identity-100 diagnostic](../../../m0c/README.md) ran
once on vps3 at the same build. It used Python 3.12.16, bun 1.4.4, Node.js
22.23.4, Docker Compose v5.7.1 (the Compose v2 plugin line), Debian's
libfaketime 0.9.10 (`libfaketimeMT.so.1`) and a locked release importer.
The run passed: 100 identities (60 local, 40 linked, 2 owners), 21 bans,
11 factors, 104 bodies, 50 files, 77 memberships, zero duplicates and
target sessions, 200 policy matches, interruption at cursor 50 with both
changed-input probes rejected there, and the 15 M0c unit tests passed.
The [committed diagnostic](../../m0c/README.md) is still the reviewed WSL run.
The vps3 archive was not copied there, because the runbook asks for review
before a diagnostic replaces it. Like every local diagnostic, it cannot
qualify Checkpoint B.
