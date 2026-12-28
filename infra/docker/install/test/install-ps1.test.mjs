/* eslint-disable security/detect-non-literal-fs-filename -- Paths are the repository checkout or a temp fixture, joined from fixed names, never request data. */
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { decodeEnvValue } from "../../update/env-value.mjs";

// The Windows installer up to the point where it would start Docker, with
// PowerShell on Linux. CI has it; elsewhere these tests may be skipped.

const INSTALL = fileURLToPath(new URL("../../../../install.ps1", import.meta.url));
const EXAMPLE = fileURLToPath(new URL("../../.env.example", import.meta.url));
const installed = spawnSync("pwsh", ["-NoProfile", "-Command", "exit 0"]).status === 0;
let skip = false;
if (process.platform === "win32") skip = "the stand-in for Docker needs Linux or macOS";
else if (!installed && !process.env.CI) skip = "PowerShell is not installed";

function install(t, { before = null, args = [], env = {} }) {
  const dir = mkdtempSync(join(tmpdir(), "aulora-ps1-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const bin = join(dir, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "docker"), "#!/bin/sh\necho 2.24.6\n", { mode: 0o755 });
  const file = join(dir, "settings.env");
  if (before !== null) writeFileSync(file, before);
  const given = ["-NoProfile", "-NonInteractive", "-File", INSTALL, "-AllowAnyBranch", "-NoStart"];
  const result = spawnSync("pwsh", [...given, ...args], {
    encoding: "utf8",
    env: { ...process.env, PATH: `${bin}:${process.env.PATH}`, AULORA_ENV_FILE: file, ...env },
  });
  assert.equal(result.status, 0, result.stdout + result.stderr);
  return { output: result.stdout, text: readFileSync(file, "utf8") };
}

const EMAIL = "owner+first@example.test";
const WORDS = ` two $words, \${ONE} #more "quoted" and 'single' \\ at the end\\`;

test("install.ps1 writes everything it was given into .env", { skip }, (t) => {
  const { text, output } = install(t, {
    args: ["-Name", "Theo #1 team", "-Email", EMAIL, "-Port", "9090"],
    env: { AULORA_OWNER_PASSWORD: WORDS, AULORA_OWNER_NAME: "Théo O'Neil" },
  });
  const read = (key) => {
    const lines = text.split(/\r?\n/).filter((line) => line.startsWith(`${key}=`));
    assert.equal(lines.length, 1, `${key} is there ${lines.length} times`);
    return decodeEnvValue(lines[0].slice(key.length + 1));
  };
  assert.equal(read("OWNER_PASSWORD"), WORDS);
  assert.equal(read("OWNER_EMAIL"), EMAIL);
  assert.equal(read("OWNER_NAME"), "Théo O'Neil");
  assert.equal(read("WORKSPACE_NAME"), "Theo #1 team");
  assert.equal(read("INSTANCE_NAME"), "theo-1-team");
  assert.equal(read("WEB_PORT"), "9090");
  assert.equal(read("SITE_URL"), "http://localhost:9090");
  for (const key of ["BOT_RUNNER_TOKEN", "TRANSCRIBER_TOKEN"])
    assert.match(read(key), /^[A-Za-z0-9_-]{48,}$/);
  assert.doesNotMatch(text, /^# *OWNER_[A-Z]+=/m);
  assert.ok(!output.includes(WORDS), "the password is not printed");
});

test("install.ps1 leaves an existing installation's settings alone", { skip }, (t) => {
  const before = readFileSync(EXAMPLE, "utf8");
  const env = { AULORA_OWNER_PASSWORD: WORDS };
  const { text, output } = install(t, { before, args: ["-Email", EMAIL], env });
  assert.equal(text, before);
  assert.match(output, /keeping the owner of this installation/);
});
