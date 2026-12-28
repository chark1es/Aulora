/* eslint-disable security/detect-non-literal-fs-filename -- Paths are the repository checkout or a temp fixture, joined from fixed names, never request data. */
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { decodeEnvValue } from "../../update/env-value.mjs";

// The Windows installer with PowerShell on Linux and a stand-in for Docker. CI
// has PowerShell; elsewhere these tests may be skipped.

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

// Records each call with the image tag it would use, and fails as told.
const DOCKER = `#!/usr/bin/env bash
printf '%s | %s\\n' "$*" "\${AULORA_IMAGE_TAG:-release}" >> "$CALLS"
case "$*" in
  "compose version --short") echo 2.24.6 ;;
  *" pull web "*)
    [ "$(grep -c ' pull web ' "$CALLS")" -gt "\${FAILED_PULLS:-0}" ] || exit "\${PULL_STATUS:-1}" ;;
  *" up -d --no-build") [ "\${FAIL_UP:-}" != 1 ] || exit 1 ;;
  *" ps -a -q setup") echo setup-container ;;
  "wait setup-container") echo "\${SETUP_ENDED:-0}" ;;
  *" logs "*) cat "$SETUP_LOG" ;;
esac
`;

// Runs the installer with a pause that is printed instead of waited: a function
// comes before the command of the same name.
const WRAPPER = `$ErrorActionPreference = "Stop"
function global:Start-Sleep { param([int]$Seconds) Write-Host "pause $Seconds" }
& $env:INSTALLER -Email "${EMAIL}" -Backups
exit $LASTEXITCODE
`;

