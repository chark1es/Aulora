# Repository instructions

Read [CONTRIBUTING.md](CONTRIBUTING.md) before changing or submitting work.

Read [Convex performance and upgrades](docs/convex/README.md) before changing
`packages/convex`, Convex client subscriptions in `apps/*` or `packages/core`,
Convex dependencies or engine images, or Convex deployment and update scripts.
Apply the relevant performance and upgrade checks before submitting.

Rust backend work under `rust/server` follows the M2/M5 benchmark and evidence
requirements in [the Rust architecture][benchmark] instead.

Read [Releases and client compatibility](docs/releases.md) before changing
client/server APIs or marking a release as a breaking change.

## Boundaries

- Keep real credentials, encryption keys, and private user data out of Git. Use
  synthetic fixtures or documented public test credentials instead.
- Do not bypass backend authorization or disable schema validation to make a
  change pass.

[benchmark]: docs/rust-redesign/architecture.md#backend-benchmark
