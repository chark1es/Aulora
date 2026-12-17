# Rust backlog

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