/** Installs from a checkout of a release, so the published images are pulled. */
function installRelease(t, env = {}, log = "") {
  const dir = mkdtempSync(join(tmpdir(), "aulora-ps1-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const checkout = join(dir, "checkout");
  const versionFile = join(checkout, "packages/convex/convex/lib/env.ts");
  mkdirSync(join(checkout, "infra/docker"), { recursive: true });
  mkdirSync(join(versionFile, ".."), { recursive: true });
  cpSync(INSTALL, join(checkout, "install.ps1"));
  cpSync(EXAMPLE, join(checkout, "infra/docker/.env.example"));
  writeFileSync(versionFile, 'export const AULORA_VERSION = "1.0.1";\n');
  const identity = ["-c", "user.name=t", "-c", "user.email=t@t.test"];
  for (const args of [
    ["init", "-q"],
    ["add", "-f", "."],
    ["commit", "-q", "-m", "release"],
    ["tag", "v1.0.1"],
  ]) {
    const git = spawnSync("git", [...identity, ...args], { cwd: checkout, encoding: "utf8" });
    assert.equal(git.status, 0, git.stderr);
  }
  const bin = join(dir, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "docker"), DOCKER, { mode: 0o755 });
  const [wrapper, calls, setupLog] = ["run.ps1", "calls", "setup-log"].map((name) => join(dir, name));
  writeFileSync(wrapper, WRAPPER);
  writeFileSync(setupLog, log);
  const result = spawnSync("pwsh", ["-NoProfile", "-NonInteractive", "-File", wrapper], {
    encoding: "utf8",
    env: {
      ...process.env,
      PATH: `${bin}:${process.env.PATH}`,
      AULORA_ENV_FILE: join(dir, "settings.env"),
      AULORA_ALLOW_ANY_BRANCH: "",
      AULORA_OWNER_PASSWORD: WORDS,
      INSTALLER: join(checkout, "install.ps1"),
      CALLS: calls,
      SETUP_LOG: setupLog,
      ...env,
    },
  });
  const lines = readFileSync(calls, "utf8").trim().split("\n");
  return {
    status: result.status,
    output: result.stdout + result.stderr,
    calls: lines,
    pulls: lines.filter((line) => line.includes(" pull web ")),
    pauses: [...result.stdout.matchAll(/^pause (\d+)$/gm)].map((match) => match[1]),
  };
}
const ran = (run, end) => run.calls.some((call) => call.endsWith(end));

test("install.ps1 repeats a download that fails twice and builds nothing", { skip }, (t) => {
  const run = installRelease(t, { FAILED_PULLS: "2" });
  assert.equal(run.status, 0, run.output);
  assert.equal(run.pulls.length, 3);
  assert.deepEqual(run.pauses, ["5", "15"]);
  assert.ok(ran(run, " up -d --no-build | release"), run.calls.join("\n"));
  assert.ok(ran(run, " --force-recreate transcriber | release"), run.calls.join("\n"));
  assert.ok(ran(run, " --force-recreate smtp-gateway | release"), run.calls.join("\n"));
  assert.ok(ran(run, " --profile backups pull backup | release"), run.calls.join("\n"));
  assert.ok(ran(run, " up -d --no-deps --no-build backup | release"), run.calls.join("\n"));
  assert.ok(!run.calls.some((call) => call.includes("--build")));
  assert.match(run.output, new RegExp(`sign in as ${EMAIL.replace("+", "\\+")}`));
});

test("install.ps1 says that it builds, and why, after three failed downloads", { skip }, (t) => {
  const run = installRelease(t, { FAILED_PULLS: "3" });
  assert.equal(run.status, 0, run.output);
  assert.equal(run.pulls.length, 3);
  assert.match(run.output, /could not pull the published images in three attempts/);
  assert.match(run.output, /building them from source now instead/);
  assert.ok(ran(run, " up -d --build | local"), run.calls.join("\n"));
});

test("install.ps1 stops at once when a download was interrupted", { skip }, (t) => {
  const run = installRelease(t, { FAILED_PULLS: "3", PULL_STATUS: "130" });
  assert.equal(run.status, 130, run.output);
  assert.equal(run.pulls.length, 1);
  assert.deepEqual(run.pauses, []);
  assert.ok(!run.calls.some((call) => call.includes(" up ")));
});

test("install.ps1 shows why the first steps failed, without secrets", { skip }, (t) => {
  // Long, and built from words so that no scanner takes it for a real one.
  const long = "made-up-words-".repeat(3);
  const log = `setup-1  | [setup] ERROR: could not deploy the functions
setup-1  | rejected ${WORDS} here
setup-1  | setup token: ${long}
postgres-init-1  | failed to fetch anonymous token
`;
  for (const failure of [{ FAIL_UP: "1" }, { SETUP_ENDED: "1" }]) {
    const run = installRelease(t, failure, log);
    assert.equal(run.status, 1, run.output);
    assert.match(run.output, /ERROR: could not deploy the functions/);
    assert.match(run.output, /rejected \*\*\* here/);
    assert.match(run.output, /setup token: \*\*\*/);
    assert.match(run.output, /failed to fetch anonymous token/);
    assert.ok(!run.output.includes(WORDS), "the password is hidden");
    assert.ok(!run.output.includes(long), "the token is hidden");
    assert.ok(!run.calls.some((call) => call.includes("--profile backups")));
  }
});

test("install.ps1 moves a clone to the newest release of 1.x, not to 2.0", { skip }, (t) => {
  const dir = mkdtempSync(join(tmpdir(), "aulora-ps1-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const upstream = join(dir, "upstream");
  const clone = join(dir, "clone");
  const git = (cwd, ...args) => {
    const identity = ["-c", "user.name=t", "-c", "user.email=t@t.test"];
    const result = spawnSync("git", [...identity, ...args], { cwd, encoding: "utf8" });
    assert.equal(result.status, 0, result.stderr);
    return result.stdout.trim();
  };
  mkdirSync(join(upstream, "infra/docker"), { recursive: true });
  cpSync(INSTALL, join(upstream, "install.ps1"));
  cpSync(EXAMPLE, join(upstream, "infra/docker/.env.example"));
  git(upstream, "init", "-q", "-b", "main");
  git(upstream, "add", "-f", ".");
  for (const tag of ["v1.9.2", "v1.10.0", "v2.0.0"]) {
    git(upstream, "commit", "-q", "--allow-empty", "-m", tag);
    git(upstream, "tag", tag);
  }
  git(dir, "clone", "-q", upstream, clone);
  const bin = join(dir, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "docker"), "#!/bin/sh\necho 2.24.6\n", { mode: 0o755 });
  const script = join(clone, "install.ps1");
  // It starts again from the release, and must not take the name for an option then.
  const command = `& '${script}' -Name '-A team-' -Email '${EMAIL}' -NoStart; exit $LASTEXITCODE`;
  const result = spawnSync("pwsh", ["-NoProfile", "-NonInteractive", "-Command", command], {
    encoding: "utf8",
    env: {
      ...process.env,
      PATH: `${bin}:${process.env.PATH}`,
      AULORA_ENV_FILE: join(dir, "settings.env"),
      AULORA_ALLOW_ANY_BRANCH: "",
      AULORA_OWNER_PASSWORD: WORDS,
    },
  });
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, /checking out release v1\.10\.0/);
  assert.equal(git(clone, "describe", "--tags", "--exact-match"), "v1.10.0");
  const text = readFileSync(join(dir, "settings.env"), "utf8");
  assert.match(text, /^WORKSPACE_NAME="-A team-"\r?$/m);
  assert.match(text, /^INSTANCE_NAME=a-team\r?$/m);
  assert.ok(text.includes(`OWNER_EMAIL=${EMAIL}`));
});
