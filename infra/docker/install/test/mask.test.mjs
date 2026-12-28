/* eslint-disable security/detect-non-literal-fs-filename -- Paths are the repository checkout or a temp fixture, joined from fixed names, never request data. */
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { maskSecrets } from "../../update/mask.mjs";

// The installer and deploy.sh hide secrets with awk, the updater with
// JavaScript. Both must do the same.

const HELPERS = fileURLToPath(new URL("../../helpers.sh", import.meta.url));
const skip = process.platform === "win32" ? "run these tests on Linux or macOS" : false;
const LONG = "0123456789abcdef".repeat(2);

const ENV = `INSTANCE_NAME=aulora-team
# OLD_TOKEN=commented-out
OWNER_PASSWORD="sixteen chars ok"
VAPID_PRIVATE_KEY=a.b*c[d]$&e.f
BOT_RUNNER_TOKEN=
AULORA_ENCRYPTION_KEY_VERSION=1
`;
const LOG = `[setup] ERROR: could not deploy the functions
rejected sixteen chars ok, then sixteen chars ok again
aulora-team commented-out 1
found a.b*c[d]$&e.f here
setup token (shown once): ${LONG}.
container ${LONG} stopped
failed to fetch anonymous token: https://ghcr.io/token 429`;
const MASKED = `[setup] ERROR: could not deploy the functions
rejected ***, then *** again
aulora-team commented-out 1
found *** here
setup token (shown once): ***.
container ${LONG} stopped
failed to fetch anonymous token: https://ghcr.io/token 429`;

function maskInShell(t, log, envText) {
  const dir = mkdtempSync(join(tmpdir(), "aulora-mask-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const envFile = join(dir, ".env");
  if (envText !== null) writeFileSync(envFile, envText);
  const script = '. "$1"; mask_secrets "$2"';
  const args = ["-c", script, "mask", HELPERS, envFile];
  const result = spawnSync("bash", args, { encoding: "utf8", input: `${log}\n` });
  assert.equal(result.status, 0, result.stderr);
  return result.stdout.trimEnd();
}

test("hides secrets and keeps the reason", { skip }, (t) => {
  assert.equal(maskSecrets(LOG, ENV), MASKED);
  assert.equal(maskInShell(t, LOG, ENV), MASKED);
});

test("works without a readable .env", { skip }, (t) => {
  const expected = LOG.replace(`(shown once): ${LONG}`, "(shown once): ***");
  assert.equal(maskSecrets(LOG, ""), expected);
  assert.equal(maskInShell(t, LOG, null), expected);
});
