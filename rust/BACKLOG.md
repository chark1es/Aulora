# Rust backlog

## Open product performance item · receiver rendering before M3

The software renderer took 715 ms from delivery to the first visible frame
for one message. In a controlled CPU load window, remote paint p95 reached
289 ms. Before M3, repeat the [M0b measurements](../docs/rust-redesign/architecture.md#open-m0b-product-risk-from-rendering-under-cpu-load)
on reference hardware with and without background load. Evaluate coalescing
message inserts per frame, raising render priority and using GPU rendering
on real hardware in place of the software renderer.

## Evidence-tooling hardening (non-blocking)

Record further parser strictness findings outside the [honest-operator threat
model](README.md#threat-model) here. They do not block qualification.

The owner made this decision on 16 December 2026.

### Round 14 final check

#### Log parsing and fixtures

- (Astra) (Opus) Python 3.13 treats `U+11DE0,1,2,3` as diagnostic and Rust 1.100.0 as malformed.
  Unicode versions can differ on new digits (`char::is_numeric`). Only malformed input is affected.
- (Opus) Check first native driver logs for “Rendering…”, “Output…” or “Presenting…”.
  Bare case-insensitive reserved prefixes on stderr cause a visible capture failure.
- (Opus) Add GPUI’s `viewport Size { 1440px × 900px }, scale N` to the diagnostics
  fixture alongside `viewport 1440x900, scale 1`.

#### Windows capture

- (Opus) The importer rejects presented frames with `msUntilDisplayed == 0` as
  “unknown display outcome”. This predates round 14 and remains unobserved.
- (Opus) The diagnostic-only `--dxgi-check` writes `capture-error` on a single
  transient `GetFrameStatistics` failure.
- (Opus) Warn in the runbook that PowerShell 5.1’s `2>` can produce UTF-16 or
  wrapped error records in the app log. The importer safely rejects both.

#### Import and qualification checks

- Log-to-binary binding is procedural: summarize cannot prove a log came from qualify.py --capture (Opus).
- **Prune versus orphaned compilers.** Operators must wait for compilers from all commits to exit and protect trees needed by retained older manifests before pruning.
- **No fsync before publish.** After power loss, verification rejects a truncated tree and the operator must delete it by hand before rebuilding.
- (DeepSeek) `presentmon.py` checks `tid` and ETW timestamps only for the app’s PID.
  It ignores malformed values in those fields for other PIDs.
- (DeepSeek) `presentmon.py` accepts duplicate `dxgi` records and rejects duplicate
  `qpc` records only incidentally. Raw mode in `summarize.rs` ignores both duplicates.
- (DeepSeek) `qualify.py --record` skips the `source_revision()` recheck after `prepare()`.
- (DeepSeek) `presentmon.py` can print margins before per-frame interval and
  ordering checks fail.

### Qualification tooling

- (Astra) (DeepSeek) (Opus) `--check`, `--smoke`, `cargo metadata` and the `Reduction` test honor `RUSTC`, wrappers and `rustc` on `PATH`. Native release builds strip overrides and set `build.rustc` to the absolute pinned path, so evidence is unaffected.
- (Opus) CI installs only Rust 1.100.0, so `test_cargo_ignores_toolchain_override` never exercises a second toolchain. The absolute path pins the compiler and the Cargo-level `profile-rustflags` test checks that protection.
- (DeepSeek) `build.json` has no schema version, so older manifests get a generic “differs” error. Verification still rejects them and binds each manifest to its revision.
- (Astra) (Opus) A writer racing the pre-launch hash check and execution would have to guess a fresh path inside a private `0700` directory. Such interference falls outside the honest-operator model.

### M0b substitution check

- (Astra) (DeepSeek) (Opus) Add an M0b unit test that runs the [vps3 substitution](evidence/substitutions/vps3/README.md) verification command against `evidence/substitutions/vps3/m0b`, so changes to `verify_series` or `verify_setup_logs` cannot silently break it.
